use super::*;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::atomic::AtomicBool;
use tempfile_helper::TempDir;

mod tempfile_helper {
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQ: AtomicU64 = AtomicU64::new(0);
    pub struct TempDir(PathBuf);
    impl TempDir {
        pub fn new(prefix: &str) -> Self {
            let root = std::env::temp_dir().canonicalize().unwrap().join(format!(
                "{prefix}-{}-{}",
                std::process::id(),
                SEQ.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir_all(&root).unwrap();
            Self(root)
        }
        pub fn path(&self) -> &Path {
            &self.0
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
}

fn bound_for(id: &str, name: &str, dir: &Path) -> BoundProjectDirectory {
    let (device, inode) = directory_dev_ino(dir).unwrap();
    BoundProjectDirectory {
        workspace_id: id.into(),
        project_name: name.into(),
        path: dir.to_path_buf(),
        device,
        inode,
    }
}

fn edit_call(call_id: &str, path: &str, old: &str, new: &str) -> ToolCall {
    ToolCall {
        round: 1,
        call_id: call_id.into(),
        name: ToolName::WorkspaceEdit,
        arguments: ToolArguments {
            path: path.into(),
            old_string: Some(old.into()),
            new_string: Some(new.into()),
        },
    }
}

#[test]
fn two_projects_with_identical_filenames_edit_only_selected_project() {
    let tmp = TempDir::new("tinker-proj-edit-two");
    let dir_a = tmp.path().join("alpha");
    let dir_b = tmp.path().join("beta");
    fs::create_dir_all(&dir_a).unwrap();
    fs::create_dir_all(&dir_b).unwrap();
    fs::write(dir_a.join("notes.txt"), "project = alpha\nstatus = draft\n").unwrap();
    fs::write(dir_b.join("notes.txt"), "project = beta\nstatus = draft\n").unwrap();

    let exec_a = ProjectWorkspaceExecutor::new(bound_for("proj-a", "Alpha", &dir_a)).unwrap();
    let call = edit_call("c1", "notes.txt", "status = draft", "status = done");
    let ToolPrepared::EditPreview(preview) = exec_a.prepare(&call, 1).unwrap() else {
        panic!("expected preview");
    };
    assert_eq!(preview.project_name, "Alpha");
    assert_eq!(preview.path, "notes.txt");
    assert_eq!(preview.additions, 1);
    assert_eq!(preview.deletions, 1);
    assert!(preview.diff.contains("-status = draft\n+status = done\n"));
    assert!(!preview.stale_notice);

    let mut started = 0;
    let outcome = exec_a
        .execute_checked(&call, Some(&preview), &AtomicBool::new(false), &mut || {
            started += 1;
            Ok(())
        })
        .unwrap();
    assert_eq!(started, 1);
    assert!(matches!(
        outcome,
        ToolExecOutcome::Finished(ToolResult {
            outcome: ToolOutcome::Succeeded,
            ..
        })
    ));
    assert_eq!(
        fs::read_to_string(dir_a.join("notes.txt")).unwrap(),
        "project = alpha\nstatus = done\n"
    );
    assert_eq!(
        fs::read_to_string(dir_b.join("notes.txt")).unwrap(),
        "project = beta\nstatus = draft\n"
    );

    // 同一 approval_hash 不能重复提交执行。
    let replay =
        exec_a.execute_checked(&call, Some(&preview), &AtomicBool::new(false), &mut || {
            Ok(())
        });
    assert_eq!(replay.unwrap_err(), RunError::ToolFailed);
}

#[test]
fn external_change_before_confirmation_forces_reapproval_without_writing() {
    let tmp = TempDir::new("tinker-proj-edit-stale");
    let dir = tmp.path().join("alpha");
    fs::create_dir_all(&dir).unwrap();
    let file = dir.join("notes.txt");
    fs::write(&file, "line1\nstatus = draft\nline3 = keep\n").unwrap();
    fs::set_permissions(&file, fs::Permissions::from_mode(0o640)).unwrap();

    let exec = ProjectWorkspaceExecutor::new(bound_for("proj-a", "Alpha", &dir)).unwrap();
    let call = edit_call("c1", "notes.txt", "status = draft", "status = done");
    let ToolPrepared::EditPreview(p1) = exec.prepare(&call, 1).unwrap() else {
        panic!("expected preview 1");
    };

    // 确认前外部修改了非冲突行：不应写入，也不应提交 ToolStarted，而是返回 revision=2 新差异。
    fs::write(&file, "line1\nstatus = draft\nline3 = external-edit\n").unwrap();
    let mut started = 0;
    let outcome = exec
        .execute_checked(&call, Some(&p1), &AtomicBool::new(false), &mut || {
            started += 1;
            Ok(())
        })
        .unwrap();
    assert_eq!(started, 0);
    assert_eq!(
        fs::read_to_string(&file).unwrap(),
        "line1\nstatus = draft\nline3 = external-edit\n"
    );
    let ToolExecOutcome::NeedsReapproval(p2) = outcome else {
        panic!("expected NeedsReapproval");
    };
    assert_eq!(p2.revision, 2);
    assert!(p2.stale_notice);
    assert_ne!(p2.approval_hash, p1.approval_hash);
    assert!(p2.diff.contains(" line3 = external-edit\n"));

    // 确认 revision=2 后写入成功，且保留原外部修改与文件权限。
    let outcome2 = exec
        .execute_checked(&call, Some(&p2), &AtomicBool::new(false), &mut || {
            started += 1;
            Ok(())
        })
        .unwrap();
    assert_eq!(started, 1);
    assert!(matches!(
        outcome2,
        ToolExecOutcome::Finished(ToolResult {
            outcome: ToolOutcome::Succeeded,
            ..
        })
    ));
    assert_eq!(
        fs::read_to_string(&file).unwrap(),
        "line1\nstatus = done\nline3 = external-edit\n"
    );
    assert_eq!(
        fs::metadata(&file).unwrap().permissions().mode() & 0o777,
        0o640
    );
}

#[test]
fn external_conflicting_change_fails_without_writing() {
    let tmp = TempDir::new("tinker-proj-edit-conflict");
    let dir = tmp.path().join("alpha");
    fs::create_dir_all(&dir).unwrap();
    let file = dir.join("notes.txt");
    fs::write(&file, "status = draft\n").unwrap();

    let exec = ProjectWorkspaceExecutor::new(bound_for("proj-a", "Alpha", &dir)).unwrap();
    let call = edit_call("c1", "notes.txt", "status = draft", "status = done");
    let ToolPrepared::EditPreview(p1) = exec.prepare(&call, 1).unwrap() else {
        panic!("expected preview");
    };

    fs::write(&file, "status = already-changed-outside\n").unwrap();
    let mut started = 0;
    let outcome = exec
        .execute_checked(&call, Some(&p1), &AtomicBool::new(false), &mut || {
            started += 1;
            Ok(())
        })
        .unwrap();
    assert_eq!(started, 0);
    assert!(matches!(
        outcome,
        ToolExecOutcome::Finished(ToolResult {
            outcome: ToolOutcome::Failed,
            ..
        })
    ));
    assert_eq!(
        fs::read_to_string(&file).unwrap(),
        "status = already-changed-outside\n"
    );
}

#[test]
fn rejects_symlinks_hardlinks_traversal_and_protected_paths() {
    let tmp = TempDir::new("tinker-proj-edit-safety");
    let dir = tmp.path().join("alpha");
    let outside = tmp.path().join("outside.txt");
    fs::create_dir_all(dir.join(".git")).unwrap();
    fs::write(dir.join(".git/config"), "status = draft\n").unwrap();
    fs::write(&outside, "status = draft\n").unwrap();
    std::os::unix::fs::symlink(&outside, dir.join("link.txt")).unwrap();
    fs::write(dir.join("real.txt"), "status = draft\n").unwrap();
    fs::hard_link(dir.join("real.txt"), dir.join("hard.txt")).unwrap();

    let exec = ProjectWorkspaceExecutor::new(bound_for("proj-a", "Alpha", &dir)).unwrap();
    for bad in ["../outside.txt", "/etc/passwd", ".git/config", ".env"] {
        let mut call = edit_call("c1", "notes.txt", "a", "b");
        call.arguments.path = bad.into();
        assert!(exec.prepare(&call, 1).is_err(), "{bad}");
    }
    for blocked in ["link.txt", "hard.txt"] {
        let call = edit_call("c1", blocked, "status = draft", "status = done");
        assert!(matches!(
            exec.prepare(&call, 1).unwrap(),
            ToolPrepared::Rejected(ToolResult {
                outcome: ToolOutcome::Failed,
                ..
            })
        ));
    }
    assert_eq!(fs::read_to_string(&outside).unwrap(), "status = draft\n");
}

#[test]
fn supports_unicode_cjk_and_list_skips_protected_entries() {
    let tmp = TempDir::new("tinker-proj-edit-unicode");
    let dir = tmp.path().join("alpha");
    fs::create_dir_all(dir.join(".git")).unwrap();
    fs::create_dir_all(dir.join("sub")).unwrap();
    fs::write(dir.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
    fs::write(dir.join("notes.txt"), "第一行 café\n状态 = 草稿\n第三行\n").unwrap();

    let exec = ProjectWorkspaceExecutor::new(bound_for("proj-a", "Alpha", &dir)).unwrap();
    let list = exec
        .execute(
            &ToolCall {
                round: 0,
                call_id: "c0".into(),
                name: ToolName::WorkspaceList,
                arguments: ToolArguments::path_only(""),
            },
            &AtomicBool::new(false),
        )
        .unwrap();
    assert_eq!(list.content, "notes.txt\nsub/");

    let call = edit_call("c1", "notes.txt", "状态 = 草稿", "状态 = 已确认");
    let ToolPrepared::EditPreview(preview) = exec.prepare(&call, 1).unwrap() else {
        panic!("expected preview");
    };
    assert!(preview.diff.contains("-状态 = 草稿\n+状态 = 已确认\n"));
    let outcome = exec
        .execute_checked(&call, Some(&preview), &AtomicBool::new(false), &mut || {
            Ok(())
        })
        .unwrap();
    assert!(matches!(
        outcome,
        ToolExecOutcome::Finished(ToolResult {
            outcome: ToolOutcome::Succeeded,
            ..
        })
    ));
    assert_eq!(
        fs::read_to_string(dir.join("notes.txt")).unwrap(),
        "第一行 café\n状态 = 已确认\n第三行\n"
    );
}
