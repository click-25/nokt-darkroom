//! Worker-only codec process boundary. No shell or source-directory executable search.
use crate::RawError;
use std::{
    fs::File,
    io::{Read, Seek},
    path::PathBuf,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

pub(super) fn tool(name: &'static str) -> Result<Command, RawError> {
    let exe = format!("{name}{}", std::env::consts::EXE_SUFFIX);
    let mut roots = Vec::new();
    if let Some(root) = std::env::var_os("NOKT_CODEC_DIR").map(PathBuf::from) {
        roots.push(root);
    } else {
        if let Ok(path) = std::env::current_exe()
            && let Some(parent) = path.parent()
        {
            roots.push(parent.join("codecs"));
            if parent.ends_with("deps")
                && let Some(parent) = parent.parent()
            {
                roots.push(parent.join("codecs"));
            }
        }
        #[cfg(target_os = "macos")]
        roots.extend(["/opt/homebrew/bin", "/usr/local/bin"].map(PathBuf::from));
    }
    let path = roots
        .into_iter()
        .filter(|p| p.is_absolute())
        .map(|p| p.join(&exe))
        .find(|p| p.is_file())
        .ok_or(RawError::CodecMissing(name))?;
    let mut cmd = Command::new(path);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    cmd.stdin(Stdio::null()).stdout(Stdio::null());
    Ok(cmd)
}

pub(super) fn run(cmd: &mut Command, cancel: &dyn Fn() -> bool) -> Result<(), RawError> {
    if cancel() {
        return Err(RawError::Cancelled);
    }
    let start = Instant::now();
    let mut errors = tempfile::tempfile()?;
    let mut child = cmd.stderr(errors.try_clone()?).spawn()?;
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => return Ok(()),
            Ok(Some(status)) => {
                errors.rewind()?;
                let mut buf = Vec::new();
                errors.take(1024).read_to_end(&mut buf)?;
                return Err(RawError::Codec(format!(
                    "{status}: {}",
                    String::from_utf8_lossy(&buf).trim()
                )));
            }
            Ok(None) if !cancel() && start.elapsed() < Duration::from_secs(180) => {
                std::thread::sleep(Duration::from_millis(20));
            }
            result => {
                let _ = child.kill();
                let _ = child.wait();
                result?;
                return Err(if cancel() {
                    RawError::Cancelled
                } else {
                    RawError::Codec("timeout".into())
                });
            }
        }
    }
}

pub(super) fn frame(cmd: &mut Command, cancel: &dyn Fn() -> bool) -> Result<File, RawError> {
    let mut f = tempfile::tempfile()?;
    run(cmd.stdout(f.try_clone()?), cancel)?;
    if f.metadata()?.len() == 0 {
        return Err(RawError::Codec("empty frame".into()));
    }
    f.rewind()?;
    Ok(f)
}
