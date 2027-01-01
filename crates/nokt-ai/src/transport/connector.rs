//! Isolate blocking system DNS and TCP setup. These workers never receive a key,
//! request body or image. Only the cancellable caller can start TLS or send data.
use super::{AiError, Guard, IO_POLL_SLICE};
use std::io;
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::sync::{Arc, Mutex, OnceLock, mpsc};
use std::time::Duration;

const CONNECT_CAP: Duration = Duration::from_secs(20);
const WORKERS: usize = 4;
type DialResult = Result<TcpStream, AiError>;
struct Job {
    host: String,
    port: u16,
    plain: bool,
    guard: Guard,
    reply: mpsc::SyncSender<DialResult>,
}

fn pool() -> &'static mpsc::SyncSender<Job> {
    static POOL: OnceLock<mpsc::SyncSender<Job>> = OnceLock::new();
    POOL.get_or_init(|| {
        let (tx, rx) = mpsc::sync_channel::<Job>(WORKERS);
        let jobs = Arc::new(Mutex::new(rx));
        for index in 0..WORKERS {
            let queue = Arc::clone(&jobs);
            let result = std::thread::Builder::new()
                .name(format!("nokt-connect-{index}"))
                .spawn(move || {
                    loop {
                        let job = {
                            let Ok(receiver) = queue.lock() else { return };
                            let Ok(job) = receiver.recv() else { return };
                            job
                        };
                        let result = dial(&job.host, job.port, job.plain, &job.guard);
                        let _ = job.reply.send(result);
                    }
                });
            if result.is_err() {
                tracing::warn!("Could not start AI connection worker");
            }
        }
        tx
    })
}

pub(super) fn open(host: String, port: u16, plain: bool, guard: &Guard) -> DialResult {
    guard.check()?;
    let (reply, rx) = mpsc::sync_channel(1);
    pool()
        .try_send(Job {
            host,
            port,
            plain,
            guard: guard.clone(),
            reply,
        })
        .map_err(|_| AiError::Network("connection workers busy or unavailable".into()))?;
    wait(rx, guard)
}

fn wait(rx: mpsc::Receiver<DialResult>, guard: &Guard) -> DialResult {
    loop {
        guard.check()?;
        match rx.recv_timeout(guard.remaining().min(IO_POLL_SLICE)) {
            Ok(result) => {
                guard.check()?;
                return result;
            }
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                return Err(AiError::Network("connection worker stopped".into()));
            }
        }
    }
}

fn dial(host: &str, port: u16, plain: bool, guard: &Guard) -> DialResult {
    guard.check()?;
    let host = host.trim_start_matches('[').trim_end_matches(']');
    let addrs: Vec<SocketAddr> = (host, port)
        .to_socket_addrs()
        .map_err(|_| AiError::InvalidEndpoint("could not resolve endpoint host".into()))?
        .collect();
    if addrs.is_empty() {
        return Err(AiError::Network("host not found".into()));
    }
    if plain && !addrs.iter().all(|addr| addr.ip().is_loopback()) {
        return Err(AiError::InsecureEndpoint(
            "plain HTTP host does not resolve exclusively to loopback".into(),
        ));
    }
    let mut connected: Option<TcpStream> = None;
    let mut last_error: Option<io::Error> = None;
    for addr in addrs {
        guard.check()?;
        let remaining = guard.remaining();
        if remaining.is_zero() {
            return Err(AiError::Timeout);
        }
        match TcpStream::connect_timeout(&addr, remaining.min(CONNECT_CAP)) {
            Ok(stream) => {
                connected = Some(stream);
                break;
            }
            Err(err) => last_error = Some(err),
        }
    }
    let stream = connected.ok_or_else(|| match last_error {
        Some(err) => guard.map_io(&err),
        None => AiError::Network("connection failed".into()),
    })?;

    Ok(stream)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transport::CancelFn;
    use std::time::Instant;

    #[test]
    fn cancellation_and_timeout_do_not_wait_for_system_calls() {
        let start = Instant::now();
        let cancel: CancelFn = Arc::new(move || start.elapsed() >= Duration::from_millis(20));
        let (_tx, rx) = mpsc::sync_channel(1);
        assert!(matches!(
            wait(rx, &Guard::new(&cancel, Duration::from_secs(5))),
            Err(AiError::Cancelled)
        ));
        assert!(start.elapsed() < Duration::from_secs(1));
        let (_tx, rx) = mpsc::sync_channel(1);
        let never: CancelFn = Arc::new(|| false);
        assert!(matches!(
            wait(rx, &Guard::new(&never, Duration::from_millis(20))),
            Err(AiError::Timeout)
        ));
    }
}
