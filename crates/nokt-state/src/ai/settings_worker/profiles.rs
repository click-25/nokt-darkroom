//! Profile CRUD persistence jobs executed on the AI settings background worker.

use nokt_ai::config::{AiProfileDraft, SecretInputChange, generate_profile_id};
use nokt_ai::endpoint::{profile_secret_binding, validate_profile_draft};

use crate::ai::queues::{AiBgContext, SavedSettings};
use crate::ai::settings_util::{build_snapshot, localize_ai_error};
use crate::ai::worker_util::secret_ai_error;

use super::secrets_tx::{apply_secret_change, capture_old_secrets, restore_old_secrets};
use super::{install_shared, read_shared};

pub(super) fn save_profile_job(
    ctx: &AiBgContext,
    zh: bool,
    task_id: u64,
    draft: &AiProfileDraft,
    secret_change: &SecretInputChange,
) -> Result<SavedSettings, String> {
    validate_profile_draft(draft).map_err(|err| localize_ai_error(&err, zh))?;
    let current = read_shared(ctx)?;
    let id = draft
        .id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| {
            let mut candidate = generate_profile_id(task_id);
            while current.profile(&candidate).is_some() {
                candidate.push('x');
            }
            candidate
        });
    let previous = current.profile(&id).cloned();
    let mut new_profile = draft.to_profile(id.clone(), previous.as_ref().map_or(0, |p| p.revision));
    let selected = new_profile
        .last_model_id
        .take()
        .filter(|model| new_profile.models.iter().any(|m| m.id == *model));
    let previous_model = previous
        .as_ref()
        .and_then(|prev| prev.last_model_id.as_deref())
        .filter(|model| new_profile.models.iter().any(|m| m.id == *model))
        .map(str::to_owned);
    new_profile.last_model_id = selected
        .or(previous_model)
        .or_else(|| new_profile.models.first().map(|m| m.id.clone()));
    let old_binding = previous
        .as_ref()
        .and_then(|p| profile_secret_binding(p).ok());
    let new_binding =
        profile_secret_binding(&new_profile).map_err(|err| localize_ai_error(&err, zh))?;
    let old = capture_old_secrets(&ctx.secrets, previous.as_ref(), old_binding.as_deref())
        .map_err(|err| localize_ai_error(&err, zh))?;
    apply_secret_change(
        &ctx.secrets,
        previous.as_ref(),
        &mut new_profile,
        secret_change,
        &old,
        &new_binding,
    )
    .map_err(|err| localize_ai_error(&err, zh))?;

    let mut new_file = current.clone();
    match new_file.profiles.iter().position(|p| p.id == id) {
        Some(index) => new_file.profiles[index] = new_profile,
        None => new_file.profiles.push(new_profile),
    }
    if new_file.active_profile_id.is_none() {
        new_file.active_profile_id = Some(id.clone());
    }
    if let Err(err) = ctx.store.save(&new_file) {
        restore_old_secrets(ctx, &old, Some(&new_binding));
        let message = if zh {
            format!("无法保存 AI 设置，已保留旧配置：{err}")
        } else {
            format!("Could not save AI settings; previous configuration kept: {err}")
        };
        return Err(message);
    }
    if let Ok(mut lists) = ctx.model_lists.lock() {
        lists.remove(&id);
    }
    let installed = install_shared(ctx, new_file)?;
    let snapshot = build_snapshot(ctx, &installed);
    Ok(SavedSettings { snapshot })
}

pub(super) fn duplicate_profile_job(
    ctx: &AiBgContext,
    zh: bool,
    task_id: u64,
    profile_id: &str,
) -> Result<SavedSettings, String> {
    let current = read_shared(ctx)?;
    let Some(source) = current.profile(profile_id).cloned() else {
        return Err(if zh {
            "要复制的配置不存在。".into()
        } else {
            "Profile to duplicate does not exist.".into()
        });
    };
    let mut new_id = generate_profile_id(task_id);
    while current.profile(&new_id).is_some() {
        new_id.push('x');
    }
    let mut copy = source.clone();
    copy.id = new_id;
    copy.name = if zh {
        format!("{} 副本", source.name)
    } else {
        format!("{} copy", source.name)
    };
    copy.revision = 1;
    copy.remember_secret = false;
    copy.env_var_name = None;
    let mut new_file = current;
    new_file.profiles.push(copy);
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

pub(super) fn delete_profile_job(
    ctx: &AiBgContext,
    zh: bool,
    profile_id: &str,
) -> Result<SavedSettings, String> {
    let current = read_shared(ctx)?;
    let Some(previous) = current.profile(profile_id).cloned() else {
        return Err(if zh {
            "要删除的配置不存在。".into()
        } else {
            "Profile to delete does not exist.".into()
        });
    };
    let old_binding = profile_secret_binding(&previous).ok();
    let old = capture_old_secrets(&ctx.secrets, Some(&previous), old_binding.as_deref())
        .map_err(|err| localize_ai_error(&err, zh))?;
    if let Some(binding) = old_binding.as_deref()
        && (old.old_keyring.is_some() || old.old_remember)
    {
        ctx.secrets
            .delete_keyring(binding)
            .map_err(|err| localize_ai_error(&secret_ai_error(err), zh))?;
    }
    if let Some(binding) = old_binding.as_deref() {
        ctx.secrets
            .clear_session(binding)
            .map_err(|err| localize_ai_error(&secret_ai_error(err), zh))?;
    }
    let mut new_file = current;
    new_file.profiles.retain(|p| p.id != profile_id);
    if new_file.active_profile_id.as_deref() == Some(profile_id) {
        new_file.active_profile_id = new_file.profiles.first().map(|p| p.id.clone());
    }
    if let Err(err) = ctx.store.save(&new_file) {
        restore_old_secrets(ctx, &old, None);
        return Err(if zh {
            format!("无法保存 AI 设置，已保留旧配置：{err}")
        } else {
            format!("Could not save AI settings; previous configuration kept: {err}")
        });
    }
    if let Ok(mut lists) = ctx.model_lists.lock() {
        lists.remove(profile_id);
    }
    let installed = install_shared(ctx, new_file)?;
    let snapshot = build_snapshot(ctx, &installed);
    Ok(SavedSettings { snapshot })
}
