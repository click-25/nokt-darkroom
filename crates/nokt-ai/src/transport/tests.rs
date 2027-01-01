use super::*;
use std::io::{BufRead, BufReader};
use std::net::TcpListener;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;

fn spawn_once_server(response: &'static [u8]) -> Result<String, Box<dyn std::error::Error>> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let addr = listener.local_addr()?;
    thread::spawn(move || {
        if let Ok((mut stream, _)) = listener.accept() {
            if let Ok(cloned) = stream.try_clone() {
                let mut reader = BufReader::new(cloned);
                let mut line = String::new();
                let _ = reader.read_line(&mut line);
            }
            let _ = stream.write_all(response);
            let _ = stream.flush();
        }
    });
    Ok(format!("http://127.0.0.1:{}/v1/test", addr.port()))
}

fn no_cancel() -> CancelFn {
    Arc::new(|| false)
}

#[test]
fn loopback_post_streams_chunks_and_collects_body() -> Result<(), Box<dyn std::error::Error>> {
    let url = spawn_once_server(
        b"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: 5\r\nConnection: close\r\n\r\nhello",
    )?;
    let transport = UreqTransport::new();
    let request = HttpRequest {
        method: HttpMethod::Post,
        url,
        headers: vec![("content-type".into(), "application/json".into())],
        body: Some(b"{}".to_vec()),
        timeout: Duration::from_secs(5),
        max_response_bytes: 1024,
    };
    let mut chunks = 0_usize;
    let response = transport.execute(&request, &no_cancel(), &mut |chunk| {
        chunks += chunk.len();
    })?;
    assert_eq!(response.status, 200);
    assert_eq!(response.body, b"hello");
    assert_eq!(chunks, 5);
    Ok(())
}

#[test]
fn cancellation_interrupts_a_slow_server() -> Result<(), Box<dyn std::error::Error>> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let addr = listener.local_addr()?;
    thread::spawn(move || {
        if let Ok((mut stream, _)) = listener.accept() {
            let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\n\r\npartial");
            let _ = stream.flush();
            thread::sleep(Duration::from_secs(3));
        }
    });
    let cancelled = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&cancelled);
    let cancel: CancelFn = Arc::new(move || flag.load(Ordering::SeqCst));
    let transport = UreqTransport::new();
    let request = HttpRequest {
        method: HttpMethod::Get,
        url: format!("http://127.0.0.1:{}/slow", addr.port()),
        headers: Vec::new(),
        body: None,
        timeout: Duration::from_secs(30),
        max_response_bytes: 1024,
    };
    let trigger = Arc::clone(&cancelled);
    thread::spawn(move || {
        thread::sleep(Duration::from_millis(120));
        trigger.store(true, Ordering::SeqCst);
    });
    let started = std::time::Instant::now();
    let result = transport.execute(&request, &cancel, &mut |_| {});
    assert_eq!(result, Err(AiError::Cancelled));
    assert!(started.elapsed() < Duration::from_secs(2));
    Ok(())
}

#[test]
fn total_deadline_times_out_and_chunked_body_decodes() -> Result<(), Box<dyn std::error::Error>> {
    let url = spawn_once_server(
        b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhello\r\n6\r\n world\r\n0\r\n\r\n",
    )?;
    let request = HttpRequest {
        method: HttpMethod::Get,
        url,
        headers: Vec::new(),
        body: None,
        timeout: Duration::from_secs(5),
        max_response_bytes: 1024,
    };
    let response = UreqTransport::new().execute(&request, &no_cancel(), &mut |_| {})?;
    assert_eq!(response.body, b"hello world");

    let listener = TcpListener::bind("127.0.0.1:0")?;
    let addr = listener.local_addr()?;
    thread::spawn(move || {
        if let Ok((mut stream, _)) = listener.accept() {
            let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\n\r\nx");
            let _ = stream.flush();
            thread::sleep(Duration::from_secs(2));
        }
    });
    let slow = HttpRequest {
        method: HttpMethod::Get,
        url: format!("http://127.0.0.1:{}/slow", addr.port()),
        headers: Vec::new(),
        body: None,
        timeout: Duration::from_millis(200),
        max_response_bytes: 1024,
    };
    let started = std::time::Instant::now();
    let result = UreqTransport::new().execute(&slow, &no_cancel(), &mut |_| {});
    assert_eq!(result, Err(AiError::Timeout));
    assert!(started.elapsed() < Duration::from_secs(1));
    Ok(())
}

#[test]
fn response_size_limit_is_enforced() -> Result<(), Box<dyn std::error::Error>> {
    let url = spawn_once_server(
        b"HTTP/1.1 200 OK\r\nContent-Length: 10\r\nConnection: close\r\n\r\n0123456789",
    )?;
    let request = HttpRequest {
        method: HttpMethod::Get,
        url,
        headers: Vec::new(),
        body: None,
        timeout: Duration::from_secs(5),
        max_response_bytes: 4,
    };
    let result = UreqTransport::new().execute(&request, &no_cancel(), &mut |_| {});
    assert_eq!(result, Err(AiError::ResponseTooLarge));
    Ok(())
}

#[test]
fn non_loopback_plain_http_is_rejected_before_connecting() {
    let request = HttpRequest {
        method: HttpMethod::Get,
        url: "http://192.0.2.1/v1".into(),
        headers: Vec::new(),
        body: None,
        timeout: Duration::from_secs(1),
        max_response_bytes: 16,
    };
    let result = UreqTransport::new().execute(&request, &no_cancel(), &mut |_| {});
    assert!(matches!(result, Err(AiError::InsecureEndpoint(_))));
}

#[test]
fn encodes_default_nokt_user_agent_unless_explicitly_set() -> Result<(), AiError> {
    let url = Url::parse("https://api.example.com/v1/models")
        .map_err(|_| AiError::InvalidEndpoint("url".into()))?;
    let req = HttpRequest {
        method: HttpMethod::Get,
        url: url.as_str().to_owned(),
        headers: Vec::new(),
        body: None,
        timeout: Duration::from_secs(5),
        max_response_bytes: 1024,
    };
    let encoded = String::from_utf8_lossy(&http1::encode_request(&req, &url)?).into_owned();
    assert!(encoded.contains(&format!("User-Agent: {DEFAULT_USER_AGENT}\r\n")));

    let custom = HttpRequest {
        headers: vec![("User-Agent".into(), "CustomAgent/2.0".into())],
        ..req
    };
    let encoded_custom =
        String::from_utf8_lossy(&http1::encode_request(&custom, &url)?).into_owned();
    assert!(encoded_custom.contains("User-Agent: CustomAgent/2.0\r\n"));
    assert!(!encoded_custom.contains(DEFAULT_USER_AGENT));
    Ok(())
}
