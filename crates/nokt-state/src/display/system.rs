//! Resolve the display named by winit on a background worker only.
use crate::WorkflowError;
type Profile = Result<Option<(String, Vec<u8>)>, WorkflowError>;

#[cfg(windows)]
pub(super) fn load(screen: &str) -> Profile {
    use std::{os::windows::process::CommandExt, path::PathBuf, process::Command};
    let system = std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .ok_or_else(|| WorkflowError::Profile("Windows system directory unavailable".into()))?;
    let result = Command::new(system.join(r"System32\WindowsPowerShell\v1.0\powershell.exe"))
        .creation_flags(0x08000000)
        .args([
            "-NoLogo",
            "-NonInteractive",
            "-NoProfile",
            "-Command",
            include_str!("profile.ps1"),
        ])
        .env("NOKT_SCREEN", screen)
        .output()?;
    if !result.status.success() {
        return Err(WorkflowError::Profile("Windows ICC lookup failed".into()));
    }
    let output = String::from_utf8_lossy(&result.stdout);
    let path = PathBuf::from(output.trim());
    if !path.is_absolute() {
        return Ok(None);
    }
    Ok(Some((super::name(&path), super::read(&path)?)))
}

#[cfg(target_os = "macos")]
pub(super) fn load(screen: &str) -> Profile {
    use std::process::Command;
    // AppKit's screen color space is provided by ColorSync. No file path is required.
    let out=Command::new("/usr/bin/osascript").args(["-l","JavaScript","-e",r#"
        ObjC.import("AppKit");
        function run(argv) {
            const screens = $.NSScreen.screens;
            for (let i=0; i<screens.count; ++i) {
                const s=screens.objectAtIndex(i);
                if (String(ObjC.unwrap(s.deviceDescription.objectForKey("NSScreenNumber")))===argv[0]) {
                    const profile=s.colorSpace.ICCProfileData;
                    if (profile && profile.length<=16777216)
                        $.NSFileHandle.fileHandleWithStandardOutput.writeData(profile);
                    return;
                }
            }
        }"#,screen]).output()?;
    if !out.status.success() {
        return Err(WorkflowError::Profile("ColorSync lookup failed".into()));
    }
    Ok((!out.stdout.is_empty()).then(|| ("ColorSync".to_string(), out.stdout)))
}

#[cfg(not(any(windows, target_os = "macos")))]
pub(super) fn load(_screen: &str) -> Profile {
    Ok(None)
}

#[cfg(all(test, windows))]
#[test]
#[ignore = "Requires an interactive Windows display"]
fn active_display_profile() -> Result<(), WorkflowError> {
    let id = std::env::var("NOKT_TEST_DISPLAY").unwrap_or_else(|_| r"\\.\DISPLAY1".to_string());
    let result = load(&id)?;
    if let Some((name, bytes)) = result {
        eprintln!("System profile {name} ({} bytes)", bytes.len());
        nokt_color::display::Monitor::parse(&bytes)
            .map_err(|e| WorkflowError::Profile(e.to_string()))?;
    } else {
        eprintln!("No custom ICC, sRGB fallback");
    }
    Ok(())
}

#[cfg(all(test, windows))]
#[test]
#[ignore = "requires Windows SWOP print profile"]
fn windows_cmyk_proof() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::path::PathBuf::from(std::env::var("SystemRoot")?)
        .join("System32/spool/drivers/color/RSWOP.icm");
    let bytes = std::fs::read(path)?;
    let proof =
        nokt_color::display::Monitor::compose(None, Some(&bytes), false)?.ok_or("missing proof")?;
    let gray = proof.encode([0.18; 3]);
    eprintln!("Print proof gray {gray:?}");
    assert!(
        gray.iter()
            .all(|v| v.is_finite() && (0.1..0.95).contains(v))
    );
    Ok(())
}
