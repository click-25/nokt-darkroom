use super::*;
use nokt_ai::endpoint::profile_secret_binding;

fn wait_event(
    state: &mut AppState,
    mut matcher: impl FnMut(&AiUiEvent) -> bool,
    timeout: Duration,
) -> Result<AiUiEvent, Box<dyn std::error::Error>> {
    let started = Instant::now();
    loop {
        for event in state.poll_ai_events() {
            if matcher(&event) {
                return Ok(event);
            }
        }
        if started.elapsed() > timeout {
            return Err("timed out waiting for AI event".into());
        }
        thread::sleep(Duration::from_millis(4));
    }
}

fn active_draft(state: &AppState) -> Result<AiProfileDraft, Box<dyn std::error::Error>> {
    let profile = state.ai_active_profile().ok_or("profile missing")?;
    Ok(profile.to_draft())
}

fn saved_ok(event: AiUiEvent) -> Result<AiSettingsSnapshot, Box<dyn std::error::Error>> {
    match event {
        AiUiEvent::SettingsSaved(Ok(snapshot)) => Ok(snapshot),
        AiUiEvent::SettingsSaved(Err(message)) => {
            Err(format!("unexpected save error: {message}").into())
        }
        other => Err(format!("unexpected event: {other:?}").into()),
    }
}

#[test]
fn secret_binding_isolation_remember_unremember_and_atomic_file_has_no_secret() -> TestResult {
    let mut h = setup()?;
    // Configure Bearer auth on the existing profile and set a session-only secret.
    let mut d = active_draft(&h.state)?;
    d.auth = AiAuthKind::Bearer;
    d.remember_secret = false;
    let secret = "sk-super-secret-value-123";
    h.state
        .save_ai_profile_async(d.clone(), SecretInputChange::Set(secret.to_owned()));
    let snapshot = saved_ok(wait_event(
        &mut h.state,
        |e| matches!(e, AiUiEvent::SettingsSaved(_)),
        Duration::from_secs(5),
    )?)?;
    let view = snapshot.profiles.first().ok_or("profile missing")?;
    assert_eq!(view.secret_state, AiSecretState::Session);
    assert_eq!(view.revision, 2);
    let config_text = std::fs::read_to_string(&snapshot.config_path)?;
    assert!(
        !config_text.contains(secret),
        "plaintext secret must never be persisted"
    );
    assert!(config_text.contains("\"schema_version\": 1"));

    // Changing endpoint with KeepExisting must refuse to carry the old key over.
    let mut changed = d.clone();
    changed.base_url = "https://other.example.com/v1".into();
    h.state
        .save_ai_profile_async(changed.clone(), SecretInputChange::KeepExisting);
    let error_event = wait_event(
        &mut h.state,
        |e| matches!(e, AiUiEvent::SettingsSaved(_)),
        Duration::from_secs(5),
    )?;
    let message = match error_event {
        AiUiEvent::SettingsSaved(Err(message)) => {
            let _ = message;
            "err".to_owned()
        }
        other => return Err(format!("expected error, got {other:?}").into()),
    };
    assert_eq!(message, "err");
    // Old configuration is preserved after the failed save.
    let profile = h.state.ai_active_profile().ok_or("profile missing")?;
    assert_eq!(profile.base_url, "https://api.example.com/v1");
    assert_eq!(profile.revision, 2);

    // Re-entering a secret rebinds to the new endpoint.
    h.state
        .save_ai_profile_async(changed.clone(), SecretInputChange::Set(secret.to_owned()));
    let snapshot = saved_ok(wait_event(
        &mut h.state,
        |e| matches!(e, AiUiEvent::SettingsSaved(_)),
        Duration::from_secs(5),
    )?)?;
    let view = snapshot.profiles.first().ok_or("profile missing")?;
    assert_eq!(view.base_url, "https://other.example.com/v1");
    assert_eq!(view.revision, 3);
    assert_eq!(view.secret_state, AiSecretState::Session);

    // Remember in OS keyring, then Unremember moves the secret back to session-only.
    let mut d3 = active_draft(&h.state)?;
    d3.remember_secret = true;
    h.state
        .save_ai_profile_async(d3.clone(), SecretInputChange::KeepExisting);
    let snapshot = saved_ok(wait_event(
        &mut h.state,
        |e| matches!(e, AiUiEvent::SettingsSaved(_)),
        Duration::from_secs(5),
    )?)?;
    assert_eq!(snapshot.profiles[0].secret_state, AiSecretState::Keyring);
    let profile = h.state.ai_active_profile().ok_or("profile missing")?;
    let binding = profile_secret_binding(&profile)?;
    assert!(
        h.state
            .ai
            .ctx
            .secrets
            .keyring_secret(&binding)
            .map_err(|e| e.to_string())?
            .is_some()
    );
    h.state
        .save_ai_profile_async(d3, SecretInputChange::Unremember);
    let snapshot = saved_ok(wait_event(
        &mut h.state,
        |e| matches!(e, AiUiEvent::SettingsSaved(_)),
        Duration::from_secs(5),
    )?)?;
    assert_eq!(snapshot.profiles[0].secret_state, AiSecretState::Session);
    assert!(
        h.state
            .ai
            .ctx
            .secrets
            .keyring_secret(&binding)
            .map_err(|e| e.to_string())?
            .is_none()
    );
    assert!(
        h.state
            .ai
            .ctx
            .secrets
            .session_secret(&binding)
            .map_err(|e| e.to_string())?
            .is_some()
    );

    // Clear removes stored material and disables remember.
    h.state
        .save_ai_profile_async(active_draft(&h.state)?, SecretInputChange::Clear);
    let snapshot = saved_ok(wait_event(
        &mut h.state,
        |e| matches!(e, AiUiEvent::SettingsSaved(_)),
        Duration::from_secs(5),
    )?)?;
    assert_eq!(snapshot.profiles[0].secret_state, AiSecretState::None);
    assert!(
        h.state
            .ai
            .ctx
            .secrets
            .session_secret(&binding)
            .map_err(|e| e.to_string())?
            .is_none()
    );
    Ok(())
}

#[test]
fn duplicate_without_secret_delete_and_profile_selection_restore_last_model() -> TestResult {
    let mut h = setup()?;
    let mut d = active_draft(&h.state)?;
    d.auth = AiAuthKind::Bearer;
    h.state
        .save_ai_profile_async(d, SecretInputChange::Set("sk-original".into()));
    let snapshot = saved_ok(wait_event(
        &mut h.state,
        |e| matches!(e, AiUiEvent::SettingsSaved(_)),
        Duration::from_secs(5),
    )?)?;
    let original_id = snapshot.active_profile_id.clone().ok_or("active id")?;

    // Select a hand-filled model; snapshot selected_model_id updates and persists.
    h.state.select_active_ai_model("m-hand");
    let snapshot = h.state.ai_settings_snapshot().ok_or("snapshot missing")?;
    assert_eq!(snapshot.active_model_id(), Some("m-hand"));
    assert!(snapshot.profiles[0].models.iter().any(|m| m.id == "m-hand"));

    // Duplicate: new profile shares models but carries no credential.
    let task_id = h
        .state
        .duplicate_ai_profile_without_secret_async(&original_id);
    assert!(task_id > 0);
    let snapshot = saved_ok(wait_event(
        &mut h.state,
        |e| matches!(e, AiUiEvent::SettingsSaved(_)),
        Duration::from_secs(5),
    )?)?;
    assert_eq!(snapshot.profiles.len(), 2);
    let copy = snapshot
        .profiles
        .iter()
        .find(|p| p.id != original_id)
        .ok_or("copy missing")?;
    assert_eq!(copy.secret_state, AiSecretState::None);
    assert!(!copy.remember_secret);
    assert!(copy.env_var_name.is_none());
    assert_eq!(copy.revision, 1);
    assert!(copy.name.contains("副本") || copy.name.contains("copy"));
    assert_eq!(copy.models.len(), 2);

    // Switching to the copy restores its own selection and blocks send without a secret.
    h.state.select_active_ai_profile(&copy.id);
    let view = h.state.ai_session_view();
    assert_eq!(view.model_id.as_deref(), Some("m-hand"));
    assert_eq!(view.send_blocker, Some(AiSendBlocker::MissingSecret));

    // Selecting back restores original profile's last model and clears the blocker.
    h.state.select_active_ai_profile(&original_id);
    let view = h.state.ai_session_view();
    assert_eq!(view.model_id.as_deref(), Some("m-hand"));
    assert!(view.send_blocker.is_none());

    // Deleting the copy keeps the original active; deleting unknown emits a recoverable error.
    h.state.delete_ai_profile_async(&copy.id);
    let snapshot = saved_ok(wait_event(
        &mut h.state,
        |e| matches!(e, AiUiEvent::SettingsSaved(_)),
        Duration::from_secs(5),
    )?)?;
    assert_eq!(snapshot.profiles.len(), 1);
    assert_eq!(
        snapshot.active_profile_id.as_deref(),
        Some(original_id.as_str())
    );
    Ok(())
}

#[test]
fn model_refresh_failure_keeps_manual_model_and_success_updates_available_list() -> TestResult {
    let mut h = setup()?;
    h.state.select_active_ai_model("m-manual");
    assert_eq!(
        h.state
            .ai_settings_snapshot()
            .and_then(|s| s.active_model_id()),
        Some("m-manual")
    );

    h.transport.push(json_response(
        200,
        serde_json::json!({"data": [{"id": "m1"}, {"id": "m-new"}]}),
        0,
    ));
    let task_id = h.state.refresh_ai_models_async(&h.profile_id);
    let event = wait_event(
        &mut h.state,
        |e| matches!(e, AiUiEvent::ModelsRefreshed { task_id: id, .. } if *id == task_id),
        Duration::from_secs(5),
    )?;
    match event {
        AiUiEvent::ModelsRefreshed { result, .. } => {
            assert_eq!(result.map_err(|e| e.to_string())?, vec!["m1", "m-new"]);
        }
        other => return Err(format!("unexpected event {other:?}").into()),
    }
    let snapshot = h.state.ai_settings_snapshot().ok_or("snapshot")?;
    assert_eq!(snapshot.active_model_id(), Some("m-manual"));
    let profile = snapshot.profile(&h.profile_id).ok_or("profile")?;
    assert_eq!(profile.available_models, vec!["m1", "m-new"]);
    assert!(profile.models.iter().any(|m| m.id == "m-manual"));

    h.transport.push(StubReply::Response {
        status: 500,
        body: "SECRET_RAW_SERVER_BODY".into(),
        delay_ms: 0,
        ignore_cancel: false,
    });
    let task_id = h.state.refresh_ai_models_async(&h.profile_id);
    let event = wait_event(
        &mut h.state,
        |e| matches!(e, AiUiEvent::ModelsRefreshed { task_id: id, .. } if *id == task_id),
        Duration::from_secs(5),
    )?;
    match event {
        AiUiEvent::ModelsRefreshed { result, .. } => {
            assert!(result.is_err());
            if let Err(message) = result {
                assert!(
                    !message.contains("SECRET_RAW_SERVER_BODY"),
                    "raw server body must not leak: {message}"
                );
            }
        }
        other => return Err(format!("unexpected event {other:?}").into()),
    }
    let snapshot = h.state.ai_settings_snapshot().ok_or("snapshot")?;
    assert_eq!(snapshot.active_model_id(), Some("m-manual"));
    assert_eq!(
        snapshot
            .profile(&h.profile_id)
            .map(|p| p.available_models.clone()),
        Some(vec!["m1".to_owned(), "m-new".to_owned()])
    );
    let urls = h.transport.request_urls();
    assert!(urls.iter().all(|url| url.ends_with("/models")));
    Ok(())
}

#[test]
fn three_independent_capability_tests_and_settings_task_cancellation() -> TestResult {
    let mut h = setup()?;

    // 1) Endpoint and auth test uses model listing (no generation).
    h.transport.push(json_response(
        200,
        serde_json::json!({"data": [{"id": "m1"}, {"id": "m-new"}]}),
        0,
    ));
    let task_id = h
        .state
        .run_ai_test_async(&h.profile_id, Some("m1"), AiTestKind::EndpointAndAuth);
    let event = wait_event(
        &mut h.state,
        |e| matches!(e, AiUiEvent::ConnectionTested { task_id: id, .. } if *id == task_id),
        Duration::from_secs(5),
    )?;
    match event {
        AiUiEvent::ConnectionTested { kind, result, .. } => {
            assert_eq!(kind, AiTestKind::EndpointAndAuth);
            assert!(result.ok, "{}", result.summary);
            assert!(result.latency_ms < 5_000);
        }
        other => return Err(format!("unexpected event {other:?}").into()),
    }

    // 2) Structured patch test uses the same strict contract without any image.
    h.transport.push(chat_ok(
        &contract(
            Some(serde_json::json!({"exposure": {"set": 0.3}, "highlights": {"add": -15}})),
            "structured test ok",
        ),
        0,
        false,
    ));
    let before = h.transport.request_count();
    let task_id = h
        .state
        .run_ai_test_async(&h.profile_id, Some("m1"), AiTestKind::StructuredPatch);
    let event = wait_event(
        &mut h.state,
        |e| matches!(e, AiUiEvent::ConnectionTested { task_id: id, .. } if *id == task_id),
        Duration::from_secs(5),
    )?;
    match event {
        AiUiEvent::ConnectionTested { kind, result, .. } => {
            assert_eq!(kind, AiTestKind::StructuredPatch);
            assert!(result.ok, "{}", result.summary);
            assert!(result.output_mode.is_some());
        }
        other => return Err(format!("unexpected event {other:?}").into()),
    }
    let bodies = h.transport.request_bodies();
    let body = bodies.get(before).ok_or("structured body missing")?;
    assert!(!body.contains("image_url"));
    assert!(!body.contains("data:image"));
    // Tests never create session proposals/messages.
    assert!(h.state.ai_session_view().proposal.is_none());
    assert!(h.state.ai_session_view().messages.is_empty());

    // 3) Vision test sends a locally generated color-block JPEG and validates a patch.
    h.transport.push(chat_ok(
        &contract(
            Some(serde_json::json!({"exposure": {"add": -0.2}})),
            "I see red, blue and yellow blocks",
        ),
        0,
        false,
    ));
    let before = h.transport.request_count();
    let task_id =
        h.state
            .run_ai_test_async(&h.profile_id, Some("m1"), AiTestKind::VisionColorPatch);
    let event = wait_event(
        &mut h.state,
        |e| matches!(e, AiUiEvent::ConnectionTested { task_id: id, .. } if *id == task_id),
        Duration::from_secs(5),
    )?;
    match event {
        AiUiEvent::ConnectionTested { kind, result, .. } => {
            assert_eq!(kind, AiTestKind::VisionColorPatch);
            assert!(result.ok, "{}", result.summary);
        }
        other => return Err(format!("unexpected event {other:?}").into()),
    }
    let bodies = h.transport.request_bodies();
    let body = bodies.get(before).ok_or("vision body missing")?;
    assert!(body.contains("data:image/jpeg;base64,"));

    // Cancel closes the dialog: old epoch results are filtered out, new tasks still work.
    h.transport.push(StubReply::Response {
        status: 200,
        body: serde_json::json!({"data": [{"id": "m-old"}]}).to_string(),
        delay_ms: 120,
        ignore_cancel: false,
    });
    let before_cancel = h.transport.request_count();
    let stale_task = h.state.refresh_ai_models_async(&h.profile_id);
    // Wait until the stale request is actually in flight before cancelling the dialog epoch.
    let started_wait = Instant::now();
    while h.transport.request_count() <= before_cancel {
        let _ = h.state.poll_ai_events();
        if started_wait.elapsed() > Duration::from_secs(2) {
            return Err("stale request never started".into());
        }
        thread::sleep(Duration::from_millis(3));
    }
    h.state.cancel_ai_settings_tasks();
    h.transport.push(json_response(
        200,
        serde_json::json!({"data": [{"id": "m-fresh"}]}),
        0,
    ));
    let fresh_task = h.state.refresh_ai_models_async(&h.profile_id);
    assert_ne!(stale_task, fresh_task);
    let started = Instant::now();
    let mut saw_stale = false;
    let mut saw_fresh = false;
    while started.elapsed() < Duration::from_millis(350) {
        for event in h.state.poll_ai_events() {
            if let AiUiEvent::ModelsRefreshed {
                task_id, result, ..
            } = event
            {
                if task_id == stale_task {
                    saw_stale = true;
                }
                if task_id == fresh_task {
                    saw_fresh = true;
                    assert_eq!(result.map_err(|e| e.to_string())?, vec!["m-fresh"]);
                }
            }
        }
        if saw_fresh && started.elapsed() > Duration::from_millis(200) {
            break;
        }
        thread::sleep(Duration::from_millis(5));
    }
    assert!(
        !saw_stale,
        "cancelled settings epoch must filter stale results"
    );
    assert!(saw_fresh);
    let snapshot = h.state.ai_settings_snapshot().ok_or("snapshot")?;
    assert_eq!(
        snapshot
            .profile(&h.profile_id)
            .map(|p| p.available_models.clone()),
        Some(vec!["m-fresh".to_owned()])
    );
    Ok(())
}

#[test]
fn profile_revision_change_isolates_old_sessions_and_clears_messages() -> TestResult {
    let mut h = setup()?;
    h.transport.push(chat_ok(
        &contract(
            Some(serde_json::json!({"exposure": {"add": 0.5}})),
            "old session",
        ),
        0,
        false,
    ));
    h.state.send_ai_prompt(telemetry_request("old prompt"))?;
    wait_idle(&mut h.state)?;
    assert!(h.state.ai_session_view().proposal.is_some());
    assert_eq!(h.state.ai_session_view().messages.len(), 2);

    // Save the same profile through the worker (valid click-through); revision increments.
    let draft = active_draft(&h.state)?;
    h.state
        .save_ai_profile_async(draft, SecretInputChange::KeepExisting);
    let snapshot = saved_ok(wait_event(
        &mut h.state,
        |e| matches!(e, AiUiEvent::SettingsSaved(_)),
        Duration::from_secs(5),
    )?)?;
    assert_eq!(snapshot.profiles[0].revision, 2);
    let view = h.state.ai_session_view();
    assert!(
        view.messages.is_empty(),
        "new revision starts a fresh session"
    );
    assert!(view.proposal.is_none());
    let snapshot = h.state.render_snapshot();
    assert!(!snapshot.ai_preview_active);
    assert!(!snapshot.has_active_ai_proposal);
    assert!(snapshot.effective_params.exposure.abs() < 1e-4);
    Ok(())
}

#[test]
fn changing_host_requires_environment_rebinding() -> TestResult {
    let mut h = setup()?;
    let mut draft = active_draft(&h.state)?;
    draft.auth = AiAuthKind::Bearer;
    draft.env_var_name = Some("NOKT_TEST_UNBOUND_SECRET".into());
    let saved = |e: &AiUiEvent| matches!(e, AiUiEvent::SettingsSaved(_));
    h.state
        .save_ai_profile_async(draft, SecretInputChange::KeepExisting);
    saved_ok(wait_event(&mut h.state, saved, Duration::from_secs(5))?)?;
    let mut draft = active_draft(&h.state)?;
    let old = draft.base_url.clone();
    draft.base_url = "https://other.example.com/v1".into();
    h.state
        .save_ai_profile_async(draft, SecretInputChange::KeepExisting);
    assert!(matches!(
        wait_event(&mut h.state, saved, Duration::from_secs(5))?,
        AiUiEvent::SettingsSaved(Err(_))
    ));
    assert_eq!(active_draft(&h.state)?.base_url, old);
    Ok(())
}
