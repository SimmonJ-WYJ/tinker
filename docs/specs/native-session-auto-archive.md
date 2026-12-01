# Native session auto-archive

Status: implementation. Base: PR #55. Domain: session metadata and general settings.

## Workflow

Enable an archive interval in the existing General settings. On the next eligible sweep the native host archives inactive, unpinned conversations older than that interval. The existing Archived settings page can restore them. An unset or disabled policy does nothing. Opening an old preview profile alone must not activate its historical default of seven days.

## Acceptance

- Preserve conversation history, project membership and the displayed activity date on automatic archive. Use the existing v1 journal record. Its monotonic metadata clock advances exactly one millisecond from the previous timestamp. Protect pinned, already archived, running or queued work.
- Use the established native actor and runtime storage boundaries. No directory scan outside the native profile, content export, model calls or new user-facing entry points.
- Cover the cutoff boundary, a disabled policy, old settings, two projects, an idempotent repeat, settings changes, and reopen. Attempt an isolated native-window check with synthetic history.
- Electron remains the default. Returning to a previous preview retains each archived conversation and its manual restore action.

## Execution and compatibility

- The native sidebar requests the session list when opened, when its window regains focus and while open on its 24-hour timer. Saving an archive preference also refreshes the list. The Rust actor checks a changed policy immediately and otherwise sweeps at most once per UTC calendar day.
- The cutoff uses Unix milliseconds and a strict older-than comparison. The runtime serializes eligible journal writes with other session operations. A repeated sweep skips already archived rows. A partial write can be retried against the surviving journal.
- The policy applies to the native profile. Recent and Archived retain project filtering. Native image activity and draft state are considered alongside the text journal. Listing with an oversized renderer draft hint stays read-only.
- A new profile defaults to Disabled. A persisted seven-day default without a settings receipt is also Disabled. An explicit earlier choice can be recovered from its saved settings receipt. Disabling automatic archive preserves already archived conversations.
- Rollback: disable automatic archive in General, then use Archived to restore individual conversations. The older native preview can read the same v1 journal. Switching back to the default Electron client leaves the separate native profile available for a later return.

## Reproduce the macOS check

1. Build the isolated QA app with `bun apps/tinker-rust/scripts/build-channels-native-qa.ts`.
2. Run `python3 apps/tinker-rust/scripts/native-session-auto-archive-qa.py "/path/to/Tinker Channels Native QA.app"`.
3. The harness imports synthetic history, selects the policy through General, inspects Recent and Archived in two projects, fully exits, relaunches and restores one conversation. Its two loopback servers count requests. The backup directory comes from the isolated QA picker.

## Observed result on Apple Silicon

| Check | Evidence |
| --- | --- |
| Baseline | Before the change, a fresh native profile showed seven days. After explicitly selecting seven days, the 20-day-old conversation still appeared in Recent. |
| Enable | In the final native build, General showed Disabled. Selecting seven days made the 20-day-old conversation immediately visible in its project's Archived view. The 21-day-old pinned conversation and the one-day-old conversation stayed in Recent. |
| Project and content | The other project's Archived view did not show this conversation. Its messages and project ID were preserved. The previous timestamp advanced exactly 1 ms. All six synthetic source backup files retained their checksums. |
| Restart and restore | Process 83279 exited and 83506 reopened the same isolated profile. The seven-day policy and archived row returned. Unarchive restored the row to Recent and its original assistant message opened. |
| Network | The explicit control send yielded 2 GETs and 1 POST to the first mock. The second mock received none. Browsing, auto-archive, restart and manual restore added no requests to either mock. |
| Boundaries | Real settings and conversation views in the packaged WKWebView. The fixture supplied the backup directory. A deterministic clock covered the next-day check. No wall-clock 24-hour soak or real upstream requests. |

![Archived conversation in its project](assets/native-session-auto-archive/archived.png)
![Restored conversation after restarting the native app](assets/native-session-auto-archive/restored.png)

## Automated verification

- The final Bun suite passed 3,721 tests with four skipped. All six workspaces passed type checking.
- The final Rust suite with `formal-native-qa` passed 677 tests with three ignored. Rust formatting and Clippy with warnings denied passed.
- The Electron build, native Channels Preview build and native QA build completed on Apple Silicon.
