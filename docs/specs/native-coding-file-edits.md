# Stage 1: Project-Scoped Native Coding Text File Edits

- Status: Verified on macOS arm64 QA bundle (`feat/tauri-coding-file-edit`)
- Date: 2026-11-30
- Scope: Native Tauri workbench (`tinker-channels-preview` / `tinker-channels-native-qa`)
- Domain Language Source of Truth: `CONTEXT.md` (Projects, Bound Directory, Sessions, Tool Permissions)

## 1. Goal & Non-Goals

Enable Stage 1 project-scoped text file editing from the existing React **Coding** composer entry (`TaskModeSelector` -> `coding` + `ProjectSwitcher` `variant="composer"`):

- Users pick a persisted project with a bound host directory and request a text file change.
- Before modifying any file, the app computes and displays the target project name, relative file path, and full unified diff inside `PermissionBanner`.
- Confirmation is bound to the exact `(workspace, file dev/ino, baseline SHA-256, proposed SHA-256, unified diff)` via `approvalHash`.
- If the file changes externally on disk before confirmation, no write occurs; the executor re-reads and re-diffs up to revision 3 (`-r2`, `-r3`) with a stale-file warning and fresh `approvalHash`, or closes the tool round with an error if `old_string` no longer matches.
- Denying, cancelling (`Stop` / `Esc`), switching projects, or quitting/restarting never writes or replays unapproved edits; restarting restores completed tool history read-only with 0 new model HTTP requests.

### Non-Goals (Intentionally Excluded in Stage 1)

- No arbitrary shell/bash execution, arbitrary working directory `cwd`, MCP servers, or Skills execution in Tauri.
- No Anthropic tool-calling support in Stage 1 (`OpenaiChat` protocol only; Anthropic routes reject with `toolUnsupported`).
- No editing of real user `~/.asci/` profiles, real user API keys, or Electron's default desktop entry (`apps/electron/src/main/**`).

## 2. Architecture & Security Invariants

### 2.1 Bounded Project Workspace Executor

- Implemented in `apps/tinker-rust/src-tauri/src/project_workspace/{mod.rs,diff.rs,fs_safe.rs}`:
  - Exposes strictly 3 tools: `workspace_list`, `workspace_read`, and `workspace_edit`.
  - Validates project binding (`ProjectCatalog::bound_project_directory`) without mutating catalog state and rejects missing bindings or root overlap with `projectDirectoryUnavailable`.
  - Uses Unix directory-descriptor traversal (`openat` with `O_RDONLY | O_DIRECTORY | O_NOFOLLOW`, `fstatat(..., AT_SYMLINK_NOFOLLOW)`, `st_dev` + `st_ino` + `st_nlink == 1`) and rejects protected segments (`.git`, `.agents`, `.codex`, `.aws`, `.ssh`, `.env`, `.env.*`), traversal (`..`), symlinks, and hardlinks.
  - Enforces a 64 KiB UTF-8 file cap (`MAX_EDIT_FILE_BYTES`), a 6 KiB JSON-encoded unified diff cap (`MAX_EDIT_DIFF_BYTES`), and unique `old_string` occurrence matching before requesting permission.
  - Commits writes atomically via `openat(..., O_CREAT | O_EXCL | O_NOFOLLOW)` temporary file + `sync_all` + `fstatat` identity verification + `renameat` + parent `fsync` inside the serialized tool lifecycle lock only after committing `ToolStarted`.

### 2.2 Approval-Hash Binding & External-Edit Reconfirmation

- `ToolExecutor::prepare` stages an `EditPreview` with `base_sha256`, `proposed_sha256`, `approval_hash`, `revision`, and `stale_notice`.
- `tool_execution::respond_permission`, `tool_journal::apply`, and `formal_agent::permissions` require `approvalHash` to match the active pending `EditPreview` before `PermissionDecision::Granted` can settle (`permissionConflict` on mismatch).
- `ToolExecutor::execute_checked` re-opens and hashes the target file under the directory descriptor before emitting `ToolStarted`. On baseline/inode/device mismatch:
  - If `revision < MAX_EDIT_REVISIONS` (3) and `old_string` still uniquely matches, emits `ToolExecOutcome::NeedsReapproval(next_preview)` using `permission_id_for(run_id, round, revision + 1)` (`-r2`, `-r3`) with `staleNotice: true` and a new `approvalHash`.
  - Otherwise settles cleanly with `ToolOutcome::Failed` and zero writes.

### 2.3 Host Runtime & Renderer Projection

- `DesktopRuntime::send_coding_tools` (`desktop_runtime/coding.rs`) persists `task_mode: Some("coding")` on the binding, prevents automatic replay in `send_inner` / `resolve_text_retry`, and keeps `retryOfRequestId` disabled for coding turns.
- `formal_agent/{actor.rs,credentialed.rs,channels.rs,permissions.rs,tool_projection.rs}` advertises `nativeProjectCoding`, restricts `taskMode === "coding"` to `OpenaiChat` text models with bound projects, registers `-r2`/`-r3` permission IDs, and projects `fileDiff` previews and `workspace_edit`/`workspace_read` SDK messages.
- `apps/electron/src/renderer/` renders `fileDiff` previews in `PermissionBanner.tsx` (passing `approvalHash` only on `allow` and using `bg-code-container-bg text-code-container-fg` semantic diff tokens), keeps `ProjectSwitcher variant="composer"` scoped to `projectOrigin` entries when `nativeProjects` is active, hides `PermissionModeSelector` and `ContextUsageBadge` under `nativeProjectCoding`, and renders completed `EditResultRenderer` paths read-only.

## 3. Verification & Real macOS QA Acceptance

- Host integration suite (`coding_host_tests` in `apps/tinker-rust/src-tauri/src/coding_host_tests.rs`):
  - Two temp bound projects (`Project Alpha`, `Project Beta`) both containing `notes.txt` with an owned loopback OpenAI server.
  - Verifies wrong `approvalHash` rejection (`permissionConflict`), single isolated write to `Project Alpha`, external-modification `-r2` reconfirmation preserving external lines, broken-match clean failure without write, deny/stop/restart non-execution + zero HTTP replay, and guardrails (`projectDirectoryUnavailable`, `toolUnsupported`, traversal rejection, `requestConflict` on coding retry).
- Real packaged macOS QA (`apps/tinker-rust/scripts/native-coding-edit-qa.py` against `Tinker Channels Native QA.app` with owned mock `OwnedQa`):
  - Exercised two temp bound folders (`qa-project-folder-a/notes.txt`, `qa-project-folder-b/notes.txt`), OpenAI mock `owned-text` (`QA_SECRET_ONE`), `diff-preview`, `-r2` external edit `stale-reconfirm`, `deny`, `stop` cancel, project switch + quit (`pid 10974` -> `pid 11276`), and read-only reopened history.
  - Observed HTTP POST count remained `8 -> 8` across restart and reopen (`qa-observations.json`), with unchanged SHA-256 digests on untouched/cancelled/reopened files.

![Diff preview before confirmation](./assets/native-coding-file-edits/diff-preview.png)

![Stale reconfirmation after external edit](./assets/native-coding-file-edits/stale-reconfirm.png)

![Read-only reopened coding history](./assets/native-coding-file-edits/reopened-history.png)

## 4. Untested & Out-of-Scope Boundaries

- Non-macOS targets (Windows and Linux native Tauri builds and non-Unix FD locking).
- Real external OpenAI-compatible provider endpoints, real user Keychain credentials, and real user `~/.asci/` migration profiles.
- Notarized Developer ID signing and distribution.
- Multi-file batches, new file creation/deletion, git/shell tool exposure, and MCP/Skills inside the Tauri workbench.
