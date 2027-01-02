#![forbid(unsafe_code)]

use std::error::Error;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};

static FIRST_FRAME: AtomicBool = AtomicBool::new(false);
const PRESENTATION: &str = "WGPU_DX12_PRESENTATION_SYSTEM";

pub(crate) fn frame_ready() {
    FIRST_FRAME.store(true, Ordering::Release);
}

pub(crate) fn uses_hwnd() -> bool {
    matches!(
        slint::wgpu_30::wgpu::Dx12SwapchainKind::from_env(),
        Some(slint::wgpu_30::wgpu::Dx12SwapchainKind::DxgiFromHwnd)
    )
}

fn should_retry(message: &str, rendered: bool, overridden: bool) -> bool {
    !rendered
        && !overridden
        && message.contains("Surface::configure")
        && (message.contains("Invalid surface") || message.contains("swapchain creation"))
}

fn log(detail: &str) -> Option<std::path::PathBuf> {
    use std::io::Write;
    let path = std::env::temp_dir().join(format!("Nokt-startup-{}.log", std::process::id()));
    let mut file = std::fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&path)
        .ok()?;
    writeln!(
        file,
        "Nokt {} HWND={}\n{detail}",
        env!("CARGO_PKG_VERSION"),
        uses_hwnd()
    )
    .ok()?;
    Some(path)
}

fn report(detail: &str) {
    let path = log(detail)
        .map(|path| path.display().to_string())
        .unwrap_or_default();
    rfd::MessageDialog::new()
        .set_level(rfd::MessageLevel::Error)
        .set_title("Nokt")
        .set_description(format!("Nokt 启动失败。请检查显卡驱动和显示环境。\nNokt could not start. Check your display and graphics driver.\n\n{detail:.350}\n\n{path}"))
        .show();
}

fn retry() -> std::io::Result<()> {
    Command::new(std::env::current_exe()?)
        .args(std::env::args_os().skip(1))
        .env(PRESENTATION, "Hwnd")
        .spawn()?;
    Ok(())
}

pub(crate) fn run(start: fn() -> Result<(), Box<dyn Error>>) -> Result<(), Box<dyn Error>> {
    let previous = std::panic::take_hook();
    let main = std::thread::current().id();
    std::panic::set_hook(Box::new(move |info| {
        if std::thread::current().id() == main && !FIRST_FRAME.load(Ordering::Acquire) {
            let detail = info.to_string();
            if should_retry(
                &detail,
                FIRST_FRAME.load(Ordering::Acquire),
                std::env::var_os(PRESENTATION).is_some(),
            ) {
                match retry() {
                    Ok(()) => {
                        log(&format!("Retrying with HWND\n{detail}"));
                        // A failed surface cannot be reused. Never unwind across the native window callback.
                        std::process::exit(0);
                    }
                    Err(e) => report(&format!("{detail}\nRetry failed: {e}")),
                }
            } else {
                report(&detail);
            }
        }
        previous(info);
    }));
    start().inspect_err(|err| {
        if !FIRST_FRAME.load(Ordering::Acquire) {
            report(&err.to_string());
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_retry_initial_surface_failure_once() {
        let error = "wgpu error: Validation Error\nIn Surface::configure\nInvalid surface";
        assert!(should_retry(error, false, false));
        assert!(!should_retry(error, true, false));
        assert!(!should_retry(error, false, true));
        assert!(!should_retry("Invalid surface", false, false));
        assert!(!should_retry(
            "In Surface::configure: invalid usage",
            false,
            false
        ));
    }
}
