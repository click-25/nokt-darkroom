//! Background local AI model management: path overrides, atomic install, SHA-256 audit, and recovery.

use std::path::PathBuf;
use std::sync::Arc;
use std::thread;

use nokt_ai::onnx::models::{
    LocalModelPack, LocalModelsConfigStore, LocalModelsSnapshot, inspect_local_models,
    install_model_files,
};
use nokt_ai::onnx::{reset_local_engines, set_active_models_config};
use nokt_types::UiLocale;

use crate::AppState;
use crate::ai::queues::{AiEventSink, InternalEvent};

fn spawn_model_task(
    sink: Arc<AiEventSink>,
    task: impl FnOnce() -> (LocalModelsSnapshot, String, bool) + Send + 'static,
) {
    let result = thread::Builder::new()
        .name("nokt-ai-models".into())
        .spawn(move || {
            let (snapshot, status, is_error) = task();
            if snapshot.grade.has_integrity_error || snapshot.semantic.has_integrity_error {
                nokt_ai::onnx::invalidate_sessions();
            }
            sink.push(InternalEvent::LocalModelsUpdated {
                snapshot: Box::new(snapshot),
                status,
                is_error,
            });
        });
    if let Err(err) = result {
        tracing::warn!(%err, "failed to spawn local model manager task");
    }
}

fn verification_message(snapshot: &LocalModelsSnapshot, zh: bool) -> (String, bool) {
    if snapshot.grade.has_integrity_error || snapshot.semantic.has_integrity_error {
        let msg = if zh {
            "模型校验失败，请检查标红的文件"
        } else {
            "Check failed. Review flagged files."
        };
        return (msg.to_owned(), true);
    }
    let files = snapshot.grade.files.iter().chain(&snapshot.semantic.files);
    let counted = files
        .clone()
        .filter(|file| file.actual_sha256.is_some())
        .count();
    let checked = files
        .filter(|file| {
            matches!(
                file.state,
                nokt_ai::onnx::models::ModelIntegrityState::Verified
            )
        })
        .count();
    let msg = match (counted, zh) {
        (0, true) => "未找到可校验的模型文件".to_owned(),
        (0, false) => "No model files to verify".to_owned(),
        (_, true) => format!("已匹配 {checked} 个模型，{} 个无校验值", counted - checked),
        (_, false) => format!(
            "{checked} verified, {} without a checksum",
            counted - checked
        ),
    };
    (msg, false)
}

impl AppState {
    /// Scans local offline models and ONNX Runtime off the UI thread (optionally verifying SHA-256).
    pub fn refresh_local_models_async(&mut self, verify_checksums: bool) {
        self.ai.semantic.clear_error();
        let sink = Arc::clone(&self.ai.ctx.sink);
        let zh = self.locale == UiLocale::ZhCn;
        spawn_model_task(sink, move || {
            let store = LocalModelsConfigStore::default_store();
            set_active_models_config(store.load().unwrap_or_default());
            let snapshot = inspect_local_models(&store, verify_checksums);
            let (status, is_error) = if verify_checksums {
                verification_message(&snapshot, zh)
            } else {
                (String::new(), false)
            };
            (snapshot, status, is_error)
        });
    }

    /// Sets or resets (`None`) the custom directory for an offline model pack and reloads workers.
    pub fn set_local_model_dir_async(&mut self, pack: LocalModelPack, dir: Option<PathBuf>) {
        self.ai.semantic.clear_error();
        self.cancel_semantic_selection();
        let sink = Arc::clone(&self.ai.ctx.sink);
        let zh = self.locale == UiLocale::ZhCn;
        spawn_model_task(sink, move || {
            let store = LocalModelsConfigStore::default_store();
            let mut cfg = match store.load() {
                Ok(cfg) => cfg,
                Err(err) => return (inspect_local_models(&store, false), err.to_string(), true),
            };
            match pack {
                LocalModelPack::GradeV08 => cfg.grade_dir = dir.clone(),
                LocalModelPack::Semantic => cfg.semantic_dir = dir.clone(),
            }
            let (status, is_error) = match store.save(&cfg) {
                Ok(()) => {
                    set_active_models_config(cfg);
                    reset_local_engines(false);
                    let msg = match (zh, dir.is_some()) {
                        (true, true) => "已更新模型目录并重置推理引擎",
                        (true, false) => "已恢复默认模型探测路径",
                        (false, true) => "Model directory saved and local engine reset",
                        (false, false) => "Restored default model discovery paths",
                    };
                    (msg.to_owned(), false)
                }
                Err(err) => (err.to_string(), true),
            };
            let snapshot = inspect_local_models(&store, false);
            (snapshot, status, is_error)
        });
    }

    /// Sets or resets (`None`) the custom ONNX Runtime shared library path.
    pub fn set_ort_dylib_path_async(&mut self, path: Option<PathBuf>) {
        self.ai.semantic.clear_error();
        self.cancel_semantic_selection();
        let sink = Arc::clone(&self.ai.ctx.sink);
        let zh = self.locale == UiLocale::ZhCn;
        spawn_model_task(sink, move || {
            let store = LocalModelsConfigStore::default_store();
            let mut cfg = match store.load() {
                Ok(cfg) => cfg,
                Err(err) => return (inspect_local_models(&store, false), err.to_string(), true),
            };
            cfg.ort_dylib_path = path.clone();
            let save_res = store.save(&cfg);
            if save_res.is_ok() {
                set_active_models_config(cfg);
                reset_local_engines(false);
            }
            let snapshot = inspect_local_models(&store, false);
            let (status, is_error) = match save_res {
                Err(err) => (err.to_string(), true),
                Ok(()) if snapshot.runtime.restart_required_to_switch => (
                    if zh {
                        "路径已保存，重启后切换运行库"
                    } else {
                        "Restart Nokt to switch runtimes."
                    }
                    .to_owned(),
                    false,
                ),
                Ok(()) => (
                    if zh {
                        if path.is_some() {
                            "已更新 ONNX Runtime 路径"
                        } else {
                            "已恢复默认 ONNX Runtime 探测"
                        }
                    } else if path.is_some() {
                        "ONNX Runtime path updated"
                    } else {
                        "Restored default ONNX Runtime discovery"
                    }
                    .to_owned(),
                    false,
                ),
            };
            (snapshot, status, is_error)
        });
    }

    /// Atomically installs selected `.onnx` files into the pack's active directory with SHA-256 check.
    pub fn install_local_model_files_async(&mut self, pack: LocalModelPack, sources: Vec<PathBuf>) {
        self.ai.semantic.clear_error();
        self.cancel_semantic_selection();
        let sink = Arc::clone(&self.ai.ctx.sink);
        let zh = self.locale == UiLocale::ZhCn;
        spawn_model_task(sink, move || {
            let store = LocalModelsConfigStore::default_store();
            let config = match store.load() {
                Ok(config) => config,
                Err(err) => return (inspect_local_models(&store, false), err.to_string(), true),
            };
            let target_dir = pack.directory(&config);
            let (status, is_error) = match install_model_files(pack, &sources, &target_dir) {
                Ok(names) => {
                    let count = names.len();
                    (
                        if zh {
                            format!("已安装 {count} 个文件")
                        } else {
                            format!("Files installed: {count}")
                        },
                        false,
                    )
                }
                Err(err) => (err.to_string(), true),
            };
            let snapshot = inspect_local_models(&store, true);
            let failed = match pack {
                LocalModelPack::GradeV08 => snapshot.grade.has_integrity_error,
                LocalModelPack::Semantic => snapshot.semantic.has_integrity_error,
            };
            if failed && !is_error {
                let msg = if zh {
                    "模型包仍有校验错误，请检查文件"
                } else {
                    "Integrity errors remain in this pack"
                };
                return (snapshot, msg.to_owned(), true);
            }
            (snapshot, status, is_error)
        });
    }

    /// Resets cached local ONNX inference sessions to recover from load or execution failures.
    pub fn reload_local_model_engines_async(&mut self, force_cpu: bool) {
        self.reload_with_store(force_cpu, LocalModelsConfigStore::default_store);
    }

    fn reload_with_store(
        &mut self,
        force_cpu: bool,
        store: impl FnOnce() -> LocalModelsConfigStore + Send + 'static,
    ) {
        self.ai.semantic.clear_error();
        self.cancel_semantic_selection();
        let sink = Arc::clone(&self.ai.ctx.sink);
        let zh = self.locale == UiLocale::ZhCn;
        spawn_model_task(sink, move || {
            reset_local_engines(force_cpu);
            let store = store();
            let snapshot = inspect_local_models(&store, false);
            let status = match (zh, force_cpu) {
                (true, true) => "已切换至 CPU，可重试",
                (true, false) => "已重载模型配置，可重试",
                (false, true) => "CPU mode enabled. Ready to retry.",
                (false, false) => "Model paths refreshed. Ready to retry.",
            };
            (snapshot, status.to_owned(), false)
        });
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;
    use crate::ai::AiUiEvent;

    #[test]
    fn refresh_and_reload_emit_local_models_updated_off_ui_thread()
    -> Result<(), Box<dyn std::error::Error>> {
        let mut state = AppState::default();
        // The user's installed models may require several GB of reads for a full audit.
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("models.json");
        let store = LocalModelsConfigStore::new(&path);
        store.save(&nokt_ai::onnx::models::LocalModelsConfig {
            grade_dir: Some(dir.path().join("grade")),
            semantic_dir: Some(dir.path().join("semantic")),
            ..Default::default()
        })?;
        state.reload_with_store(true, move || store);
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            for event in state.poll_ai_events() {
                if let AiUiEvent::LocalModelsUpdated {
                    snapshot, is_error, ..
                } = event
                {
                    assert!(!is_error);
                    assert_eq!(snapshot.config_path, path);
                    assert!(snapshot.runtime.cpu_fallback_active);
                    // Reset back to normal accel mode so other tests aren't affected.
                    reset_local_engines(false);
                    return Ok(());
                }
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        Err("timed out waiting for LocalModelsUpdated".into())
    }
}
