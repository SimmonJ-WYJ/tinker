use super::*;
use serde_json::json;

#[test]
fn renderer_can_request_only_a_named_session_in_its_generation() {
    let valid =
        json!({"command":"exportSessionTranscript","generation":"g","sessionId":"session-a"});
    assert_eq!(
        parse(valid.clone()).unwrap(),
        ("g".into(), "session-a".into())
    );
    for (field, value) in [
        ("generation", ""),
        ("sessionId", "../other"),
        ("command", "unknown"),
        ("content", "injected"),
        ("path", "/any"),
        ("workspaceId", "other"),
        ("epoch", "1"),
    ] {
        let mut invalid = valid.clone();
        invalid[field] = json!(value);
        assert!(parse(invalid).is_err(), "{field}");
    }
}

#[test]
fn staged_transcript_respects_scope_exclusive_creation_and_session_lifetime() {
    use crate::{
        formal_host::FormalHost,
        formal_platform::{HostEnvironment, TrustedRoot},
    };
    use std::{fs, time::Duration};

    let temp = std::env::temp_dir().canonicalize().unwrap();
    let suffix = crate::credentialed_channels::catalog::random_reference().unwrap();
    let root = TrustedRoot::create_temporary(temp.join(format!(
        "tinker-tauri-formal-preview-test-transcript-{suffix}"
    )))
    .unwrap();
    let dir = temp.join(format!("tinker-transcript-output-{suffix}"));
    fs::create_dir(&dir).unwrap();
    let target = dir.join("会话 copy.md");
    let excluded = file_sheet::directory_identity(root.path()).unwrap();
    assert!(destination(&dir.join("not-markdown.txt"), excluded).is_err());
    assert!(destination(&root.path().join("managed.md"), excluded).is_err());
    let stage = || {
        destination(&target, excluded)
            .unwrap()
            .stage(b"synthetic text")
            .unwrap()
    };

    let mut host =
        FormalHost::open(&root, HostEnvironment::new("darwin", false, false).unwrap()).unwrap();
    let call = |request| {
        host.command("main", request)
            .unwrap()
            .wait(Duration::from_secs(10))
            .unwrap()
    };
    let generation = call(json!({"command":"bootstrap"}))["generation"]
        .as_str()
        .unwrap()
        .to_owned();
    let invoke = |channel: &str, args: Value| {
        call(json!({"command":"invoke","generation":generation,"channel":channel,"args":args}))
            ["value"]
            .clone()
    };
    let sid = invoke(
        "agent:create-session",
        json!(["Export fixture", "local-mock", "local-mock-workspace-id"]),
    )["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let step = |op| {
        host.import_step(generation.clone(), op)
            .unwrap()
            .recv_timeout(Duration::from_secs(10))
            .unwrap()
    };
    let epoch = || match step(ImportStep::Begin).unwrap() {
        ImportReply::Permit { epoch, .. } => epoch,
        _ => panic!(),
    };
    let save = |epoch, staged| {
        step(ImportStep::SaveTranscript {
            session_id: sid.clone(),
            epoch,
            staged,
        })
    };
    let initial_epoch = epoch();
    let staged = stage();
    let close = call(json!({"command":"beginClose","generation":generation}));
    call(json!({"command":"abortClose","generation":generation,"closeToken":close["closeToken"]}));
    assert_eq!(save(initial_epoch, staged).err().unwrap().0, "closing");
    assert!(!target.exists());
    // 已存在的用户文件即使在面板关闭后才出现也不能被替换。
    let staged = stage();
    fs::write(&target, b"keep").unwrap();
    assert_eq!(
        save(epoch(), staged).err().unwrap().0,
        "transcriptFileExists"
    );
    assert_eq!(fs::read(&target).unwrap(), b"keep");
    fs::remove_file(&target).unwrap();
    let staged = stage();
    invoke("agent:delete-session", json!([sid]));
    assert!(save(epoch(), staged).is_err());
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);
    assert!(host.mock_records().is_empty());
    host.shutdown().unwrap();
    fs::remove_dir(&dir).unwrap();
    fs::remove_dir_all(root.path()).unwrap();
}
