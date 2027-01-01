//! Transactional secret snapshot, mutation, and rollback for AI profile persistence.

use nokt_ai::config::{AiProfile, SecretInputChange};
use nokt_ai::error::AiError;
use nokt_ai::secrets::{SecretValue, SecretsManager};

use crate::ai::queues::AiBgContext;
use crate::ai::worker_util::secret_ai_error;

pub(super) struct OldSecrets {
    pub(super) old_binding: Option<String>,
    pub(super) old_session: Option<SecretValue>,
    pub(super) old_keyring: Option<SecretValue>,
    pub(super) old_remember: bool,
}

pub(super) fn restore_old_secrets(ctx: &AiBgContext, old: &OldSecrets, new_binding: Option<&str>) {
    let secrets = &ctx.secrets;
    if let Some(nb) = new_binding {
        let _ = secrets.clear_session(nb);
        if old.old_binding.as_deref() != Some(nb) {
            let _ = secrets.delete_keyring(nb);
        }
    }
    if let Some(ob) = old.old_binding.as_deref() {
        let _ = secrets.clear_session(ob);
        if let Some(secret) = &old.old_session {
            let _ = secrets.set_session(ob, secret.clone());
        }
        if let Some(secret) = &old.old_keyring {
            let _ = secrets.store_keyring(ob, secret);
        } else if old.old_remember {
            let _ = secrets.delete_keyring(ob);
        }
    }
}

pub(super) fn capture_old_secrets(
    secrets: &SecretsManager,
    previous: Option<&AiProfile>,
    old_binding: Option<&str>,
) -> Result<OldSecrets, AiError> {
    let old_session = match old_binding {
        Some(binding) => secrets.session_secret(binding).map_err(secret_ai_error)?,
        None => None,
    };
    let old_remember = previous.is_some_and(|p| p.remember_secret);
    let old_keyring = match (old_binding, old_remember) {
        (Some(binding), true) => secrets.keyring_secret(binding).map_err(secret_ai_error)?,
        _ => None,
    };
    Ok(OldSecrets {
        old_binding: old_binding.map(str::to_owned),
        old_session,
        old_keyring,
        old_remember,
    })
}

pub(super) fn apply_secret_change(
    secrets: &SecretsManager,
    previous: Option<&AiProfile>,
    new_profile: &mut AiProfile,
    change: &SecretInputChange,
    old: &OldSecrets,
    new_binding: &str,
) -> Result<(), AiError> {
    let old_has_stored = old.old_session.is_some() || old.old_keyring.is_some();
    let old_env_bound = previous
        .and_then(|p| p.env_var_name.as_deref())
        .is_some_and(|v| !v.trim().is_empty());
    let new_env = new_profile
        .env_var_name
        .as_deref()
        .is_some_and(|v| !v.trim().is_empty());
    let old_binding = old.old_binding.as_deref();
    let same_binding = old_binding == Some(new_binding);
    // A destination change cannot silently carry an environment credential along.
    if !same_binding
        && old_env_bound
        && new_env
        && matches!(
            change,
            SecretInputChange::KeepExisting | SecretInputChange::Unremember
        )
        && previous
            .and_then(|p| p.env_var_name.as_deref())
            .map(str::trim)
            .zip(new_profile.env_var_name.as_deref().map(str::trim))
            .is_some_and(|(a, b)| a.eq_ignore_ascii_case(b))
    {
        return Err(AiError::Config(
            "destination changed; clear or replace the environment binding before saving".into(),
        ));
    }
    match change {
        SecretInputChange::KeepExisting => {
            if !same_binding {
                if let Some(ob) = old_binding {
                    // Destination or auth changed: old credential must never move silently.
                    if new_profile.auth.requires_secret()
                        && !new_env
                        && (old_has_stored || old_env_bound)
                    {
                        return Err(AiError::Config(
                            "endpoint or authentication changed; re-enter the secret to rebind"
                                .into(),
                        ));
                    }
                    secrets.clear_session(ob).map_err(secret_ai_error)?;
                    if old.old_keyring.is_some() || old.old_remember {
                        secrets.delete_keyring(ob).map_err(secret_ai_error)?;
                    }
                }
            } else if old_env_bound
                && !new_env
                && !old_has_stored
                && previous.is_some()
                && new_profile.auth.requires_secret()
            {
                return Err(AiError::Config(
                    "enter a secret after removing the environment variable binding".into(),
                ));
            }
            if !new_env && same_binding {
                if new_profile.remember_secret {
                    if let Some(secret) = old.old_keyring.clone().or(old.old_session.clone()) {
                        secrets
                            .store_keyring(new_binding, &secret)
                            .map_err(secret_ai_error)?;
                        secrets
                            .set_session(new_binding, secret)
                            .map_err(secret_ai_error)?;
                    }
                } else if old.old_remember || old.old_keyring.is_some() {
                    if let Some(secret) = old.old_keyring.clone().or(old.old_session.clone()) {
                        secrets
                            .set_session(new_binding, secret)
                            .map_err(secret_ai_error)?;
                    }
                    secrets
                        .delete_keyring(new_binding)
                        .map_err(secret_ai_error)?;
                }
            }
            Ok(())
        }
        SecretInputChange::Set(value) => {
            let trimmed = value.trim();
            if trimmed.is_empty() {
                return Err(AiError::Config("secret cannot be empty".into()));
            }
            let secret = SecretValue::new(trimmed.to_owned());
            new_profile.env_var_name = None;
            if let Some(ob) = old_binding
                && !same_binding
            {
                secrets.clear_session(ob).map_err(secret_ai_error)?;
                if old.old_keyring.is_some() || old.old_remember {
                    secrets.delete_keyring(ob).map_err(secret_ai_error)?;
                }
            }
            if new_profile.remember_secret {
                secrets
                    .store_keyring(new_binding, &secret)
                    .map_err(secret_ai_error)?;
            } else if same_binding && (old.old_remember || old.old_keyring.is_some()) {
                secrets
                    .delete_keyring(new_binding)
                    .map_err(secret_ai_error)?;
            }
            secrets
                .set_session(new_binding, secret)
                .map_err(secret_ai_error)?;
            Ok(())
        }
        SecretInputChange::Clear => {
            new_profile.env_var_name = None;
            new_profile.remember_secret = false;
            secrets
                .clear_session(new_binding)
                .map_err(secret_ai_error)?;
            if let Some(ob) = old_binding
                && !same_binding
            {
                secrets.clear_session(ob).map_err(secret_ai_error)?;
            }
            if same_binding && (old.old_remember || old.old_keyring.is_some()) {
                secrets
                    .delete_keyring(new_binding)
                    .map_err(secret_ai_error)?;
            }
            if let Some(ob) = old_binding
                && !same_binding
                && (old.old_keyring.is_some() || old.old_remember)
            {
                secrets.delete_keyring(ob).map_err(secret_ai_error)?;
            }
            Ok(())
        }
        SecretInputChange::Unremember => {
            new_profile.remember_secret = false;
            if same_binding {
                if let Some(secret) = old.old_keyring.clone().or(old.old_session.clone()) {
                    secrets
                        .set_session(new_binding, secret)
                        .map_err(secret_ai_error)?;
                }
                if old.old_keyring.is_some() || old.old_remember {
                    secrets
                        .delete_keyring(new_binding)
                        .map_err(secret_ai_error)?;
                }
            } else if let Some(ob) = old_binding {
                if old.old_keyring.is_some() || old.old_remember {
                    secrets.delete_keyring(ob).map_err(secret_ai_error)?;
                }
                if old.old_session.is_some() {
                    secrets.clear_session(ob).map_err(secret_ai_error)?;
                }
            }
            Ok(())
        }
    }
}
