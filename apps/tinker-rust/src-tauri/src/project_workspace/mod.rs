//! 绑定项目目录的有界文本文件执行器；只接受用户确认后的完整 diff 写入一次。
pub mod diff;
mod fs_safe;

pub use fs_safe::directory_dev_ino;

use crate::{
    run_types::{validate_id, RunError},
    tool_types::*,
};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Mutex,
    },
};

/// 单个待编辑文本文件的最大字节数（64 KiB）。
pub const MAX_EDIT_FILE_BYTES: usize = 64 * 1024;
static TMP_SEQ: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BoundProjectDirectory {
    pub workspace_id: String,
    pub project_name: String,
    pub path: PathBuf,
    pub device: u64,
    pub inode: u64,
}

#[derive(Clone)]
struct StagedEdit {
    path: String,
    file_dev: u64,
    file_ino: u64,
    mode: u32,
    proposed_bytes: Vec<u8>,
}

pub struct ProjectWorkspaceExecutor {
    bound: BoundProjectDirectory,
    revision: String,
    staged: Mutex<HashMap<String, StagedEdit>>,
}

impl ProjectWorkspaceExecutor {
    pub fn new(bound: BoundProjectDirectory) -> Result<Self, RunError> {
        validate_id(&bound.workspace_id).map_err(|_| RunError::ToolArguments)?;
        if bound.project_name.is_empty()
            || bound.project_name.len() > 256
            || !bound.path.is_absolute()
        {
            return Err(RunError::ToolArguments);
        }
        let mut hasher = Sha256::new();
        hasher.update(bound.workspace_id.as_bytes());
        hasher.update(b"\0");
        hasher.update(bound.device.to_le_bytes());
        hasher.update(bound.inode.to_le_bytes());
        let digest = format!("{:x}", hasher.finalize());
        let revision = format!("proj-{}", &digest[..24]);
        validate_revision(&revision)?;
        Ok(Self {
            bound,
            revision,
            staged: Mutex::new(HashMap::new()),
        })
    }

    fn validate_path<'a>(&self, path: &'a str, allow_root: bool) -> Result<Vec<&'a str>, RunError> {
        if allow_root && path.is_empty() {
            return Ok(Vec::new());
        }
        if !safe_relative_path(path) {
            return Err(RunError::ToolArguments);
        }
        let parts: Vec<&str> = path.split('/').collect();
        if parts.iter().any(|seg| fs_safe::is_protected_segment(seg)) {
            return Err(RunError::ToolArguments);
        }
        Ok(parts)
    }

    fn build_edit_preview(
        &self,
        call: &ToolCall,
        revision: u32,
    ) -> Result<Result<(EditPreview, StagedEdit), ToolResult>, RunError> {
        let old_str = call
            .arguments
            .old_string
            .as_deref()
            .ok_or(RunError::ToolArguments)?;
        let new_str = call
            .arguments
            .new_string
            .as_deref()
            .ok_or(RunError::ToolArguments)?;
        let parts = self.validate_path(&call.arguments.path, false)?;
        let (_, file_dev, file_ino, mode, base_bytes) = match fs_safe::read_verified_file(
            &self.bound.path,
            self.bound.device,
            self.bound.inode,
            &parts,
            MAX_EDIT_FILE_BYTES,
        ) {
            Ok(data) => data,
            Err(RunError::ToolLimit) => {
                return Ok(Err(failed_result(
                    &call.call_id,
                    "Target file exceeds the 64 KiB edit limit; no changes were written.",
                )));
            }
            Err(RunError::ToolArguments) => return Err(RunError::ToolArguments),
            Err(_) => {
                return Ok(Err(failed_result(
                    &call.call_id,
                    "Target file could not be opened safely in the bound project.",
                )));
            }
        };
        let Ok(base_text) = std::str::from_utf8(&base_bytes) else {
            return Ok(Err(failed_result(
                &call.call_id,
                "Target file is not valid UTF-8 text; no changes were written.",
            )));
        };
        let mut matches = base_text.match_indices(old_str);
        if matches.next().is_none() {
            return Ok(Err(failed_result(
                &call.call_id,
                "old_string was not found in the file; no changes were written.",
            )));
        }
        if matches.next().is_some() {
            return Ok(Err(failed_result(
                &call.call_id,
                "old_string matched multiple locations in the file; provide more context.",
            )));
        }
        let proposed_text = base_text.replacen(old_str, new_str, 1);
        if proposed_text.len() > MAX_EDIT_FILE_BYTES {
            return Ok(Err(failed_result(
                &call.call_id,
                "Edited file would exceed the 64 KiB edit limit; no changes were written.",
            )));
        }
        let diff_out = match diff::unified_diff(&call.arguments.path, base_text, &proposed_text) {
            Ok(out) => out,
            Err(RunError::ToolLimit) => {
                return Ok(Err(failed_result(
                    &call.call_id,
                    "Generated diff exceeds the preview size limit; make a smaller edit.",
                )));
            }
            Err(err) => return Err(err),
        };
        let proposed_bytes = proposed_text.into_bytes();
        let base_sha256 = sha256_hex(&base_bytes);
        let proposed_sha256 = sha256_hex(&proposed_bytes);
        let approval_hash = self.compute_approval_hash(
            &call.arguments.path,
            file_dev,
            file_ino,
            &base_sha256,
            &proposed_sha256,
            &diff_out.diff,
        );
        let preview = EditPreview {
            workspace_id: self.bound.workspace_id.clone(),
            project_name: self.bound.project_name.clone(),
            path: call.arguments.path.clone(),
            base_sha256,
            proposed_sha256,
            approval_hash,
            revision,
            stale_notice: revision > 1,
            additions: diff_out.additions,
            deletions: diff_out.deletions,
            diff: diff_out.diff,
        };
        preview.validate()?;
        let staged = StagedEdit {
            path: call.arguments.path.clone(),
            file_dev,
            file_ino,
            mode,
            proposed_bytes,
        };
        Ok(Ok((preview, staged)))
    }

    fn compute_approval_hash(
        &self,
        path: &str,
        file_dev: u64,
        file_ino: u64,
        base_sha256: &str,
        proposed_sha256: &str,
        diff: &str,
    ) -> String {
        let mut h = Sha256::new();
        for part in [
            self.bound.workspace_id.as_bytes(),
            &self.bound.device.to_le_bytes(),
            &self.bound.inode.to_le_bytes(),
            path.as_bytes(),
            &file_dev.to_le_bytes(),
            &file_ino.to_le_bytes(),
            base_sha256.as_bytes(),
            proposed_sha256.as_bytes(),
            diff.as_bytes(),
        ] {
            h.update((part.len() as u64).to_le_bytes());
            h.update(part);
        }
        format!("{:x}", h.finalize())
    }
}

impl ToolExecutor for ProjectWorkspaceExecutor {
    fn workspace_revision(&self) -> &str {
        &self.revision
    }

    fn catalog(&self) -> Vec<ToolSpec> {
        vec![
            ToolSpec {
                name: ToolName::WorkspaceList,
                description: "List files in the bound project directory.".into(),
            },
            ToolSpec {
                name: ToolName::WorkspaceRead,
                description: "Read a UTF-8 text file in the bound project directory.".into(),
            },
            ToolSpec {
                name: ToolName::WorkspaceEdit,
                description: "Replace a unique text snippet in a bound project file after user confirmation of the diff.".into(),
            },
        ]
    }

    fn execute(&self, call: &ToolCall, cancelled: &AtomicBool) -> Result<ToolResult, RunError> {
        call.validate()?;
        if cancelled.load(Ordering::Acquire) {
            return Err(RunError::ToolFailed);
        }
        let result = match call.name {
            ToolName::WorkspaceList => {
                let parts = self.validate_path(&call.arguments.path, true)?;
                match fs_safe::list_directory(
                    &self.bound.path,
                    self.bound.device,
                    self.bound.inode,
                    &call.arguments.path,
                    &parts,
                    MAX_TOOL_RESULT_BYTES,
                ) {
                    Ok(content) => ToolResult {
                        call_id: call.call_id.clone(),
                        outcome: ToolOutcome::Succeeded,
                        content,
                    },
                    Err(RunError::ToolArguments) => return Err(RunError::ToolArguments),
                    Err(_) => failed_result(&call.call_id, "Unable to list project directory."),
                }
            }
            ToolName::WorkspaceRead => {
                let parts = self.validate_path(&call.arguments.path, false)?;
                match fs_safe::read_verified_file(
                    &self.bound.path,
                    self.bound.device,
                    self.bound.inode,
                    &parts,
                    MAX_TOOL_RESULT_BYTES,
                ) {
                    Ok((_, _, _, _, bytes)) => match String::from_utf8(bytes) {
                        Ok(content) => ToolResult {
                            call_id: call.call_id.clone(),
                            outcome: ToolOutcome::Succeeded,
                            content,
                        },
                        Err(_) => failed_result(&call.call_id, "File is not valid UTF-8 text."),
                    },
                    Err(RunError::ToolLimit) => {
                        failed_result(&call.call_id, "File exceeds the 4 KiB read limit.")
                    }
                    Err(RunError::ToolArguments) => return Err(RunError::ToolArguments),
                    Err(_) => failed_result(&call.call_id, "Unable to read project file."),
                }
            }
            ToolName::WorkspaceEdit => return Err(RunError::ToolFailed),
        };
        result.validate()?;
        Ok(result)
    }

    fn prepare(&self, call: &ToolCall, revision: u32) -> Result<ToolPrepared, RunError> {
        call.validate()?;
        if call.name != ToolName::WorkspaceEdit {
            return Ok(ToolPrepared::Ready);
        }
        match self.build_edit_preview(call, revision)? {
            Ok((preview, staged)) => {
                let mut guard = self.staged.lock().map_err(|_| RunError::ToolFailed)?;
                if guard.len() >= 16 {
                    guard.clear();
                }
                guard.insert(preview.approval_hash.clone(), staged);
                Ok(ToolPrepared::EditPreview(preview))
            }
            Err(rejected) => {
                rejected.validate()?;
                Ok(ToolPrepared::Rejected(rejected))
            }
        }
    }

    fn execute_checked(
        &self,
        call: &ToolCall,
        preview: Option<&EditPreview>,
        cancelled: &AtomicBool,
        on_commit_start: &mut dyn FnMut() -> Result<(), RunError>,
    ) -> Result<ToolExecOutcome, RunError> {
        if call.name != ToolName::WorkspaceEdit {
            on_commit_start()?;
            return Ok(ToolExecOutcome::Finished(self.execute(call, cancelled)?));
        }
        call.validate()?;
        if cancelled.load(Ordering::Acquire) {
            return Err(RunError::ToolFailed);
        }
        let preview = preview.ok_or(RunError::ToolFailed)?;
        preview.validate()?;
        if preview.path != call.arguments.path || preview.workspace_id != self.bound.workspace_id {
            return Err(RunError::ToolFailed);
        }
        let staged = {
            let mut guard = self.staged.lock().map_err(|_| RunError::ToolFailed)?;
            guard
                .remove(&preview.approval_hash)
                .ok_or(RunError::ToolFailed)?
        };
        if staged.path != preview.path {
            return Err(RunError::ToolFailed);
        }

        let parts = self.validate_path(&preview.path, false)?;
        let (parent, cur_dev, cur_ino, _, cur_bytes) = match fs_safe::read_verified_file(
            &self.bound.path,
            self.bound.device,
            self.bound.inode,
            &parts,
            MAX_EDIT_FILE_BYTES,
        ) {
            Ok(data) => data,
            Err(_) => {
                return Ok(ToolExecOutcome::Finished(failed_result(
                    &call.call_id,
                    "File changed or became unavailable before confirmation; no changes were written.",
                )));
            }
        };
        let cur_sha = sha256_hex(&cur_bytes);
        if cur_sha != preview.base_sha256
            || cur_dev != staged.file_dev
            || cur_ino != staged.file_ino
        {
            if preview.revision >= MAX_EDIT_REVISIONS {
                return Ok(ToolExecOutcome::Finished(failed_result(
                    &call.call_id,
                    "File kept changing before confirmation; no changes were written.",
                )));
            }
            return match self.prepare(call, preview.revision + 1)? {
                ToolPrepared::EditPreview(next) => Ok(ToolExecOutcome::NeedsReapproval(next)),
                ToolPrepared::Rejected(_) | ToolPrepared::Ready => {
                    Ok(ToolExecOutcome::Finished(failed_result(
                        &call.call_id,
                        "File changed before confirmation and the edit no longer applies; no changes were written.",
                    )))
                }
            };
        }

        // 基线完全匹配后，先提交 ToolStarted，再在同一把生命周期锁下原子写入。
        on_commit_start()?;
        let leaf = *parts.last().ok_or(RunError::ToolArguments)?;
        let tmp_name = format!(
            ".tinker-edit-{}-{}",
            std::process::id(),
            TMP_SEQ.fetch_add(1, Ordering::Relaxed)
        );
        fs_safe::atomic_replace_file(
            &parent,
            leaf,
            &tmp_name,
            staged.file_dev,
            staged.file_ino,
            staged.mode,
            &staged.proposed_bytes,
        )?;
        let result = ToolResult {
            call_id: call.call_id.clone(),
            outcome: ToolOutcome::Succeeded,
            content: format!(
                "Updated {} (+{} -{}, sha256:{})",
                preview.path,
                preview.additions,
                preview.deletions,
                &preview.proposed_sha256[..12]
            ),
        };
        result.validate()?;
        Ok(ToolExecOutcome::Finished(result))
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn failed_result(call_id: &str, message: &str) -> ToolResult {
    ToolResult {
        call_id: call_id.to_owned(),
        outcome: ToolOutcome::Failed,
        content: message.to_owned(),
    }
}

#[cfg(test)]
mod tests;
