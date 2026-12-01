//! 工具与权限的唯一核心类型；公开字段在信任边界再次校验。
use crate::run_types::{validate_id, RunError, MAX_INPUT_BYTES};
use serde::{Deserialize, Serialize};
use std::{sync::atomic::AtomicBool, time::Duration};
pub const MAX_TOOL_ARGUMENT_BYTES: usize = 2048;
pub const MAX_TOOL_RESULT_BYTES: usize = 4096;
/// 完整差异按 JSON 编码后计量；超限时拒绝而不是向用户展示被截断的差异。
pub const MAX_EDIT_DIFF_BYTES: usize = 6144;
/// 同一次编辑调用在外部文件变化后最多重新展示的次数（含首次展示）。
pub const MAX_EDIT_REVISIONS: u32 = 3;
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolName {
    WorkspaceList,
    WorkspaceRead,
    WorkspaceEdit,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ToolArguments {
    pub path: String,
    #[serde(
        default,
        rename = "old_string",
        skip_serializing_if = "Option::is_none"
    )]
    pub old_string: Option<String>,
    #[serde(
        default,
        rename = "new_string",
        skip_serializing_if = "Option::is_none"
    )]
    pub new_string: Option<String>,
}
impl ToolArguments {
    pub fn path_only(path: impl Into<String>) -> Self {
        Self {
            path: path.into(),
            old_string: None,
            new_string: None,
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ProviderToolCall {
    pub id: String,
    pub name: String,
    pub arguments: String,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    content = "call",
    rename_all = "camelCase",
    deny_unknown_fields
)]
pub enum ToolRoundOutput {
    Stop,
    ToolCall(ProviderToolCall),
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ToolCall {
    pub round: u8,
    pub call_id: String,
    pub name: ToolName,
    pub arguments: ToolArguments,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ToolOutcome {
    Succeeded,
    Denied,
    Expired,
    Cancelled,
    Failed,
    Interrupted,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ToolResult {
    pub call_id: String,
    pub outcome: ToolOutcome,
    pub content: String,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub enum TranscriptMessage {
    User {
        text: String,
    },
    Assistant {
        round: u8,
        text: String,
        #[serde(deserialize_with = "required_option")]
        call: Option<ToolCall>,
    },
    Tool {
        result: ToolResult,
    },
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ToolContext {
    pub messages: Vec<TranscriptMessage>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ToolSpec {
    pub name: ToolName,
    pub description: String,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PermissionDecision {
    Granted,
    Denied,
    Expired,
    Cancelled,
    Interrupted,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PermissionTicket {
    pub permission_id: String,
    pub run_id: String,
    pub call: ToolCall,
    pub workspace_revision: String,
    pub expires_at_ms: u64,
    /// 文件编辑审批时展示给用户的完整差异；批准只对该预览的哈希生效。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preview: Option<Box<EditPreview>>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PermissionReply {
    pub permission_id: String,
    pub decision: PermissionDecision,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval_hash: Option<String>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PermissionReceipt {
    pub permission_id: String,
    pub decision: PermissionDecision,
    pub sequence: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval_hash: Option<String>,
}
/// 展示给用户的文件编辑全貌：项目、相对路径、基线与新内容摘要、完整差异。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct EditPreview {
    pub workspace_id: String,
    pub project_name: String,
    pub path: String,
    pub base_sha256: String,
    pub proposed_sha256: String,
    pub approval_hash: String,
    pub revision: u32,
    pub stale_notice: bool,
    pub additions: u32,
    pub deletions: u32,
    pub diff: String,
}
fn is_sha256_hex(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
impl EditPreview {
    pub fn validate(&self) -> Result<(), RunError> {
        validate_id(&self.workspace_id).map_err(|_| RunError::ToolArguments)?;
        if self.project_name.is_empty()
            || self.project_name.len() > 256
            || self.path.is_empty()
            || self.path.len() > 128
            || ![
                &self.base_sha256,
                &self.proposed_sha256,
                &self.approval_hash,
            ]
            .iter()
            .all(|h| is_sha256_hex(h))
            || self.revision == 0
            || self.revision > MAX_EDIT_REVISIONS
            || self.stale_notice != (self.revision > 1)
            || self.diff.is_empty()
            || serde_json::to_vec(&self.diff)
                .map_err(|_| RunError::ToolLimit)?
                .len()
                > MAX_EDIT_DIFF_BYTES
        {
            return Err(RunError::ToolArguments);
        }
        Ok(())
    }
}
/// 首次展示沿用原权限 ID；外部变化后的重新确认使用带修订号的新 ID。
pub fn permission_id_for(run_id: &str, round: u8, revision: u32) -> String {
    if revision <= 1 {
        format!("p-{run_id}-{round}")
    } else {
        format!("p-{run_id}-{round}-r{revision}")
    }
}
/// 执行前准备：普通工具直接放行，编辑工具返回待展示的差异，或在不满足条件时直接拒绝。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ToolPrepared {
    Ready,
    EditPreview(EditPreview),
    Rejected(ToolResult),
}
/// 批准后的执行结果；文件在确认前发生变化时不写入，而是要求按新差异重新确认。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ToolExecOutcome {
    Finished(ToolResult),
    NeedsReapproval(EditPreview),
}
#[derive(Clone, Debug)]
pub struct ToolRunOptions {
    pub workspace_revision: String,
    pub permission_timeout: Duration,
    pub run_timeout: Duration,
}
impl ToolRunOptions {
    pub fn new(
        workspace_revision: String,
        permission_timeout: Duration,
        run_timeout: Duration,
    ) -> Result<Self, RunError> {
        validate_revision(&workspace_revision)?;
        if permission_timeout.is_zero()
            || permission_timeout > Duration::from_secs(60)
            || run_timeout.is_zero()
            || run_timeout > Duration::from_secs(120)
        {
            return Err(RunError::ToolArguments);
        }
        Ok(Self {
            workspace_revision,
            permission_timeout,
            run_timeout,
        })
    }
}
/// 仅受信任的有界合成文件执行器；调用和结果提交共用生命周期锁。
/// 必须迅速返回，不能在此接口接入网络、shell 或无界文件操作。
pub trait ToolExecutor: Send + Sync {
    fn workspace_revision(&self) -> &str;
    fn catalog(&self) -> Vec<ToolSpec>;
    fn execute(&self, call: &ToolCall, cancelled: &AtomicBool) -> Result<ToolResult, RunError>;
    /// 授权请求前的准备；默认不需要差异预览。
    fn prepare(&self, _call: &ToolCall, _revision: u32) -> Result<ToolPrepared, RunError> {
        Ok(ToolPrepared::Ready)
    }
    /// 批准后的执行入口。`on_commit_start` 在任何持久副作用之前调用一次，
    /// 以提交 ToolStarted；若文件已变化，必须在调用它之前返回 NeedsReapproval。
    fn execute_checked(
        &self,
        call: &ToolCall,
        _preview: Option<&EditPreview>,
        cancelled: &AtomicBool,
        on_commit_start: &mut dyn FnMut() -> Result<(), RunError>,
    ) -> Result<ToolExecOutcome, RunError> {
        on_commit_start()?;
        Ok(ToolExecOutcome::Finished(self.execute(call, cancelled)?))
    }
}
pub(crate) fn validate_revision(s: &str) -> Result<(), RunError> {
    validate_id(s).map_err(|_| RunError::ToolArguments)
}
/// 相对路径只允许普通片段；绝对路径、父级、控制字符与盘符一律拒绝。
pub(crate) fn safe_relative_path(path: &str) -> bool {
    !path.is_empty()
        && path.len() <= 128
        && !path.starts_with('/')
        && !path.contains('\\')
        && !path.contains(':')
        && !path.chars().any(char::is_control)
        && path.split('/').all(|part| !matches!(part, "" | "." | ".."))
}
impl ToolCall {
    pub fn validate(&self) -> Result<(), RunError> {
        validate_id(&self.call_id).map_err(|_| RunError::ToolArguments)?;
        let a = &self.arguments;
        let shape = match self.name {
            ToolName::WorkspaceList | ToolName::WorkspaceRead => {
                a.old_string.is_none() && a.new_string.is_none()
            }
            ToolName::WorkspaceEdit => {
                safe_relative_path(&a.path)
                    && a.old_string.as_deref().is_some_and(|s| !s.is_empty())
                    && a.new_string.is_some()
                    && a.old_string != a.new_string
            }
        };
        if !shape
            || self.round >= 4
            || a.path.len() > 128
            || serde_json::to_vec(a)
                .map_err(|_| RunError::ToolArguments)?
                .len()
                > MAX_TOOL_ARGUMENT_BYTES
        {
            return Err(RunError::ToolArguments);
        }
        Ok(())
    }
    pub fn from_provider(round: u8, raw: ProviderToolCall) -> Result<Self, RunError> {
        if raw.arguments.len() > MAX_TOOL_ARGUMENT_BYTES {
            return Err(RunError::ToolArguments);
        }
        let name = match raw.name.as_str() {
            "workspace_list" => ToolName::WorkspaceList,
            "workspace_read" => ToolName::WorkspaceRead,
            "workspace_edit" => ToolName::WorkspaceEdit,
            _ => return Err(RunError::ToolUnsupported),
        };
        let arguments: ToolArguments =
            serde_json::from_str(&raw.arguments).map_err(|_| RunError::ToolArguments)?;
        // 显式 null 与缺省不同；所有出现的参数都必须是字符串。
        let value: serde_json::Value =
            serde_json::from_str(&raw.arguments).map_err(|_| RunError::ToolArguments)?;
        if !value
            .as_object()
            .is_some_and(|o| o.values().all(serde_json::Value::is_string))
        {
            return Err(RunError::ToolArguments);
        }
        let call = Self {
            round,
            call_id: raw.id,
            name,
            arguments,
        };
        call.validate()?;
        Ok(call)
    }
}
impl ToolResult {
    pub fn validate(&self) -> Result<(), RunError> {
        validate_id(&self.call_id).map_err(|_| RunError::ToolArguments)?;
        if self.content.len() > MAX_TOOL_RESULT_BYTES
            || serde_json::to_vec(self)
                .map_err(|_| RunError::ToolLimit)?
                .len()
                > MAX_TOOL_RESULT_BYTES
        {
            return Err(RunError::ToolLimit);
        }
        Ok(())
    }
}

pub(crate) fn required_option<'de, D: serde::Deserializer<'de>, T: Deserialize<'de>>(
    d: D,
) -> Result<Option<T>, D::Error> {
    Option::<T>::deserialize(d)
}

/// 工具输入按完整JSON字符串计量；legacy text入口继续沿原raw字节契约。
pub(crate) fn validate_tool_input(input: &str) -> Result<(), RunError> {
    if input.trim().is_empty() {
        return Err(RunError::EmptyInput);
    }
    if input.len() > MAX_INPUT_BYTES
        || serde_json::to_vec(input)
            .map_err(|_| RunError::InputTooLarge)?
            .len()
            > MAX_INPUT_BYTES
    {
        return Err(RunError::InputTooLarge);
    }
    Ok(())
}
#[cfg(test)]
mod encoded_input_tests {
    use super::*;
    #[test]
    fn complete_json_input_boundary_counts_quotes_unicode_and_escapes() {
        for fragment in ["x", "é", "\u{1}", "\"\\\n"] {
            let width = serde_json::to_vec(fragment).unwrap().len() - 2;
            let mut input = fragment.repeat((MAX_INPUT_BYTES - 2) / width);
            input
                .push_str(&"x".repeat(MAX_INPUT_BYTES - serde_json::to_vec(&input).unwrap().len()));
            assert_eq!(serde_json::to_vec(&input).unwrap().len(), MAX_INPUT_BYTES);
            assert_eq!(validate_tool_input(&input), Ok(()));
            input.push('x');
            assert_eq!(validate_tool_input(&input), Err(RunError::InputTooLarge));
        }
    }
}
