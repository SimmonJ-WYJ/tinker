//! 自动归档使用当前会话边界、旧格式 journal 和合成项目。
use super::{
    import_tests::{call, profiles, source, Temp},
    *,
};
use std::{collections::BTreeSet, fs, net::TcpListener};
#[test]
fn auto_archive_preserves_history_cutoff_and_manual_restore_across_reopen() {
    let temp = Temp::new();
    let open = || DesktopRuntime::open(&temp.0, profiles("http://127.0.0.1:9/chat")).unwrap();
    let rt = open();
    let seed = |name: &str, workspace: &str, time: u64, pinned: bool, archived: bool| {
        let mut item = source();
        item.source_session_id = name.into();
        item.updated_at = time;
        item.pinned = pinned;
        item.archived = archived;
        rt.import_electron_session_in_workspace(&item, "synthetic-local", Some(workspace), |_| {
            Ok(vec![])
        })
        .unwrap()
        .session_id
    };
    let first = seed("older-a", "alpha", 199, false, false);
    let second = seed("older-b", "beta", 190, false, false);
    let boundary = seed("boundary", "alpha", 200, false, false);
    let pinned = seed("pinned", "alpha", 190, true, false);
    let archived = seed("archived", "beta", 190, false, true);
    let protected = seed("active-image", "beta", 190, false, false);
    let unavailable = seed("damaged", "alpha", 190, false, false);
    let history = |rt: &DesktopRuntime| {
        call(
            rt,
            "sessions.historyV2",
            json!({"sessionId":first,"after":0,"limit":10}),
        )
    };
    let original_history = history(&rt);
    drop(rt);
    fs::remove_file(
        temp.0
            .join("desktop-runtime-v1")
            .join(&unavailable)
            .join("imported-session-v1.json"),
    )
    .unwrap();
    let rt = open();
    let protected_ids = BTreeSet::from([protected.clone(), "already-removed".into()]);
    let sweep = |rt: &DesktopRuntime| rt.auto_archive(200, &protected_ids).unwrap();
    assert_eq!(sweep(&rt), 2);
    let journal = temp.0.join("desktop-runtime-v1/journal.jsonl");
    let after_first = fs::read(&journal).unwrap();
    assert_eq!(sweep(&rt), 0);
    assert_eq!(after_first, fs::read(&journal).unwrap());
    drop(rt);
    let rt = open();
    let rows = call(&rt, "sessions.list", json!({}));
    let row = |id: &str| {
        rows["sessions"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["sessionId"] == id)
            .unwrap()
    };
    for (id, expected) in [
        (&first, true),
        (&second, true),
        (&boundary, false),
        (&pinned, false),
        (&archived, true),
        (&protected, false),
        (&unavailable, false),
    ] {
        assert_eq!(row(id)["archived"], expected, "{id}");
    }
    assert_eq!(row(&first)["updatedAt"], 200);
    assert_eq!(row(&first)["workspaceId"], "alpha");
    assert_eq!(row(&second)["workspaceId"], "beta");
    assert_eq!(original_history, history(&rt));
    let restored = call(
        &rt,
        "sessions.update",
        json!({"sessionId":first,"archived":false}),
    );
    assert!(restored["updatedAt"].as_u64().unwrap() > 200);
    assert_eq!(sweep(&rt), 0);
    drop(rt);
    let rt = open();
    let rows = call(&rt, "sessions.list", json!({}));
    assert_eq!(
        rows["sessions"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["sessionId"] == first)
            .unwrap()["archived"],
        false
    );
}

#[test]
fn auto_archive_rejects_invalid_input_before_any_write() {
    let temp = Temp::new();
    let rt = DesktopRuntime::open_managed(&temp.0).unwrap();
    call(
        &rt,
        "sessions.create",
        json!({"title":"draft", "workspaceId":null, "profileId":"unconfigured", "reuseDraft":false}),
    );
    let journal = temp.0.join("desktop-runtime-v1/journal.jsonl");
    let before = fs::read(&journal).unwrap();
    let protected = BTreeSet::new();
    assert_eq!(
        rt.auto_archive(MAX_SAFE_INTEGER + 1, &protected),
        Err(DesktopError("invalidParams"))
    );
    assert_eq!(
        rt.auto_archive(MAX_SAFE_INTEGER, &BTreeSet::from(["../invalid".into()])),
        Err(DesktopError("invalidId"))
    );
    let too_many = (0..=MAX_SESSIONS)
        .map(|i| format!("abandoned-{i}"))
        .collect();
    assert_eq!(
        rt.auto_archive(MAX_SAFE_INTEGER, &too_many),
        Err(DesktopError("invalidParams"))
    );
    let reply = rt
        .dispatch(json!({"version":1,"id":"sweep","method":"sessions.autoArchive","params":{}}))
        .unwrap();
    assert_eq!(reply.error.unwrap().code, "unknownMethod");
    assert_eq!(fs::read(&journal).unwrap(), before);
    // 模拟持锁期间 journal 被外部改写；提交失败不得提前改变内存。
    let mut changed = before.clone();
    changed.push(b'\n');
    fs::write(&journal, &changed).unwrap();
    assert_eq!(
        rt.auto_archive(MAX_SAFE_INTEGER, &protected),
        Err(DesktopError("corruptJournal"))
    );
    assert_eq!(
        rt.auto_archive(MAX_SAFE_INTEGER, &protected),
        Err(DesktopError("recoveryRequired"))
    );
    assert_eq!(
        call(&rt, "sessions.list", json!({}))["sessions"][0]["archived"],
        false
    );
    assert_eq!(fs::read(&journal).unwrap(), changed);
    drop(rt);
    fs::write(journal, before).unwrap();
    let rt = DesktopRuntime::open_managed(&temp.0).unwrap();
    assert_eq!(rt.auto_archive(MAX_SAFE_INTEGER, &protected), Ok(1));
}

#[test]
fn auto_archive_excludes_active_run_and_open_queue() {
    let temp = Temp::new();
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let rt = DesktopRuntime::open_with_queueing(
        &temp.0,
        profiles(&format!("http://{}/chat", server.local_addr().unwrap())),
        vec![],
    )
    .unwrap();
    for (method, request) in [("chat.send", "text"), ("chat.beginChain", "chain")] {
        let session = call(
            &rt,
            "sessions.create",
            json!({"title":"fixture", "workspaceId":null, "profileId":"synthetic-local", "reuseDraft":false}),
        );
        call(
            &rt,
            method,
            json!({"sessionId":session["sessionId"],"requestId":request,"profileId":"synthetic-local","modelId":"synthetic-model","userMessage":"fixture","startedAt":400,"effort":null}),
        );
    }
    let sweep = || rt.auto_archive(MAX_SAFE_INTEGER, &BTreeSet::new()).unwrap();
    assert_eq!(sweep(), 0);
    call(
        &rt,
        "chat.queue",
        json!({"sessionId":"session-2","chainId":"chain","uuid":"queued","userMessage":"pending","interrupt":false}),
    );
    drop(server);
    let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
    for (sid, request) in [("session-1", "text"), ("session-2", "chain")] {
        loop {
            let page = call(
                &rt,
                "chat.events",
                json!({"sessionId":sid,"requestId":request,"afterSequence":0,"limit":64}),
            );
            if page["turn"]["status"] == "failed" {
                break;
            }
            assert!(std::time::Instant::now() < until, "{page}");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }
    assert_eq!(sweep(), 1);
    let sessions = call(&rt, "sessions.list", json!({}));
    assert_eq!(sessions["sessions"][0]["archived"], true);
    assert_eq!(sessions["sessions"][1]["archived"], false);
}
