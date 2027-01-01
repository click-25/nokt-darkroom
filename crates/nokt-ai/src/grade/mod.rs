//! Offline neural darkroom grading engine (`Nokt Grade v0.8 MAX`).
//!
//! Strictly UI-free, `wgpu`-free, `nokt-raw`-free, and `#![forbid(unsafe_code)]`.
//! Dynamically loads `onnxruntime` via `ort` (`load-dynamic`) only when a local model bundle
//! is invoked, so builds, CI tests, and users without the local weights remain 100% zero-overhead.

pub mod decode;
pub mod descriptor;
pub mod engine;
pub mod smart_light;

use std::path::{Path, PathBuf};

use nokt_types::EditParams;

use crate::onnx::integrity::verify_grade;
use crate::onnx::models::{LocalModelPack, runtime_for};
use crate::onnx::{cached_config, ort_dylib_filename};
use crate::patch::NewMaskDescriptor;

/// Required ONNX model filenames inside a `Nokt Grade v0.8 MAX` bundle directory.
pub const REQUIRED_MODEL_FILES: [&str; 4] = [
    "backbone_v08.onnx",
    "auto_heads_v08.onnx",
    "transfer_head_v08.onnx",
    "light_pilot_v02.onnx",
];

/// Built-in 12 style slots of `Nokt Grade v0.8 MAX` (`Slot 0` = isolated RAW adapter + dark router;
/// `Slots 1..=11` = bit-exact frozen `v0.7` film & master schools).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[repr(u8)]
pub enum GradeSlot {
    #[default]
    AutoSmart = 0,
    SoftNatural = 1,
    DocumentaryMuted = 2,
    WarmNegative = 3,
    VividSlide = 4,
    MatteVintage = 5,
    CoolCinema = 6,
    ProMaster = 7,
    DarkCinema = 8,
    WarmEditorial = 9,
    CoolTeal = 10,
    ZenMatte = 11,
}

impl GradeSlot {
    pub const ALL: [Self; 12] = [
        Self::AutoSmart,
        Self::SoftNatural,
        Self::DocumentaryMuted,
        Self::WarmNegative,
        Self::VividSlide,
        Self::MatteVintage,
        Self::CoolCinema,
        Self::ProMaster,
        Self::DarkCinema,
        Self::WarmEditorial,
        Self::CoolTeal,
        Self::ZenMatte,
    ];

    #[must_use]
    pub const fn id(self) -> i64 {
        self as u8 as i64
    }

    #[must_use]
    pub const fn from_index(idx: usize) -> Option<Self> {
        match idx {
            0 => Some(Self::AutoSmart),
            1 => Some(Self::SoftNatural),
            2 => Some(Self::DocumentaryMuted),
            3 => Some(Self::WarmNegative),
            4 => Some(Self::VividSlide),
            5 => Some(Self::MatteVintage),
            6 => Some(Self::CoolCinema),
            7 => Some(Self::ProMaster),
            8 => Some(Self::DarkCinema),
            9 => Some(Self::WarmEditorial),
            10 => Some(Self::CoolTeal),
            11 => Some(Self::ZenMatte),
            _ => None,
        }
    }

    #[must_use]
    pub const fn label(self, zh: bool) -> &'static str {
        match (zh, self) {
            (true, Self::AutoSmart) => "智能大师 v0.8",
            (true, Self::SoftNatural) => "清透自然",
            (true, Self::DocumentaryMuted) => "纪实低饱和",
            (true, Self::WarmNegative) => "暖阳负片",
            (true, Self::VividSlide) => "浓郁反转片",
            (true, Self::MatteVintage) => "复古哑光杂志",
            (true, Self::CoolCinema) => "电影冷青调",
            (true, Self::ProMaster) => "人类大师综合",
            (true, Self::DarkCinema) => "大师暗调电影",
            (true, Self::WarmEditorial) => "暖金油画柔光",
            (true, Self::CoolTeal) => "浓质冷青电影",
            (true, Self::ZenMatte) => "禅意侘寂哑光",
            (false, Self::AutoSmart) => "Auto Smart v0.8",
            (false, Self::SoftNatural) => "Soft Natural",
            (false, Self::DocumentaryMuted) => "Muted Doc",
            (false, Self::WarmNegative) => "Warm Negative",
            (false, Self::VividSlide) => "Vivid Slide",
            (false, Self::MatteVintage) => "Vintage Matte",
            (false, Self::CoolCinema) => "Cool Cinema",
            (false, Self::ProMaster) => "Master Mix",
            (false, Self::DarkCinema) => "Dark Cinema",
            (false, Self::WarmEditorial) => "Warm Editorial",
            (false, Self::CoolTeal) => "Cool Teal",
            (false, Self::ZenMatte) => "Zen Matte",
        }
    }
}

/// Local sculpting mode feeding `Light Pilot v0.2`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[repr(u8)]
pub enum GradeLightMode {
    #[default]
    AutoSmart = 0,
    SubjectPop = 1,
    GoldenBeam = 2,
    Off = 3,
}

impl GradeLightMode {
    #[must_use]
    pub const fn from_index(idx: usize) -> Option<Self> {
        match idx {
            0 => Some(Self::AutoSmart),
            1 => Some(Self::SubjectPop),
            2 => Some(Self::GoldenBeam),
            3 => Some(Self::Off),
            _ => None,
        }
    }

    #[must_use]
    pub const fn label(self, zh: bool) -> &'static str {
        match (zh, self) {
            (true, Self::AutoSmart) => "自动酌情",
            (true, Self::SubjectPop) => "主体聚光",
            (true, Self::GoldenBeam) => "金色侧光",
            (true, Self::Off) => "关闭蒙版",
            (false, Self::AutoSmart) => "Auto Discreet",
            (false, Self::SubjectPop) => "Subject Pop",
            (false, Self::GoldenBeam) => "Golden Beam",
            (false, Self::Off) => "Masks Off",
        }
    }
}

/// Discovered ONNX bundle status for the UI and diagnostics.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GradeBundleStatus {
    pub ready: bool,
    pub bundle_dir: Option<PathBuf>,
    pub ort_dylib: Option<PathBuf>,
    pub missing_files: Vec<String>,
}

/// Output of one offline `Nokt Grade v0.8 MAX` inference pass.
#[derive(Debug, Clone)]
pub struct GradeOutput {
    pub target: EditParams,
    pub new_masks: Vec<NewMaskDescriptor>,
    pub next_temp_id: u32,
    pub route_tag: String,
    pub discretion: f32,
    pub effective_light_strength: f32,
    pub active_masks: usize,
    pub backend: String,
    pub elapsed_ms: u64,
    pub cache_hit: bool,
}

/// Inspects a specific directory for a valid `Nokt Grade v0.8 MAX` ONNX bundle.
#[must_use]
pub fn inspect_bundle_dir(dir: &Path) -> GradeBundleStatus {
    let mut missing = Vec::new();
    for name in REQUIRED_MODEL_FILES {
        if !dir.join(name).is_file() {
            missing.push(name.to_owned());
        }
    }
    let dll_name = ort_dylib_filename();
    let ort_dylib = runtime_for(dir, &cached_config());
    if ort_dylib.is_none() {
        missing.push(dll_name.to_owned());
    }
    if missing.is_empty()
        && let Err(err) = verify_grade(dir)
    {
        missing.push(err.to_string());
    }
    GradeBundleStatus {
        ready: missing.is_empty(),
        bundle_dir: Some(dir.to_path_buf()),
        ort_dylib,
        missing_files: missing,
    }
}

/// Searches standard locations for an installed `Nokt Grade v0.8 MAX` ONNX bundle.
#[must_use]
pub fn discover_bundle() -> GradeBundleStatus {
    inspect_bundle_dir(&LocalModelPack::GradeV08.directory(&cached_config()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::onnx::{model_dirs, models::select_dir, user_model_dir};

    fn discover_bundle_in(
        candidates: &[PathBuf],
        preferred_dir: Option<PathBuf>,
    ) -> GradeBundleStatus {
        inspect_bundle_dir(&select_dir(
            candidates,
            &REQUIRED_MODEL_FILES,
            preferred_dir.unwrap_or_default(),
        ))
    }

    #[test]
    fn candidate_dirs_only_use_standard_locations() {
        let mut allowed = Vec::new();
        if let Ok(env_dir) = std::env::var("NOKT_GRADE_MODEL_DIR")
            && !env_dir.trim().is_empty()
        {
            allowed.push(PathBuf::from(env_dir.trim()));
        }
        if let Some(custom) = cached_config().grade_dir {
            allowed.push(custom);
        }
        if let Ok(exe) = std::env::current_exe()
            && let Some(parent) = exe.parent()
        {
            allowed.push(parent.join("models").join("nokt-grade-v08"));
            #[cfg(target_os = "macos")]
            if parent.file_name().is_some_and(|name| name == "MacOS")
                && let Some(contents) = parent.parent()
            {
                allowed.push(
                    contents
                        .join("Resources")
                        .join("models")
                        .join("nokt-grade-v08"),
                );
            }
        }
        if let Some(user_dir) = user_model_dir("nokt-grade-v08") {
            allowed.push(user_dir);
        }
        for dir in model_dirs(
            "NOKT_GRADE_MODEL_DIR",
            "nokt-grade-v08",
            cached_config().grade_dir.as_deref(),
        ) {
            assert!(
                allowed.contains(&dir),
                "unexpected non-standard path in candidate dirs: {}",
                dir.display()
            );
        }
    }

    #[test]
    fn discover_bundle_in_prefers_ready_then_partial_then_user_install_dir()
    -> Result<(), Box<dyn std::error::Error>> {
        let root = tempfile::tempdir()?;
        let missing_dir = root.path().join("missing");
        let preferred_dir = root.path().join("user-models").join("nokt-grade-v08");

        let empty = discover_bundle_in(
            std::slice::from_ref(&missing_dir),
            Some(preferred_dir.clone()),
        );
        assert!(!empty.ready);
        assert_eq!(empty.bundle_dir, Some(preferred_dir.clone()));
        assert_eq!(empty.missing_files.len(), REQUIRED_MODEL_FILES.len() + 1);

        let partial_dir = root.path().join("partial");
        std::fs::create_dir_all(&partial_dir)?;
        std::fs::write(partial_dir.join(REQUIRED_MODEL_FILES[0]), b"stub")?;
        let partial = discover_bundle_in(
            &[missing_dir.clone(), partial_dir.clone()],
            Some(preferred_dir.clone()),
        );
        assert!(!partial.ready);
        assert_eq!(partial.bundle_dir, Some(partial_dir.clone()));
        assert!(
            !partial
                .missing_files
                .contains(&REQUIRED_MODEL_FILES[0].to_owned())
        );

        let ready_dir = root.path().join("ready");
        std::fs::create_dir_all(&ready_dir)?;
        for name in REQUIRED_MODEL_FILES {
            std::fs::write(ready_dir.join(name), b"stub")?;
        }
        std::fs::write(ready_dir.join(ort_dylib_filename()), b"stub")?;
        let ready = discover_bundle_in(&[partial_dir, ready_dir.clone()], Some(preferred_dir));
        assert!(ready.ready);
        assert_eq!(ready.bundle_dir, Some(ready_dir.clone()));
        assert_eq!(ready.ort_dylib, Some(ready_dir.join(ort_dylib_filename())));
        assert!(ready.missing_files.is_empty());
        Ok(())
    }
}
