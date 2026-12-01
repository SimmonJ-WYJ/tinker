//! 门面故障注入仅在 cfg(test) 中可达，产品 IPC 无故障注入入口。
use super::*;
pub(crate) fn fail_after_rename(platform: &FormalPlatform) {
    platform.inner.lock().unwrap().store.fail_after_rename = true;
}
pub(crate) fn fill_snapshot_budget(platform: &FormalPlatform) {
    let mut inner = platform.inner.lock().unwrap();
    let id = "qa-draft".to_owned();
    inner
        .state
        .settings
        .session_drafts
        .insert(id.clone(), String::new());
    let used = serde_json::to_vec(&inner.state).unwrap().len();
    inner
        .state
        .settings
        .session_drafts
        .insert(id, "x".repeat(MAX_SNAPSHOT_BYTES - used));
    assert_eq!(
        serde_json::to_vec(&inner.state).unwrap().len(),
        MAX_SNAPSHOT_BYTES
    );
}
#[test]
fn directory_sync_failure_never_acknowledges_and_requires_restart() {
    let path = std::fs::canonicalize(std::env::temp_dir())
        .unwrap()
        .join(format!(
            "tinker-tauri-formal-preview-sync-{}",
            std::process::id()
        ));
    let root = TrustedRoot::create_temporary(path).unwrap();
    let profiles = local_mock_profiles("http://127.0.0.1:23456/v1/chat/completions").unwrap();
    let environment = HostEnvironment::new("darwin", false, false).unwrap();
    let p = FormalPlatform::open(&root, &profiles, environment.clone()).unwrap();
    fail_after_rename(&p);
    let req:PlatformRequest=serde_json::from_value(json!({"version":1,"channel":"settings:update","args":[{"language":"zh"}],"mutation":{"mutationId":"sync-fault","expectedRevision":0}})).unwrap();
    assert_eq!(p.invoke(req.clone()).unwrap_err().0, "storeIo");
    assert_eq!(p.bootstrap().unwrap().revision, 0);
    assert_eq!(p.bootstrap().unwrap().settings.language, "en");
    assert_eq!(p.invoke(req.clone()).unwrap_err().0, "recoveryRequired");
    drop(p);
    let p = FormalPlatform::open(&root, &profiles, environment).unwrap();
    assert_eq!(p.bootstrap().unwrap().revision, 1);
    assert_eq!(p.invoke(req).unwrap().revision, 1);
}

#[test]
fn channel_uncertain_write_keeps_cache_and_recovers_once() {
    let path = std::env::temp_dir().canonicalize().unwrap().join(format!(
        "tinker-tauri-formal-preview-channel-sync-{}",
        std::process::id()
    ));
    let root = TrustedRoot::create_temporary(path).unwrap();
    let profiles = local_mock_profiles("http://127.0.0.1:23456/v1/chat/completions").unwrap();
    let env = HostEnvironment::new("darwin", false, false).unwrap();
    let p = FormalPlatform::open(&root, &profiles, env.clone()).unwrap();
    fail_after_rename(&p);
    let r:PlatformRequest=serde_json::from_value(json!({"version":1,"channel":"channel:update","args":["local-mock",{"enabled":false}],"mutation":{"mutationId":"channel-sync","expectedRevision":0}})).unwrap();
    assert_eq!(p.invoke(r.clone()).unwrap_err().0, "storeIo");
    assert_eq!(p.bootstrap().unwrap().revision, 0);
    assert_eq!(p.channels().unwrap()[0]["enabled"], true);
    assert_eq!(p.invoke(r.clone()).unwrap_err().0, "recoveryRequired");
    drop(p);
    let p = FormalPlatform::open(&root, &profiles, env).unwrap();
    assert_eq!(p.invoke(r).unwrap().revision, 1);
    assert_eq!(p.channels().unwrap()[0]["enabled"], false);
}
#[test]
fn channel_replay_detects_tampering_without_invalidating_compacted_drafts() {
    let path = std::env::temp_dir().canonicalize().unwrap().join(format!(
        "tinker-tauri-formal-preview-channel-replay-{}",
        std::process::id()
    ));
    let root = TrustedRoot::create_temporary(path).unwrap();
    let profiles = local_mock_profiles("http://127.0.0.1:23456/v1/chat/completions").unwrap();
    let env = HostEnvironment::new("darwin", false, false).unwrap();
    let p = FormalPlatform::open(&root, &profiles, env.clone()).unwrap();
    for (i, channel, args) in [
        (
            0,
            "settings:update",
            json!([{"sessionDrafts":{"session":"durable draft"}}]),
        ),
        (1, "channel:update", json!(["local-mock",{"name":"Alias"}])),
    ] {
        p.invoke(PlatformRequest {
            version: 1,
            channel: channel.into(),
            args: args.as_array().unwrap().clone(),
            mutation: Some(Mutation {
                mutation_id: format!("m-{i}"),
                expected_revision: i,
            }),
        })
        .unwrap();
    }
    drop(p);
    let p = FormalPlatform::open(&root, &profiles, env.clone()).unwrap();
    assert_eq!(
        p.bootstrap().unwrap().settings.session_drafts["session"],
        "durable draft"
    );
    drop(p);
    let file = root.path().join("formal-platform-v1/snapshot.json");
    let mut value: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    value["channelOverlay"]["channels"][0]["name"] = json!("Tampered");
    let bytes = serde_json::to_vec(&value).unwrap();
    std::fs::write(&file, &bytes).unwrap();
    assert!(FormalPlatform::open(&root, &profiles, env).is_err());
    assert_eq!(std::fs::read(file).unwrap(), bytes);
}

#[test]
fn archive_policy_requires_a_durable_explicit_choice() {
    let root =
        TrustedRoot::create_temporary(std::env::temp_dir().canonicalize().unwrap().join(format!(
            "tinker-tauri-formal-preview-archive-{}",
            crate::credentialed_channels::catalog::random_reference().unwrap()
        )))
        .unwrap();
    let profiles = local_mock_profiles("http://127.0.0.1:23456/v1/chat/completions").unwrap();
    let open = || {
        FormalPlatform::open(
            &root,
            &profiles,
            HostEnvironment::new("darwin", false, false).unwrap(),
        )
    };
    let platform = open().unwrap();
    assert_eq!(platform.bootstrap().unwrap().settings.archive_after_days, 0);
    let save = |patch: Value, revision: u64| PlatformRequest {
        version: 1,
        channel: "settings:update".into(),
        args: vec![patch],
        mutation: Some(Mutation {
            mutation_id: format!("prefs-{revision}"),
            expected_revision: revision,
        }),
    };
    let get = PlatformRequest {
        version: 1,
        channel: "settings:get".into(),
        args: vec![],
        mutation: None,
    };
    let unrelated = save(json!({"sessionDrafts":{"s":"keep"}}), 0);
    platform.invoke(unrelated.clone()).unwrap();
    drop(platform);
    // 旧快照含七天缺省值和真实已压缩的回执。
    let file = root.path().join("formal-platform-v1/snapshot.json");
    let mut state: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    state["settings"]
        .as_object_mut()
        .unwrap()
        .remove("archiveAfterDays");
    std::fs::write(&file, serde_json::to_vec(&state).unwrap()).unwrap();
    assert_eq!(open().unwrap().archive_after_days().unwrap(), 0);
    state["settings"]["archiveAfterDays"] = json!(7);
    let legacy = serde_json::to_vec(&state).unwrap();
    std::fs::write(&file, &legacy).unwrap();
    let platform = open().unwrap();
    assert_eq!(platform.archive_after_days().unwrap(), 0);
    assert_eq!(platform.invoke(get).unwrap().value["archiveAfterDays"], 0);
    assert_eq!(
        platform.invoke(unrelated).unwrap().value["archiveAfterDays"],
        0
    );
    assert_eq!(std::fs::read(&file).unwrap(), legacy);
    let opt_in = save(json!({"archiveAfterDays":7}), 1);
    assert_eq!(
        platform.invoke(opt_in.clone()).unwrap().value["archiveAfterDays"],
        7
    );
    assert!(platform
        .invoke(save(json!({"archiveAfterDays":366}), 2))
        .is_err());
    drop(platform);
    let platform = open().unwrap();
    assert_eq!(platform.archive_after_days().unwrap(), 7);
    assert_eq!(
        platform
            .invoke(opt_in.clone())
            .unwrap()
            .snapshot
            .unwrap()
            .settings
            .archive_after_days,
        7
    );
    platform
        .invoke(save(json!({"archiveAfterDays":0}), 2))
        .unwrap();
    assert_eq!(
        platform.invoke(opt_in).unwrap().value["archiveAfterDays"],
        0
    );
    drop(platform);
    assert_eq!(
        open()
            .unwrap()
            .bootstrap()
            .unwrap()
            .settings
            .archive_after_days,
        0
    );
    // 保留明确禁用的回执时，不能把被改写的值当成旧默认值默默接受。
    let mut state: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    state["settings"]["archiveAfterDays"] = json!(7);
    std::fs::write(&file, serde_json::to_vec(&state).unwrap()).unwrap();
    assert!(matches!(open(), Err(DesktopError("corruptSnapshot"))));
    std::fs::remove_dir_all(root.path()).unwrap();
}
