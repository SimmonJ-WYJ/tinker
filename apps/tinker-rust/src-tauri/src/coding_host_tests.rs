//! 受管宿主 Coding 模式 `workspace_edit` 端到端测试：项目隔离、diff 哈希确认、外部修改重确认与重启无重放。
use super::*;
use crate::{
    credentialed_channels::{
        catalog::EndpointPolicy,
        vault_fake::{FakeVault, QA_SECRET_ONE},
    },
    formal_agent::session_import::{ImportReply, ImportStep},
    project_workspace::directory_dev_ino,
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    io::{Read, Write},
    net::TcpListener,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};

fn call(host: &FormalHost, value: Value) -> Value {
    host.command("main", value)
        .unwrap()
        .wait(Duration::from_secs(5))
        .unwrap()
}

fn try_call(
    host: &FormalHost,
    value: Value,
) -> std::result::Result<Value, crate::desktop_runtime::protocol::DesktopError> {
    host.command("main", value)
        .unwrap()
        .wait(Duration::from_secs(5))
}

fn sha256_file(path: &Path) -> String {
    let bytes = std::fs::read(path).unwrap();
    format!("{:x}", Sha256::digest(&bytes))
}

fn create_bound_project(host: &FormalHost, generation: &str, name: &str, dir: &Path) -> String {
    let ws = call(
        host,
        json!({
            "command": "invoke",
            "generation": generation,
            "channel": "agent:create-workspace",
            "args": [name]
        }),
    )["value"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let reply = host
        .import_step(generation.into(), ImportStep::BeginBinding(ws.clone()))
        .unwrap()
        .recv_timeout(Duration::from_secs(2))
        .unwrap()
        .unwrap();
    let ImportReply::Permit { epoch, .. } = reply else {
        panic!("预期 BeginBinding 返回 Permit");
    };
    let identity = directory_dev_ino(dir).unwrap();
    let bound = host
        .import_step(
            generation.into(),
            ImportStep::BindDirectory {
                epoch,
                workspace_id: ws.clone(),
                path: dir.to_path_buf(),
                identity,
            },
        )
        .unwrap()
        .recv_timeout(Duration::from_secs(2))
        .unwrap()
        .unwrap();
    assert!(matches!(bound, ImportReply::Valid));
    ws
}

fn stage_and_create_channels(host: &FormalHost, generation: &str, base_url: &str) {
    let req_openai = json!({
        "version": 1,
        "channel": "channel:create",
        "args": [{
            "channel": {
                "id": "ch-openai",
                "name": "Owned OpenAI",
                "protocol": "openai-chat",
                "baseUrl": base_url,
                "enabled": true,
                "models": [{"modelId": "owned-text", "label": "Owned Text"}]
            },
            "credential": "keep"
        }],
        "mutation": {"mutationId": "stage-openai", "expectedRevision": 0}
    });
    let staged = call(
        host,
        json!({
            "command": "invoke",
            "generation": generation,
            "channel": "channel:stage",
            "args": [{"request": req_openai, "secret": QA_SECRET_ONE}]
        }),
    )["value"]
        .clone();
    call(
        host,
        json!({
            "command": "invoke",
            "generation": generation,
            "channel": staged["channel"],
            "args": staged["args"],
            "mutation": staged["mutation"]
        }),
    );

    let req_anth = json!({
        "version": 1,
        "channel": "channel:create",
        "args": [{
            "channel": {
                "id": "ch-anth",
                "name": "Owned Anthropic",
                "protocol": "anthropic-messages",
                "baseUrl": base_url,
                "enabled": true,
                "models": [{"modelId": "owned-anth", "label": "Owned Anth"}]
            },
            "credential": "keep"
        }],
        "mutation": {"mutationId": "stage-anth", "expectedRevision": 1}
    });
    let staged_a = call(
        host,
        json!({
            "command": "invoke",
            "generation": generation,
            "channel": "channel:stage",
            "args": [{"request": req_anth, "secret": QA_SECRET_ONE}]
        }),
    )["value"]
        .clone();
    call(
        host,
        json!({
            "command": "invoke",
            "generation": generation,
            "channel": staged_a["channel"],
            "args": staged_a["args"],
            "mutation": staged_a["mutation"]
        }),
    );
}

#[derive(Clone)]
struct ScriptedCall {
    tool_name: &'static str,
    arguments_json: String,
    final_summary: &'static str,
}

struct MockOpenAiServer {
    hits: Arc<AtomicUsize>,
    stop: Arc<AtomicBool>,
    handle: Option<std::thread::JoinHandle<()>>,
}

impl Drop for MockOpenAiServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

fn read_http_body(socket: &mut std::net::TcpStream) -> Vec<u8> {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    let header_end = loop {
        let n = socket.read(&mut chunk).unwrap();
        assert!(n > 0);
        buf.extend_from_slice(&chunk[..n]);
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos + 4;
        }
    };
    let headers = std::str::from_utf8(&buf[..header_end]).unwrap();
    let content_len = headers
        .lines()
        .find_map(|l| {
            let (k, v) = l.split_once(':')?;
            if k.eq_ignore_ascii_case("content-length") {
                v.trim().parse::<usize>().ok()
            } else {
                None
            }
        })
        .unwrap_or(0);
    while buf.len() < header_end + content_len {
        let n = socket.read(&mut chunk).unwrap();
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&chunk[..n]);
    }
    buf[header_end..header_end + content_len].to_vec()
}

fn spawn_scripted_openai<F>(listener: TcpListener, responder: F) -> MockOpenAiServer
where
    F: Fn(&Value) -> ScriptedCall + Send + Sync + 'static,
{
    listener.set_nonblocking(true).unwrap();
    let hits = Arc::new(AtomicUsize::new(0));
    let hits_clone = hits.clone();
    let stop = Arc::new(AtomicBool::new(false));
    let stop_clone = stop.clone();
    let responder = Arc::new(responder);
    let handle = std::thread::spawn(move || {
        let mut seq = 0usize;
        while !stop_clone.load(Ordering::Acquire) {
            match listener.accept() {
                Ok((mut socket, _)) => {
                    socket.set_nonblocking(false).unwrap();
                    socket
                        .set_read_timeout(Some(Duration::from_secs(3)))
                        .unwrap();
                    let body_bytes = read_http_body(&mut socket);
                    let req: Value = serde_json::from_slice(&body_bytes).unwrap();
                    let n = hits_clone.fetch_add(1, Ordering::AcqRel);
                    assert_eq!(req["parallel_tool_calls"], false);
                    let tool_names: Vec<&str> = req["tools"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .filter_map(|t| t["function"]["name"].as_str())
                        .collect();
                    assert_eq!(
                        tool_names,
                        vec!["workspace_list", "workspace_read", "workspace_edit"]
                    );
                    let plan = responder(&req);
                    let messages = req["messages"].as_array().unwrap();
                    let last_user_idx = messages
                        .iter()
                        .rposition(|m| m["role"] == "user")
                        .unwrap_or(0);
                    let has_tool_result = messages[last_user_idx..]
                        .iter()
                        .any(|m| m["role"] == "tool");
                    let sse = if !has_tool_result {
                        seq += 1;
                        let call_id = format!("mock-call-{seq}-{n}");
                        let chunk = json!({
                            "choices": [{
                                "index": 0,
                                "delta": {
                                    "tool_calls": [{
                                        "index": 0,
                                        "id": call_id,
                                        "type": "function",
                                        "function": {
                                            "name": plan.tool_name,
                                            "arguments": plan.arguments_json
                                        }
                                    }]
                                },
                                "finish_reason": "tool_calls"
                            }]
                        });
                        format!("data: {chunk}\n\ndata: [DONE]\n\n")
                    } else {
                        let chunk = json!({
                            "choices": [{
                                "index": 0,
                                "delta": { "content": plan.final_summary },
                                "finish_reason": "stop"
                            }]
                        });
                        format!("data: {chunk}\n\ndata: [DONE]\n\n")
                    };
                    let header = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        sse.len()
                    );
                    let _ = socket.write_all(header.as_bytes());
                    let _ = socket.write_all(sse.as_bytes());
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(5));
                }
                Err(_) => break,
            }
        }
    });
    MockOpenAiServer {
        hits,
        stop,
        handle: Some(handle),
    }
}

fn wait_for_pending_permission(host: &FormalHost, generation: &str, session_id: &str) -> Value {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let pending = call(
            host,
            json!({
                "command": "invoke",
                "generation": generation,
                "channel": "agent:get-pending-requests",
                "args": [session_id]
            }),
        )["value"]["permissions"]
            .as_array()
            .unwrap()
            .clone();
        if let Some(first) = pending.into_iter().next() {
            return first;
        }
        if Instant::now() >= deadline {
            let sdk = call(
                host,
                json!({
                    "command": "restore",
                    "generation": generation,
                    "sessionId": session_id,
                    "observedDeliverySequence": 0
                }),
            );
            panic!("等待权限请求超时; restore={sdk}");
        }
        std::thread::sleep(Duration::from_millis(15));
    }
}

fn setup_temp_env(
    tag: &str,
) -> (
    TrustedRoot,
    PathBuf,
    PathBuf,
    TcpListener,
    EndpointPolicy,
    FakeVault,
) {
    let tmp = std::env::temp_dir().canonicalize().unwrap();
    let pid = std::process::id();
    let root_dir = tmp.join(format!("tinker-tauri-channels-preview-coding-{tag}-{pid}"));
    let _ = std::fs::remove_dir_all(&root_dir);
    let root = TrustedRoot::create_channels_temporary(root_dir).unwrap();
    let vault_dir = root.path().join("qa-vault");
    std::fs::create_dir_all(&vault_dir).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&vault_dir, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    let vault = FakeVault::open(vault_dir).unwrap();
    let alpha = tmp.join(format!("tinker-coding-alpha-{tag}-{pid}"));
    let beta = tmp.join(format!("tinker-coding-beta-{tag}-{pid}"));
    let _ = std::fs::remove_dir_all(&alpha);
    let _ = std::fs::remove_dir_all(&beta);
    std::fs::create_dir_all(&alpha).unwrap();
    std::fs::create_dir_all(&beta).unwrap();
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let policy = EndpointPolicy::owned_qa(&listener, "/v1").unwrap();
    (root, alpha, beta, listener, policy, vault)
}

#[test]
fn coding_edit_confirms_with_diff_and_approval_hash_writes_only_selected_project_once() {
    let (root, alpha, beta, listener, policy, vault) = setup_temp_env("happy");
    let alpha_note = alpha.join("notes.txt");
    let beta_note = beta.join("notes.txt");
    std::fs::write(&alpha_note, "line 1\nalpha draft\nline 3\n").unwrap();
    std::fs::write(&beta_note, "line 1\nbeta original\nline 3\n").unwrap();
    let beta_sha_before = sha256_file(&beta_note);

    let base_url = format!("http://{}/v1", listener.local_addr().unwrap());
    let server = spawn_scripted_openai(listener, |_| ScriptedCall {
        tool_name: "workspace_edit",
        arguments_json: serde_json::to_string(&json!({
            "path": "notes.txt",
            "old_string": "alpha draft",
            "new_string": "alpha confirmed"
        }))
        .unwrap(),
        final_summary: "Updated alpha notes.",
    });

    {
        let host = FormalHost::open_channels_qa(
            &root,
            HostEnvironment::new("darwin", false, false).unwrap(),
            policy.clone(),
            vault,
        )
        .unwrap();
        let g = call(&host, json!({"command":"bootstrap"}))["generation"]
            .as_str()
            .unwrap()
            .to_owned();
        call(
            &host,
            json!({"command":"attach","generation":g,"observed":{}}),
        );
        stage_and_create_channels(&host, &g, &base_url);

        let alpha_ws = create_bound_project(&host, &g, "Project Alpha", &alpha);
        let _beta_ws = create_bound_project(&host, &g, "Project Beta", &beta);

        let sid = call(
            &host,
            json!({
                "command": "invoke",
                "generation": g,
                "channel": "agent:create-session",
                "args": ["Alpha Edit", "ch-openai", alpha_ws]
            }),
        )["value"]["id"]
            .as_str()
            .unwrap()
            .to_owned();

        let pending_send = host
            .command(
                "main",
                json!({
                    "command": "invoke",
                    "generation": g,
                    "channel": "agent:send-message",
                    "args": [{
                        "sessionId": sid,
                        "userMessage": "Edit notes.txt",
                        "channelId": "ch-openai",
                        "modelId": "owned-text",
                        "workspaceId": alpha_ws,
                        "taskMode": "coding",
                        "requestId": "req-alpha-1",
                        "startedAt": 1001
                    }]
                }),
            )
            .unwrap();

        let perm = wait_for_pending_permission(&host, &g, &sid);
        assert_eq!(perm["toolName"], "workspace_edit");
        assert_eq!(perm["toolPreview"]["kind"], "fileDiff");
        assert_eq!(perm["toolPreview"]["projectName"], "Project Alpha");
        assert_eq!(perm["toolPreview"]["path"], "notes.txt");
        assert_eq!(perm["toolPreview"]["staleNotice"], false);
        assert!(perm["toolPreview"]["diff"]
            .as_str()
            .unwrap()
            .contains("-alpha draft\n+alpha confirmed"));
        let approval_hash = perm["toolPreview"]["approvalHash"]
            .as_str()
            .unwrap()
            .to_owned();

        // 错误的 approvalHash 必须被拒绝且不能写入。
        let bad = try_call(
            &host,
            json!({
                "command": "invoke",
                "generation": g,
                "channel": "agent:permission:respond",
                "args": [{
                    "requestId": perm["requestId"],
                    "behavior": "allow",
                    "alwaysAllow": false,
                    "approvalHash": "0000000000000000"
                }]
            }),
        );
        assert_eq!(bad.unwrap_err().0, "permissionConflict");
        assert_eq!(
            std::fs::read_to_string(&alpha_note).unwrap(),
            "line 1\nalpha draft\nline 3\n"
        );

        call(
            &host,
            json!({
                "command": "invoke",
                "generation": g,
                "channel": "agent:permission:respond",
                "args": [{
                    "requestId": perm["requestId"],
                    "behavior": "allow",
                    "alwaysAllow": false,
                    "approvalHash": approval_hash
                }]
            }),
        );

        pending_send.wait(Duration::from_secs(5)).unwrap();
        assert_eq!(
            std::fs::read_to_string(&alpha_note).unwrap(),
            "line 1\nalpha confirmed\nline 3\n"
        );
        assert_eq!(sha256_file(&beta_note), beta_sha_before);
        assert_eq!(server.hits.load(Ordering::Acquire), 2);
    }

    // 重启后只读恢复历史，不重放 HTTP 也不二次修改文件。
    let vault2 = FakeVault::open(root.path().join("qa-vault")).unwrap();
    let host2 = FormalHost::open_channels_qa(
        &root,
        HostEnvironment::new("darwin", false, false).unwrap(),
        policy,
        vault2,
    )
    .unwrap();
    let g2 = call(&host2, json!({"command":"bootstrap"}))["generation"]
        .as_str()
        .unwrap()
        .to_owned();
    let sessions = call(
        &host2,
        json!({
            "command": "invoke",
            "generation": g2,
            "channel": "agent:list-sessions",
            "args": []
        }),
    )["value"]
        .as_array()
        .unwrap()
        .clone();
    let sid = sessions
        .iter()
        .find(|s| s["title"] == "Alpha Edit")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    call(
        &host2,
        json!({"command":"attach","generation":g2,"observed":{}}),
    );
    let restored = call(
        &host2,
        json!({
            "command": "restore",
            "generation": g2,
            "sessionId": sid,
            "observedDeliverySequence": 0
        }),
    );
    let sdk = restored["sdkMessages"].as_array().unwrap();
    assert!(sdk.iter().any(|m| {
        m["message"]["content"].as_array().is_some_and(|blocks| {
            blocks
                .iter()
                .any(|b| b["type"] == "tool_use" && b["name"] == "workspace_edit")
        })
    }));
    assert!(sdk.iter().any(|m| {
        m["message"]["content"].as_array().is_some_and(|blocks| {
            blocks
                .iter()
                .any(|b| b["type"] == "tool_result" && b["is_error"] == false)
        })
    }));
    assert_eq!(server.hits.load(Ordering::Acquire), 2);
}

#[test]
fn external_file_modification_triggers_stale_rediff_and_broken_match_fails_without_write() {
    let (root, alpha, beta, listener, policy, vault) = setup_temp_env("stale");
    let alpha_note = alpha.join("notes.txt");
    let beta_note = beta.join("notes.txt");
    std::fs::write(&alpha_note, "alpha stays untouched\n").unwrap();
    std::fs::write(&beta_note, "beta item\ntail line\n").unwrap();
    let alpha_sha = sha256_file(&alpha_note);

    let base_url = format!("http://{}/v1", listener.local_addr().unwrap());
    let _server = spawn_scripted_openai(listener, |req| {
        let user_msg = req["messages"]
            .as_array()
            .unwrap()
            .iter()
            .rfind(|m| m["role"] == "user")
            .and_then(|m| m["content"].as_str())
            .unwrap_or("");
        if user_msg.contains("conflict") {
            ScriptedCall {
                tool_name: "workspace_edit",
                arguments_json: serde_json::to_string(&json!({
                    "path": "notes.txt",
                    "old_string": "beta updated",
                    "new_string": "beta third"
                }))
                .unwrap(),
                final_summary: "Edit skipped.",
            }
        } else {
            ScriptedCall {
                tool_name: "workspace_edit",
                arguments_json: serde_json::to_string(&json!({
                    "path": "notes.txt",
                    "old_string": "beta item",
                    "new_string": "beta updated"
                }))
                .unwrap(),
                final_summary: "Updated beta notes.",
            }
        }
    });

    let host = FormalHost::open_channels_qa(
        &root,
        HostEnvironment::new("darwin", false, false).unwrap(),
        policy,
        vault,
    )
    .unwrap();
    let g = call(&host, json!({"command":"bootstrap"}))["generation"]
        .as_str()
        .unwrap()
        .to_owned();
    call(
        &host,
        json!({"command":"attach","generation":g,"observed":{}}),
    );
    stage_and_create_channels(&host, &g, &base_url);
    let _alpha_ws = create_bound_project(&host, &g, "Project Alpha", &alpha);
    let beta_ws = create_bound_project(&host, &g, "Project Beta", &beta);

    let sid = call(
        &host,
        json!({
            "command": "invoke",
            "generation": g,
            "channel": "agent:create-session",
            "args": ["Beta Stale", "ch-openai", beta_ws]
        }),
    )["value"]["id"]
        .as_str()
        .unwrap()
        .to_owned();

    // 场景 A：确认前被外部在头部插入一行，仍可匹配但须重新计算差异和 approvalHash 并再确认。
    let send1 = host
        .command(
            "main",
            json!({
                "command": "invoke",
                "generation": g,
                "channel": "agent:send-message",
                "args": [{
                    "sessionId": sid,
                    "userMessage": "Update beta item",
                    "channelId": "ch-openai",
                    "modelId": "owned-text",
                    "workspaceId": beta_ws,
                    "taskMode": "coding",
                    "requestId": "req-beta-1",
                    "startedAt": 2001
                }]
            }),
        )
        .unwrap();

    let perm1 = wait_for_pending_permission(&host, &g, &sid);
    let hash1 = perm1["toolPreview"]["approvalHash"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(perm1["toolPreview"]["revision"], 1);
    assert_eq!(perm1["toolPreview"]["staleNotice"], false);

    // 外部修改文件
    std::fs::write(&beta_note, "external header\nbeta item\ntail line\n").unwrap();

    // 确认 r1：不得覆写 external header，而应重出 r2。
    call(
        &host,
        json!({
            "command": "invoke",
            "generation": g,
            "channel": "agent:permission:respond",
            "args": [{
                "requestId": perm1["requestId"],
                "behavior": "allow",
                "alwaysAllow": false,
                "approvalHash": hash1
            }]
        }),
    );

    let deadline = Instant::now() + Duration::from_secs(5);
    let perm2 = loop {
        let p = wait_for_pending_permission(&host, &g, &sid);
        if p["requestId"] != perm1["requestId"] {
            break p;
        }
        assert!(Instant::now() < deadline, "等待 r2 重新确认超时");
        std::thread::sleep(Duration::from_millis(15));
    };
    assert_eq!(perm2["requestId"], "p-req-beta-1-0-r2");
    assert_eq!(perm2["toolPreview"]["revision"], 2);
    assert_eq!(perm2["toolPreview"]["staleNotice"], true);
    let hash2 = perm2["toolPreview"]["approvalHash"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_ne!(hash2, hash1);
    assert!(perm2["toolPreview"]["diff"]
        .as_str()
        .unwrap()
        .contains("external header"));
    assert_eq!(
        std::fs::read_to_string(&beta_note).unwrap(),
        "external header\nbeta item\ntail line\n"
    );

    call(
        &host,
        json!({
            "command": "invoke",
            "generation": g,
            "channel": "agent:permission:respond",
            "args": [{
                "requestId": perm2["requestId"],
                "behavior": "allow",
                "alwaysAllow": false,
                "approvalHash": hash2
            }]
        }),
    );
    send1.wait(Duration::from_secs(5)).unwrap();
    assert_eq!(
        std::fs::read_to_string(&beta_note).unwrap(),
        "external header\nbeta updated\ntail line\n"
    );

    // 场景 B：外部修改破坏了 old_string 匹配，批准 r1 时必须干净失败且不覆写外部内容。
    let send2 = host
        .command(
            "main",
            json!({
                "command": "invoke",
                "generation": g,
                "channel": "agent:send-message",
                "args": [{
                    "sessionId": sid,
                    "userMessage": "conflict edit",
                    "channelId": "ch-openai",
                    "modelId": "owned-text",
                    "workspaceId": beta_ws,
                    "taskMode": "coding",
                    "requestId": "req-beta-2",
                    "startedAt": 2002
                }]
            }),
        )
        .unwrap();
    let perm_conflict = wait_for_pending_permission(&host, &g, &sid);
    let external_override = "external header\ncompletely replaced line\ntail line\n";
    std::fs::write(&beta_note, external_override).unwrap();
    call(
        &host,
        json!({
            "command": "invoke",
            "generation": g,
            "channel": "agent:permission:respond",
            "args": [{
                "requestId": perm_conflict["requestId"],
                "behavior": "allow",
                "alwaysAllow": false,
                "approvalHash": perm_conflict["toolPreview"]["approvalHash"]
            }]
        }),
    );
    send2.wait(Duration::from_secs(5)).unwrap();
    assert_eq!(
        std::fs::read_to_string(&beta_note).unwrap(),
        external_override
    );
    assert_eq!(sha256_file(&alpha_note), alpha_sha);

    let history = call(
        &host,
        json!({
            "command": "restore",
            "generation": g,
            "sessionId": sid,
            "observedDeliverySequence": 0
        }),
    );
    assert!(history["sdkMessages"].as_array().unwrap().iter().any(|m| {
        m["message"]["content"].as_array().is_some_and(|blocks| {
            blocks
                .iter()
                .any(|b| b["type"] == "tool_result" && b["is_error"] == true)
        })
    }));
}

#[test]
fn deny_cancel_and_restart_while_pending_never_write_or_replay() {
    let (root, alpha, _beta, listener, policy, vault) = setup_temp_env("abort");
    let alpha_note = alpha.join("notes.txt");
    let initial = "alpha stays intact\n";
    std::fs::write(&alpha_note, initial).unwrap();
    let initial_sha = sha256_file(&alpha_note);

    let base_url = format!("http://{}/v1", listener.local_addr().unwrap());
    let server = spawn_scripted_openai(listener, |_| ScriptedCall {
        tool_name: "workspace_edit",
        arguments_json: serde_json::to_string(&json!({
            "path": "notes.txt",
            "old_string": "alpha stays intact",
            "new_string": "should never be written"
        }))
        .unwrap(),
        final_summary: "Did not edit.",
    });

    let sid = {
        let host = FormalHost::open_channels_qa(
            &root,
            HostEnvironment::new("darwin", false, false).unwrap(),
            policy.clone(),
            vault,
        )
        .unwrap();
        let g = call(&host, json!({"command":"bootstrap"}))["generation"]
            .as_str()
            .unwrap()
            .to_owned();
        call(
            &host,
            json!({"command":"attach","generation":g,"observed":{}}),
        );
        stage_and_create_channels(&host, &g, &base_url);
        let alpha_ws = create_bound_project(&host, &g, "Project Alpha", &alpha);
        let sid = call(
            &host,
            json!({
                "command": "invoke",
                "generation": g,
                "channel": "agent:create-session",
                "args": ["Abort Paths", "ch-openai", alpha_ws]
            }),
        )["value"]["id"]
            .as_str()
            .unwrap()
            .to_owned();

        // 1. 拒绝写入
        let send_deny = host
            .command(
                "main",
                json!({
                    "command": "invoke",
                    "generation": g,
                    "channel": "agent:send-message",
                    "args": [{
                        "sessionId": sid,
                        "userMessage": "deny this edit",
                        "channelId": "ch-openai",
                        "modelId": "owned-text",
                        "workspaceId": alpha_ws,
                        "taskMode": "coding",
                        "requestId": "req-deny",
                        "startedAt": 3001
                    }]
                }),
            )
            .unwrap();
        let perm_deny = wait_for_pending_permission(&host, &g, &sid);
        call(
            &host,
            json!({
                "command": "invoke",
                "generation": g,
                "channel": "agent:permission:respond",
                "args": [{
                    "requestId": perm_deny["requestId"],
                    "behavior": "deny",
                    "alwaysAllow": false
                }]
            }),
        );
        send_deny.wait(Duration::from_secs(5)).unwrap();
        assert_eq!(sha256_file(&alpha_note), initial_sha);

        // 2. 停止中断
        let send_stop = host
            .command(
                "main",
                json!({
                    "command": "invoke",
                    "generation": g,
                    "channel": "agent:send-message",
                    "args": [{
                        "sessionId": sid,
                        "userMessage": "stop this edit",
                        "channelId": "ch-openai",
                        "modelId": "owned-text",
                        "workspaceId": alpha_ws,
                        "taskMode": "coding",
                        "requestId": "req-stop",
                        "startedAt": 3002
                    }]
                }),
            )
            .unwrap();
        let _perm_stop = wait_for_pending_permission(&host, &g, &sid);
        call(
            &host,
            json!({
                "command": "invoke",
                "generation": g,
                "channel": "agent:stop",
                "args": [sid]
            }),
        );
        let _ = send_stop.wait(Duration::from_secs(5));
        assert_eq!(sha256_file(&alpha_note), initial_sha);

        // 3. 在待确认时直接退出并重启
        let _send_quit = host
            .command(
                "main",
                json!({
                    "command": "invoke",
                    "generation": g,
                    "channel": "agent:send-message",
                    "args": [{
                        "sessionId": sid,
                        "userMessage": "quit while pending",
                        "channelId": "ch-openai",
                        "modelId": "owned-text",
                        "workspaceId": alpha_ws,
                        "taskMode": "coding",
                        "requestId": "req-quit",
                        "startedAt": 3003
                    }]
                }),
            )
            .unwrap();
        let _perm_quit = wait_for_pending_permission(&host, &g, &sid);
        sid
    };

    assert_eq!(sha256_file(&alpha_note), initial_sha);
    let hits_before_restart = server.hits.load(Ordering::Acquire);

    let vault2 = FakeVault::open(root.path().join("qa-vault")).unwrap();
    let host2 = FormalHost::open_channels_qa(
        &root,
        HostEnvironment::new("darwin", false, false).unwrap(),
        policy,
        vault2,
    )
    .unwrap();
    let g2 = call(&host2, json!({"command":"bootstrap"}))["generation"]
        .as_str()
        .unwrap()
        .to_owned();
    call(
        &host2,
        json!({"command":"attach","generation":g2,"observed":{}}),
    );
    let pending = call(
        &host2,
        json!({
            "command": "invoke",
            "generation": g2,
            "channel": "agent:get-pending-requests",
            "args": [sid]
        }),
    );
    assert_eq!(pending["value"]["permissions"], json!([]));
    assert_eq!(sha256_file(&alpha_note), initial_sha);
    assert_eq!(server.hits.load(Ordering::Acquire), hits_before_restart);
}

#[test]
fn coding_guardrails_reject_unbound_anthropic_and_unsafe_paths() {
    let (root, alpha, _beta, listener, policy, vault) = setup_temp_env("guards");
    std::fs::write(alpha.join("notes.txt"), "dup\ndup\n").unwrap();
    let base_url = format!("http://{}/v1", listener.local_addr().unwrap());
    let server = spawn_scripted_openai(listener, |_| ScriptedCall {
        tool_name: "workspace_edit",
        arguments_json: serde_json::to_string(&json!({
            "path": "../escape.txt",
            "old_string": "x",
            "new_string": "y"
        }))
        .unwrap(),
        final_summary: "Blocked unsafe path.",
    });

    let host = FormalHost::open_channels_qa(
        &root,
        HostEnvironment::new("darwin", false, false).unwrap(),
        policy,
        vault,
    )
    .unwrap();
    let g = call(&host, json!({"command":"bootstrap"}))["generation"]
        .as_str()
        .unwrap()
        .to_owned();
    call(
        &host,
        json!({"command":"attach","generation":g,"observed":{}}),
    );
    stage_and_create_channels(&host, &g, &base_url);

    let alpha_ws = create_bound_project(&host, &g, "Project Alpha", &alpha);
    let unbound_ws = call(
        &host,
        json!({
            "command": "invoke",
            "generation": g,
            "channel": "agent:create-workspace",
            "args": ["Unbound Project"]
        }),
    )["value"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let sid_unbound = call(
        &host,
        json!({
            "command": "invoke",
            "generation": g,
            "channel": "agent:create-session",
            "args": ["Unbound", "ch-openai", unbound_ws]
        }),
    )["value"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let err_unbound = try_call(
        &host,
        json!({
            "command": "invoke",
            "generation": g,
            "channel": "agent:send-message",
            "args": [{
                "sessionId": sid_unbound,
                "userMessage": "try unbound",
                "channelId": "ch-openai",
                "modelId": "owned-text",
                "workspaceId": unbound_ws,
                "taskMode": "coding",
                "requestId": "req-unbound",
                "startedAt": 4001
            }]
        }),
    )
    .unwrap_err();
    assert_eq!(err_unbound.0, "projectDirectoryUnavailable");

    let sid_bound = call(
        &host,
        json!({
            "command": "invoke",
            "generation": g,
            "channel": "agent:create-session",
            "args": ["Bound", "ch-openai", alpha_ws]
        }),
    )["value"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let err_anth = try_call(
        &host,
        json!({
            "command": "invoke",
            "generation": g,
            "channel": "agent:send-message",
            "args": [{
                "sessionId": sid_bound,
                "userMessage": "try anthropic",
                "channelId": "ch-anth",
                "modelId": "owned-anth",
                "workspaceId": alpha_ws,
                "taskMode": "coding",
                "requestId": "req-anth",
                "startedAt": 4002
            }]
        }),
    )
    .unwrap_err();
    assert_eq!(err_anth.0, "toolUnsupported");
    assert_eq!(server.hits.load(Ordering::Acquire), 0);

    // 越界路径在 tool_worker/prepare 阶段被拦截，不会发起权限请求也不会写文件。
    let err_escape = try_call(
        &host,
        json!({
            "command": "invoke",
            "generation": g,
            "channel": "agent:send-message",
            "args": [{
                "sessionId": sid_bound,
                "userMessage": "try escape",
                "channelId": "ch-openai",
                "modelId": "owned-text",
                "workspaceId": alpha_ws,
                "taskMode": "coding",
                "requestId": "req-escape",
                "startedAt": 4003
            }]
        }),
    )
    .unwrap_err();
    assert_eq!(err_escape.0, "responseFailed");
    assert!(!alpha.parent().unwrap().join("escape.txt").exists());
    let pending_after_escape = call(
        &host,
        json!({
            "command": "invoke",
            "generation": g,
            "channel": "agent:get-pending-requests",
            "args": [sid_bound]
        }),
    );
    assert_eq!(pending_after_escape["value"]["permissions"], json!([]));
    let err_retry = try_call(
        &host,
        json!({
            "command": "invoke",
            "generation": g,
            "channel": "agent:send-message",
            "args": [{
                "sessionId": sid_bound,
                "requestId": "req-escape-retry",
                "startedAt": 4004,
                "retryOfRequestId": "req-escape"
            }]
        }),
    )
    .unwrap_err();
    assert_eq!(err_retry.0, "requestConflict");
}
