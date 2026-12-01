# Export one native conversation as readable Markdown

Status: implementation on the merged #54 baseline. Domain: session, visible message, citation, native save panel.

## User workflow

Choose **Export as Markdown** in the selected conversation tab’s existing menu, choose a new .md file, then open the transcript in a text editor. The command takes the selected tab’s session ID. Switching from a different conversation must export only the chosen one. The Markdown is a readable handoff. The separate portable project backup remains the recovery format.

## Boundaries and acceptance

- Only the native host reads the selected stored messages. The renderer supplies a session ID. AppKit supplies the output destination. Cancel writes nothing. A pre-existing destination must not be overwritten.
- Include visible user and assistant text in chronological order and source labels where available. Omit provider configuration, raw tool activity, hidden reasoning, linked files and image bytes. User-authored text is retained verbatim, including any information the user chose to type.
- Reject unavailable, active, empty or oversized exports without leaving a partially published file. Recheck host/window validity before committing to the selected directory. Keep transcript formatting deterministic across reopening.
- Exercise the actual native session menu, isolated synthetic sessions and a loopback model. Verify session identity, omission of unselected information, cancel, file contents and no extra requests. Keep Electron default entry points, data and the installed app intact.

## Format and compatibility

- UTF-8, at most 2 MiB per exported file. Role headings separate messages. System-generated citation labels identify the source by filename and page or line range. The transcript quotes visible message bodies as literal Markdown blocks so text such as HTML does not become active markup.
- Use a fresh filename. Saving to the native profile or replacing an existing file is rejected. A stale or removed session cannot finalize a staged export. Hidden or non-text material is omitted, with a short placeholder where applicable.
- This adds one optional host capability. There is no stored-data migration. Returning to the previous preview removes the menu action. Existing exported Markdown files can still be opened independently.

## Reproduce the native-window check

1. From the repository root run `bun apps/tinker-rust/scripts/build-channels-native-qa.ts`.
2. Pass the resulting independent QA application to `python3 apps/tinker-rust/scripts/native-session-transcript-qa.py "/path/to/Tinker Channels Native QA.app"`.
3. The harness uses two same-title synthetic conversations, an isolated project, a generated PDF and a local mock. It exercises the tab menu, the cancel and collision paths, and a full application exit and relaunch. The QA build supplies the file-picker result. The ordinary preview uses the native macOS save sheet.

## Recorded macOS result

| Check | Observation |
| --- | --- |
| Product entry point | The selected tab's menu exported the intended conversation among two with the same title. The other conversation's text and the unselected PDF content were absent. |
| Output | 221 bytes of UTF-8 Markdown, including the selected question, assistant reply and the citation `qa-project-pages.pdf (page 2, lines 2–2)`. |
| Relaunch | After a full exit, the process changed from 25415 to 25723. Both files had SHA-256 `133bd119515ba00309b298eb094a0c34cd2bce5e76b7f26b82762b4b0bc4bbad`. |
| Local requests | After the two explicit fixture sends the first mock had 2 GET and 2 POST requests. The second had zero. The counters were identical after browsing, exporting and relaunching. |
| Cancel and collision | Cancelling restored the menu action without a file or success notice. A pre-existing destination retained its original bytes. |
| Verification boundary | The packaged native window, React menu, Rust host and filesystem were exercised. The harness used fixed QA save/cancel selections. Manual use of this action’s AppKit save sheet was not exercised. |

![Conversation menu and the source citation in the isolated native QA window](assets/native-session-transcript/menu.png)

## Automated checks

- Rust formal native QA suite: 670 passed and 3 ignored. Formatting and Clippy with warnings denied passed.
- Bun workspace suite: 3,716 passed and 4 skipped across 446 test files. Two existing packaging/runtime timing tests timed out in the first concurrent run. The final full run used a fresh temporary directory and passed.
- All six workspace type checks, the default Electron build and both the ordinary and QA macOS Tauri preview builds passed. No installed client was used.
