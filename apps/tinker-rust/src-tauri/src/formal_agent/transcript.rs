//! 从已提交的会话投影导出只读 Markdown，完全忽略未列入展示契约的字段。
use super::{actor::Actor, projection};
use crate::desktop_runtime::{
    protocol::{id, DesktopError, Result},
    DocumentSource,
};
use serde_json::Value;
use std::collections::{HashMap, HashSet};

const MAX_BYTES: usize = 2 * 1024 * 1024;
const OMITTED: &str = "[Non-text content omitted]\n\n";

impl Actor {
    pub(super) fn transcript_session(&self, sid: &str) -> Result<Value> {
        id(sid)?;
        let session = self.session(sid)?;
        if session["importError"] == "corruptImport" {
            return Err(DesktopError("corruptImport"));
        }
        if self.image_busy(sid)
            || self
                .entries
                .get(sid)
                .is_some_and(|entry| projection::active(&entry.turn))
        {
            return Err(DesktopError("transcriptActive"));
        }
        Ok(session)
    }

    pub(super) fn export_transcript(&self, sid: &str) -> Result<Vec<u8>> {
        let session = self.transcript_session(sid)?;
        let turns = self.turns(sid)?;
        let history = self.history_from_turns(sid, &turns)?;
        render(
            session["title"]
                .as_str()
                .ok_or(DesktopError("invalidReply"))?,
            &turns,
            history["sdkMessages"]
                .as_array()
                .ok_or(DesktopError("invalidReply"))?,
        )
    }
}

struct Markdown(String);
impl Markdown {
    fn append(&mut self, text: &str) -> Result<()> {
        if text.len() > MAX_BYTES - self.0.len() {
            return Err(DesktopError("historyLimit"));
        }
        self.0.push_str(text);
        Ok(())
    }
    // 每行单独缩进，Markdown 标记、HTML 和用户自己的代码围栏按字面显示。
    fn literal(&mut self, text: &str) -> Result<()> {
        if text.len() > MAX_BYTES {
            return Err(DesktopError("historyLimit"));
        }
        let mut rest = text;
        while !rest.is_empty() {
            let end = rest.find(['\r', '\n']).unwrap_or(rest.len());
            self.append("    ")?;
            self.append(&rest[..end])?;
            self.append("\n")?;
            rest = &rest[end..];
            if let Some(next) = rest.strip_prefix("\r\n") {
                rest = next;
            } else if !rest.is_empty() {
                rest = &rest[1..];
            }
        }
        self.append("\n")
    }
}

fn locator(value: &Value) -> Result<String> {
    let s: DocumentSource =
        serde_json::from_value(value.clone()).map_err(|_| DesktopError("invalidReply"))?;
    if s.filename.is_empty()
        || s.filename.contains(['/', '\\'])
        || s.filename.chars().any(char::is_control)
        || s.page == Some(0)
        || s.start_line == 0
        || s.end_line < s.start_line
    {
        return Err(DesktopError("invalidReply"));
    }
    let page = s.page.map(|p| format!("page {p}, ")).unwrap_or_default();
    Ok(format!(
        "{} ({page}lines {}–{})",
        s.filename, s.start_line, s.end_line
    ))
}

fn render(title: &str, turns: &[Value], messages: &[Value]) -> Result<Vec<u8>> {
    if turns.iter().any(projection::active)
        || messages
            .iter()
            .any(|m| m["_desktopImageTaskStatus"] == "running")
    {
        return Err(DesktopError("transcriptActive"));
    }
    // 来源只取自持久化的用户轮次。显示消息和导入附件的附加字段不能提供来源内容。
    let mut sources = HashMap::new();
    for turn in turns
        .iter()
        .filter(|t| !t["documentSource"].is_null() && t["importedMessages"].is_null())
    {
        let id = turn["userMessageId"]
            .as_str()
            .ok_or(DesktopError("invalidReply"))?;
        if sources.insert(id, &turn["documentSource"]).is_some() {
            return Err(DesktopError("invalidReply"));
        }
    }
    // 与搜索及原生渲染器一致：混合工具回合的错误只显示错误标签。
    let tool_runs_with_blocks: HashSet<&str> = messages
        .iter()
        .filter(|m| super::search_text::normal_assistant_blocks(m))
        .filter_map(|m| m["_desktopRunId"].as_str())
        .collect();
    let mut out = Markdown(String::from("# Conversation\n\n"));
    out.literal(title)?;
    let header_len = out.0.len();
    for message in messages {
        let user = match message["type"].as_str() {
            Some("user") => true,
            Some("assistant") => false,
            _ => continue,
        };
        if !message["parent_tool_use_id"].is_null()
            || message["isMeta"] == true
            || message["isSynthetic"] == true
        {
            continue;
        }
        let blocks = message["message"]["content"]
            .as_array()
            .ok_or(DesktopError("invalidReply"))?;
        if user && blocks.iter().any(|b| b["type"] == "tool_result") {
            // 工具返回值及同一行的伴随文本不代表一次用户提问。
            continue;
        }
        if !message["_desktopQueueDisposition"].is_null()
            && message["_desktopQueueDisposition"] != "bound"
        {
            continue;
        }
        // 导入会话保留附件说明文字；原生指令按 SDK 的整条纯文本消息识别。
        if user
            && message["_electronImported"] != true
            && message.get("_importedFiles").is_none()
            && blocks.iter().all(|block| block["type"] == "text")
            && blocks
                .iter()
                .filter_map(|block| block["text"].as_str())
                .collect::<String>()
                .trim()
                == "/compact"
        {
            continue;
        }
        out.append(if user {
            "## User\n\n"
        } else {
            "## Assistant\n\n"
        })?;
        let mut omitted = !message["imageEditReference"].is_null()
            || message["_importedFiles"]
                .as_array()
                .is_some_and(|f| !f.is_empty());
        let mut written = false;
        let visible_partial = matches!(
            message["_desktopRuntimeStatus"].as_str(),
            Some("failed" | "interrupted")
        ) && !message["_desktopRunId"]
            .as_str()
            .is_some_and(|id| tool_runs_with_blocks.contains(id));
        if message["error"].is_null() || visible_partial {
            for block in blocks {
                if block["type"] != "text" {
                    omitted = true;
                    continue;
                }
                let text = block["text"].as_str().ok_or(DesktopError("invalidReply"))?;
                if !text.is_empty() {
                    out.literal(text)?;
                    written = true;
                }
            }
        }
        if omitted || !written {
            out.append(OMITTED)?;
        }
        if let Some(source) = message["uuid"]
            .as_str()
            .filter(|_| user)
            .and_then(|id| sources.get(id))
        {
            out.append("Source\n\n")?;
            out.literal(&locator(source)?)?;
        }
    }
    if out.0.len() == header_len {
        return Err(DesktopError("transcriptEmpty"));
    }
    Ok(out.0.into_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn message(role: &str, content: Value) -> Value {
        json!({"type":role,"uuid":"m","message":{"content":content}})
    }
    #[test]
    fn transcript_exports_selected_visible_text_and_saved_locator_only() {
        let source = json!({"filename":"readme.pdf","documentId":"private-id","page":2,"startLine":3,"endLine":5});
        let turns = [json!({"userMessageId":"m","documentSource":source,"status":"completed"})];
        let mut user = message("user", json!([{"type":"text","text":"旧问题"}]));
        user["_desktopDocumentSource"] = json!({"filename":"foreign-name","excerpt":"raw-secret"});
        let mut assistant = message(
            "assistant",
            json!([{"type":"text","text":"first answer"},{"type":"thinking","thinking":"reason-secret"},{"type":"tool_use","input":{"path":"tool-secret"}}]),
        );
        assistant["message"]["model"] = json!("provider-secret");
        let imported = json!({"uuid":"legacy","type":"assistant","_electronImported":true,"_importedFiles":[{"path":"source-secret"}],"message":{"content":[{"type":"text","text":"imported reply"}]}});
        let result = message(
            "user",
            json!([{"type":"tool_result","content":"tool result secret"},{"type":"text","text":"machine result secret"}]),
        );
        let history = [
            user,
            assistant,
            result,
            imported,
            message("system", json!([{"type":"text","text":"system-secret"}])),
        ];
        let text = String::from_utf8(render("合成标题", &turns, &history).unwrap()).unwrap();
        for keep in [
            "合成标题",
            "## User",
            "## Assistant",
            "readme.pdf (page 2, lines 3–5)",
            "[Non-text content omitted]",
        ] {
            assert!(text.contains(keep), "{keep}");
        }
        assert!(text.find("旧问题").unwrap() < text.find("first answer").unwrap());
        assert!(text.find("first answer").unwrap() < text.find("imported reply").unwrap());
        for hidden in ["secret", "private-id", "foreign-name"] {
            assert!(!text.contains(hidden), "{hidden}");
        }
    }
    #[test]
    fn transcript_keeps_visible_failed_partial_and_omits_hidden_tool_error_body() {
        let mut partial = message(
            "assistant",
            json!([{"type":"text","text":"visible partial"}]),
        );
        partial["_desktopRuntimeStatus"] = json!("interrupted");
        partial["error"] = json!({"message":"network detail secret"});
        let mut call = message(
            "assistant",
            json!([{"type":"tool_use","input":"private tool args"}]),
        );
        call["_desktopRunId"] = json!("tools-run");
        let mut hidden = partial.clone();
        hidden["_desktopRunId"] = json!("tools-run");
        hidden["message"]["content"][0]["text"] = json!("hidden failed body");
        let text =
            String::from_utf8(render("title", &[], &[partial, call, hidden]).unwrap()).unwrap();
        assert!(text.contains("visible partial"));
        assert!(!text.contains("hidden failed body"));
        assert!(!text.contains("network detail secret"));
        assert!(!text.contains("private tool args"));
    }

    #[test]
    fn transcript_rejects_empty_active_and_oversized_sessions() {
        assert_eq!(render("title", &[], &[]).unwrap_err().0, "transcriptEmpty");
        let question = message("user", json!([{"type":"text","text":"draft"}]));
        assert_eq!(
            render(
                "title",
                &[json!({"status":"running"})],
                std::slice::from_ref(&question)
            )
            .unwrap_err()
            .0,
            "transcriptActive"
        );
        let mut image = question;
        image["_desktopImageTaskStatus"] = json!("running");
        assert_eq!(
            render("title", &[], &[image]).unwrap_err().0,
            "transcriptActive"
        );
        let large = message(
            "assistant",
            json!([{"type":"text","text":"x".repeat(MAX_BYTES)}]),
        );
        assert_eq!(
            render("title", &[], &[large]).unwrap_err().0,
            "historyLimit"
        );
    }
    #[test]
    fn transcript_keeps_imported_attachment_captions_and_skips_native_compaction_and_synthetic_messages(
    ) {
        let mut imported = message("user", json!([{"type":"text", "text":"/compact"}]));
        imported["_importedFiles"] = json!([{"filename":"hidden.txt"}]);
        let mut flagged = message("user", json!([{"type":"text", "text":"/compact"}]));
        flagged["_electronImported"] = json!(true);
        let native = message(
            "user",
            json!([{"type":"text","text":" /com"},{"type":"text","text":"pact " }]),
        );
        let mut synthetic = message(
            "user",
            json!([{"type":"text","text":"synthetic host only"}]),
        );
        synthetic["isSynthetic"] = json!(true);
        let text = String::from_utf8(
            render("title", &[], &[imported, flagged, native, synthetic]).unwrap(),
        )
        .unwrap();
        assert_eq!(text.matches("## User").count(), 2);
        assert_eq!(text.matches("    /compact\n").count(), 2);
        assert!(text.contains(OMITTED));
        assert!(!text.contains("hidden.txt"));
        assert!(!text.contains("synthetic host only"));
    }

    #[test]
    fn transcript_preserves_literal_native_prompts_including_unclosed_file_markup() {
        use crate::{desktop_runtime::Turn, session_lifecycle::RunStatus};
        for prompt in [
            "<attached_files>typed example</attached_files>\nbefore\n```\n</pre><img src=address>\nafter",
            "<attached_files>example with no closing tag",
            "<referenced_directory path=example>typed list</referenced_directory>\nquestion",
            "<referenced_directory path=example>unfinished example",
        ] {
            let turn = Turn {
                session_id: "session-test".into(), request_id: "request".into(), run_id: "run".into(),
                user_message_id: "request-user".into(), assistant_message_id: "request-assistant".into(),
                profile_id: "local-mock".into(), model_id: "local-mock-a".into(), config_revision: "1".into(),
                effort: None, started_at: 1, user_message: prompt.into(), document_source: None,
                assistant_message: "response".into(), status: RunStatus::Completed, sequence: 2, error_code: None,
            };
            let turns = [json!(turn)];
            let history = projection::text_task_history(&turns);
            let text = String::from_utf8(render("title\n\n<img>", &turns, history["sdkMessages"].as_array().unwrap()).unwrap()).unwrap();
            let literal = prompt.lines().map(|line| format!("    {line}\n")).collect::<String>();
            assert!(text.contains(&literal), "missing literal prompt: {prompt}");
            assert!(!text.contains(OMITTED));
            assert!(!text.contains("\n<img>\n"));
        }
    }
}
