//! 受限的原生窗口验收 Coding 工具服务；仅接受已知 owned-text 模型、严格工具白名单及固定测试标记。
use crate::desktop_runtime::protocol::Result;
use serde_json::{json, Value};
use std::{io::Write, net::TcpStream};

struct CodingFixture {
    old_string: &'static str,
    new_string: &'static str,
    summary: &'static str,
}

fn fixture_for_prompt(prompt: &str) -> Option<CodingFixture> {
    if prompt.contains("[qa:coding-edit]") {
        Some(CodingFixture {
            old_string: "alpha line two\n",
            new_string: "alpha line two (edited)\n",
            summary: "Updated Project Alpha notes.txt cleanly.",
        })
    } else if prompt.contains("[qa:coding-stale]") {
        Some(CodingFixture {
            old_string: "beta line two\n",
            new_string: "beta line two (edited)\n",
            summary: "Updated Project Beta notes.txt cleanly.",
        })
    } else if prompt.contains("[qa:coding-deny]") {
        Some(CodingFixture {
            old_string: "beta line one\n",
            new_string: "beta denied\n",
            summary: "Skipped denied edit.",
        })
    } else if prompt.contains("[qa:coding-cancel]") {
        Some(CodingFixture {
            old_string: "beta line one\n",
            new_string: "beta cancelled\n",
            summary: "Edit cancelled.",
        })
    } else if prompt.contains("[qa:coding-switch]") {
        Some(CodingFixture {
            old_string: "alpha line one\n",
            new_string: "alpha switched\n",
            summary: "Edit interrupted before confirmation.",
        })
    } else {
        None
    }
}

fn valid_tool_list(request: &Value) -> bool {
    let Some(tools) = request.get("tools").and_then(Value::as_array) else {
        return false;
    };
    let names: Vec<&str> = tools
        .iter()
        .filter_map(|t| t.get("function")?.get("name")?.as_str())
        .collect();
    names.len() == tools.len() && names == ["workspace_list", "workspace_read", "workspace_edit"]
}

fn build_sse_response(key_version: u8, request: &Value) -> Option<(String, &'static str)> {
    if key_version != 1
        || request.get("model").and_then(Value::as_str) != Some("owned-text")
        || request.get("stream").and_then(Value::as_bool) != Some(true)
        || request.get("parallel_tool_calls").and_then(Value::as_bool) != Some(false)
        || !valid_tool_list(request)
    {
        return None;
    }
    let messages = request.get("messages")?.as_array()?;
    let last_user_idx = messages.iter().rposition(|m| m["role"] == "user")?;
    let prompt = messages[last_user_idx].get("content")?.as_str()?;
    let fixture = fixture_for_prompt(prompt)?;
    let has_tool_result = messages[last_user_idx..]
        .iter()
        .any(|m| m["role"] == "tool");
    let sse = if !has_tool_result {
        let args = serde_json::to_string(&json!({
            "path": "notes.txt",
            "old_string": fixture.old_string,
            "new_string": fixture.new_string
        }))
        .ok()?;
        let chunk = json!({
            "choices": [{
                "index": 0,
                "delta": {
                    "tool_calls": [{
                        "index": 0,
                        "id": format!("qa-edit-{last_user_idx}"),
                        "type": "function",
                        "function": {
                            "name": "workspace_edit",
                            "arguments": args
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
                "delta": {
                    "content": fixture.summary
                },
                "finish_reason": "stop"
            }]
        });
        format!("data: {chunk}\n\ndata: [DONE]\n\n")
    };
    Some((sse, "completed"))
}

pub(super) fn respond(s: &mut TcpStream, key_version: u8, request: &Value) -> Result<&'static str> {
    let Some((sse, phase)) = build_sse_response(key_version, request) else {
        s.write_all(
            b"HTTP/1.1 422 Unprocessable Content\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
        )?;
        return Ok("text-invalid");
    };
    write!(
        s,
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{sse}",
        sse.len()
    )?;
    Ok(phase)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn valid_tools() -> Value {
        json!([
            {"type": "function", "function": {"name": "workspace_list"}},
            {"type": "function", "function": {"name": "workspace_read"}},
            {"type": "function", "function": {"name": "workspace_edit"}}
        ])
    }

    #[test]
    fn coding_mock_enforces_whitelist_and_returns_two_round_sse() {
        let round0 = json!({
            "model": "owned-text",
            "stream": true,
            "parallel_tool_calls": false,
            "tools": valid_tools(),
            "messages": [{"role": "user", "content": "[qa:coding-edit] Update notes.txt"}]
        });
        let (sse0, phase0) = build_sse_response(1, &round0).unwrap();
        assert_eq!(phase0, "completed");
        assert!(sse0.contains("workspace_edit"));
        assert!(sse0.contains("[DONE]"));

        let round1 = json!({
            "model": "owned-text",
            "stream": true,
            "parallel_tool_calls": false,
            "tools": valid_tools(),
            "messages": [
                {"role": "user", "content": "[qa:coding-edit] Update notes.txt"},
                {"role": "assistant", "content": ""},
                {"role": "tool", "tool_call_id": "qa-edit-0", "content": "Updated notes.txt"}
            ]
        });
        let (sse1, phase1) = build_sse_response(1, &round1).unwrap();
        assert_eq!(phase1, "completed");
        assert!(sse1.contains("Updated Project Alpha notes.txt cleanly."));

        let mut bad_tools = round0.clone();
        bad_tools["tools"] = json!([
            {"type": "function", "function": {"name": "bash"}}
        ]);
        assert!(build_sse_response(1, &bad_tools).is_none());
        assert!(build_sse_response(2, &round0).is_none());
    }
}
