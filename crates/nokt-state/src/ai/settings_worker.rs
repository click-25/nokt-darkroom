//! Background settings worker: atomic `ai.json`, credential isolation, model refresh and tests.

mod profiles;
mod secrets_tx;

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use nokt_ai::config::{AiGlobalSettings, AiProfileDraft, AiSettingsFile, SecretInputChange};
use nokt_ai::error::AiError;

use crate::ai::queues::{AiBgContext, InternalEvent, LoadedSettings, SavedSettings};
use crate::ai::settings_test::run_test_job;
use crate::ai::settings_util::{build_snapshot, localize_ai_error};
use crate::ai::types::AiTestKind;
use crate::ai::worker_util::cancel_fn;
use crate::decode_queue::CancellationToken;

use profiles::{delete_profile_job, duplicate_profile_job, save_profile_job};

pub(crate) enum SettingsJobKind {
    Load,
    SaveProfile {
        task_id: u64,
        draft: Box<AiProfileDraft>,
        secret_change: Box<SecretInputChange>,
    },
    DuplicateProfile {
        task_id: u64,
        profile_id: String,
    },
    DeleteProfile {
        profile_id: String,
    },
    SaveGlobal {
        settings: AiGlobalSettings,
    },
    RefreshModels {
        task_id: u64,
        profile_id: String,
    },
    Test {
        task_id: u64,
        profile_id: String,
        model_id: Option<String>,
        kind: AiTestKind,
    },
    PersistSelection,
}

pub(crate) struct SettingsJob {
    pub kind: SettingsJobKind,
    /// 0 = non-filtered background persistence (load / selection); otherwise dialog epoch.
    pub epoch: u64,
    pub zh: bool,
    pub ctx: Arc<AiBgContext>,
    pub token: CancellationToken,
}

impl SettingsJob {
    pub fn epoch(&self) -> u64 {
        self.epoch
    }

    pub fn run_if_current(&self) {
        let current = self.ctx.settings_epoch.load(Ordering::SeqCst);
        if self.epoch != 0 && (self.epoch != current || self.token.is_cancelled()) {
            return;
        }
        match &self.kind {
            SettingsJobKind::Load => self.run_load(),
            SettingsJobKind::SaveProfile {
                task_id,
                draft,
                secret_change,
            } => {
                let result = save_profile_job(&self.ctx, self.zh, *task_id, draft, secret_change);
                self.ctx.sink.push(InternalEvent::SettingsSaved {
                    epoch: self.epoch,
                    result,
                });
            }
            SettingsJobKind::DuplicateProfile {
                task_id,
                profile_id,
            } => {
                let result = duplicate_profile_job(&self.ctx, self.zh, *task_id, profile_id);
                self.ctx.sink.push(InternalEvent::SettingsSaved {
                    epoch: self.epoch,
                    result,
                });
            }
            SettingsJobKind::DeleteProfile { profile_id } => {
                let result = delete_profile_job(&self.ctx, self.zh, profile_id);
                self.ctx.sink.push(InternalEvent::SettingsSaved {
                    epoch: self.epoch,
                    result,
                });
            }
            SettingsJobKind::SaveGlobal { settings } => {
                let result = save_global_job(&self.ctx, self.zh, settings);
                self.ctx.sink.push(InternalEvent::SettingsSaved {
                    epoch: self.epoch,
                    result,
                });
            }
            SettingsJobKind::RefreshModels {
                task_id,
                profile_id,
            } => {
                let result = refresh_models_job(&self.ctx, self.zh, profile_id, &self.token);
                self.ctx.sink.push(InternalEvent::ModelsRefreshed {
                    epoch: self.epoch,
                    task_id: *task_id,
                    profile_id: profile_id.clone(),
                    result,
                });
            }
            SettingsJobKind::Test {
                task_id,
                profile_id,
                model_id,
                kind,
            } => {
                let result = run_test_job(
                    &self.ctx,
                    self.zh,
                    *task_id,
                    profile_id,
                    model_id.as_deref(),
                    *kind,
                    &self.token,
                );
                self.ctx.sink.push(InternalEvent::ConnectionTested {
                    epoch: self.epoch,
                    task_id: *task_id,
                    profile_id: profile_id.clone(),
                    kind: *kind,
                    result,
                });
            }
            SettingsJobKind::PersistSelection => self.run_persist_selection(),
        }
    }

    fn run_load(&self) {
        let result = (|| -> Result<LoadedSettings, String> {
            let file = match self.ctx.store.load() {
                Ok(file) => file.sanitized(),
                Err(err) => {
                    let ai_err: AiError = err.into();
                    return Err(localize_ai_error(&ai_err, self.zh));
                }
            };
            if let Ok(mut shared) = self.ctx.shared_file.lock() {
                *shared = file.clone();
            }
            if let Ok(mut lists) = self.ctx.model_lists.lock() {
                lists.clear();
            }
            let snapshot = build_snapshot(&self.ctx, &file);
            Ok(LoadedSettings { snapshot })
        })();
        self.ctx.sink.push(InternalEvent::SettingsLoaded { result });
    }

    fn run_persist_selection(&self) {
        let file = match self.ctx.shared_file.lock() {
            Ok(shared) => shared.clone(),
            Err(_) => return,
        };
        if let Err(err) = self.ctx.store.save(&file) {
            let message = if self.zh {
                format!("无法保存当前 AI 选择：{err}")
            } else {
                format!("Could not persist the current AI selection: {err}")
            };
            self.ctx.sink.push(InternalEvent::Notice {
                message,
                is_error: true,
            });
        }
    }
}

pub(super) fn read_shared(ctx: &AiBgContext) -> Result<AiSettingsFile, String> {
    ctx.shared_file
        .lock()
        .map(|guard| guard.clone())
        .map_err(|_| "settings state lock poisoned".to_string())
}

/// Installs a new settings file while preserving concurrent UI selection changes.
pub(super) fn install_shared(
    ctx: &AiBgContext,
    new_file: AiSettingsFile,
) -> Result<AiSettingsFile, String> {
    let mut guard = ctx
        .shared_file
        .lock()
        .map_err(|_| "settings state lock poisoned".to_string())?;
    let previous_active = guard.active_profile_id.clone();
    let previous_models: std::collections::HashMap<String, Option<String>> = guard
        .profiles
        .iter()
        .map(|p| (p.id.clone(), p.last_model_id.clone()))
        .collect();
    let mut merged = new_file;
    if let Some(active) = previous_active
        && merged.profiles.iter().any(|p| p.id == active)
    {
        merged.active_profile_id = Some(active);
    }
    for profile in &mut merged.profiles {
        if let Some(Some(model)) = previous_models.get(&profile.id)
            && profile.models.iter().any(|m| &m.id == model)
        {
            profile.last_model_id = Some(model.clone());
        }
    }
    *guard = merged.clone();
    Ok(merged)
}

fn save_global_job(
    ctx: &AiBgContext,
    zh: bool,
    settings: &AiGlobalSettings,
) -> Result<SavedSettings, String> {
    let current = read_shared(ctx)?;
    let mut new_file = current;
    new_file.global = settings.clone().sanitized();
    if let Err(err) = ctx.store.save(&new_file) {
        return Err(if zh {
            format!("无法保存 AI 设置，已保留旧配置：{err}")
        } else {
            format!("Could not save AI settings; previous configuration kept: {err}")
        });
    }
    let installed = install_shared(ctx, new_file)?;
    let snapshot = build_snapshot(ctx, &installed);
    Ok(SavedSettings { snapshot })
}

fn refresh_models_job(
    ctx: &AiBgContext,
    zh: bool,
    profile_id: &str,
    token: &CancellationToken,
) -> Result<Vec<String>, String> {
    let file = read_shared(ctx)?;
    let Some(profile) = file.profile(profile_id).cloned() else {
        return Err(if zh {
            "配置不存在。".into()
        } else {
            "Profile does not exist.".into()
        });
    };
    let cancel = cancel_fn(token);
    let timeout = Duration::from_secs(u64::from(profile.timeout_secs.max(1)));
    let result = (|| -> Result<Vec<String>, AiError> {
        let secret = crate::ai::settings_util::resolve_profile_secret(&profile, &ctx.secrets)?;
        nokt_ai::engine::refresh_models(
            &profile,
            secret.as_ref(),
            ctx.transport.as_ref(),
            &cancel,
            timeout,
        )
    })();
    match result {
        Ok(models) => {
            if let Ok(mut lists) = ctx.model_lists.lock() {
                lists.insert(profile_id.to_owned(), models.clone());
            }
            Ok(models)
        }
        Err(err) => Err(localize_ai_error(&err, zh)),
    }
}
