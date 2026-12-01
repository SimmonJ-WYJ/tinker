# Native history search with unreadable conversations

## Behavior

- Use the existing global Search dialog. Continue searching other conversations when a single conversation's history cannot be read. Keep the original records untouched and do not issue model requests.
- Display available matches with their existing navigation targets. Tell the user when the search could not cover all conversations, including when there are no matches among the readable histories.
- Preserve the original array reply for Electron and older native clients. Native replies can include an additional count of skipped conversations. Keep closing, cancellation, invalid commands and global failures distinct from a partial result.
- Keep bounded scanning, a single active query, project identity and existing session visibility. Switching back to Electron requires no data conversion.

## Verification

- Exercise mixed readable and unreadable synthetic sessions, a query with no hits, and the normal all-readable case. Check stale responses, navigation and the full-failure path through the existing search UI.

## Compatibility and limits

- Electron keeps its existing array-based preload method. The native dialog can read additional search metadata from the same host response. An older host that omits the count keeps its prior behavior.
- The native dialog keeps the title action and the message action when both match. The title opens the conversation. The message result goes to the matching message.
- Search returns at most one message match per conversation and 30 matching conversations. The notice counts conversations with read failures encountered during this query. It is not an integrity check on every file in the profile.
- Roll back by using the previous preview or switching to the default Electron app. This change adds no settings, journal entries or data migration.

## Reproduce the desktop check

1. Build the isolated application with `bun apps/tinker-rust/scripts/build-channels-native-qa.ts`.
2. Run `python3 apps/tinker-rust/scripts/native-partial-history-search-qa.py "/path/to/Tinker Channels Native QA.app"`.
3. The harness imports a synthetic Electron backup, follows a message result, shuts down the process, damages one imported copy and starts a new process. It checks English and Chinese warnings, the partial no-match state, clearing the query, message focus, source checksums and both mock providers' request counters.
4. The backup picker supplies a fixture path. The search goes through the packaged React dialog, native IPC and Rust actor. When the window cannot paint in the foreground, the harness records the live dialog state separately from screenshots.

## Failure boundaries

- Session-local failures include a quarantined Electron import, invalid image metadata, an unreadable run format and a history page above its limit. Missing shared storage, invalid paths, cancellation and expired searches keep their command-level failure behavior.
- An already-open runtime does not recreate a missing run-store directory during a search. Existing run-store initialization at startup is unchanged. Damage severe enough to prevent opening a profile is outside the search workflow.

## macOS acceptance on the final build

| Check | Observed result |
| --- | --- |
| Real application restart | The QA app fully exited at PID 39030 and reopened at PID 39321 with the same isolated profile. The executable SHA-256 was `5687e3b21413c7076c8d2b10aa10bb43f8096813e3e03a273e10f89f64ed4ba6`. |
| Healthy and damaged histories | Search for “alpine larch colour” returned the original message in Alpine notebooks. After another conversation's imported history was damaged, the same hit still opened and received keyboard focus. One conversation was reported as unreadable in both languages. |
| No hits and clearing | A query absent from readable histories explained the partial result. Clearing the input cleared both results and warning. |
| Persistence and network | All six source backup files kept their hashes. The damaged imported copy kept its hash and modification time. Two local mocks received 2 GETs and 1 POST in total from the explicit setup actions. Search and restart added zero requests. |
| UI scope | The native QA harness drove the existing foreground window controls and checked the real Rust response. Both localized dialogs were visible in the active key window, and the warning passed the hit test. |

![English partial search in the foreground native window](assets/native-partial-history-search/search-en.png)

![Chinese partial search in the foreground native window](assets/native-partial-history-search/search-zh.png)

## Final automated checks

- Workspace suite: 3,723 Bun tests passed, four skipped. All six workspace type checks and the Electron build passed.
- Rust: 681 passed, three ignored under `cargo test --locked --offline --features formal-native-qa -- --test-threads=1`. Rustfmt and Clippy with warnings denied passed. Both native macOS builds completed.
- Some FormalHost timing tests exceeded their deadlines when run alongside competing builds. All 32 FormalHost cases passed in the final serialized suite with their existing time limits.
