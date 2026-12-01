# Find and cite a passage across project documents in the native workbench

This document records the original single-line milestone. The current preview also supports [phrases across wrapped lines](native-wrapped-passages.md). Implemented in the opt-in native workbench. The default Electron client continues to use its existing entry point.

## User workflow

In Project documents, search the locally imported text, Markdown and text-layer PDF snapshots. Choose a matching line to preview its location. In the composer, explicitly attach the displayed selection and send it via the existing document workflow. Opening a search hit, browsing results or restarting the application must not contact a model. The original file may have moved or been deleted.

## Scope and invariants

- The Rust host authorizes a known project and the current renderer generation. A query cannot specify a disk path, fetch a URL, grant tools or add a message attachment.
- Search normalized text within one stored line at a time. Return bounded snippets, the managed document ID, the display filename, a one-based page for PDFs and one-based lines within that page. Empty physical pages count toward page numbers.
- Match literal text, including Chinese. Cap the UTF-8 query at 256 bytes and list at most 50 hits, distinguishing exactly 50 from a truncated result. Discard stale responses on changes of query, project or panel lifetime.
- Search has no index or data migration. It reads already validated snapshots and uses the ordinary read command to display a hit. Project export/restore keeps the original semantic anchors. Existing plain-text snapshots and portable archives remain readable.
- PDF retention continues to cover the extracted text and page boundaries. Neither PDF bytes nor source paths are needed. Only the explicitly cited excerpt goes through the normal send operation.

## Delivery and rollback

Integrate store search, the existing Tauri window/actor guards and the native-only project document panel. Exercise store and IPC envelopes, renderer interaction, and the packaged macOS application with synthetic documents and an observed loopback model. Return to the earlier native build or the default Electron client as needed. Search itself has no persisted state to remove.

## Acceptance and reproduction

1. In the native workbench, open a project and choose **Project documents**. Import a TXT, Markdown, or text-layer PDF and search for a word in more than one document. Search matches within individual lines and returns one result per matching line. Multi-line phrases, OCR and semantic search are outside this command.
2. Open a hit. The preview places keyboard focus on its page and line label. The user can inspect nearby lines with the existing range controls. Opening the same panel from the composer adds the option to cite a selection. Closing the panel without attaching leaves the composer unchanged.
3. After an explicit attach and send, quit and reopen the native preview. The sent citation opens the original stored page and lines even after the original file has moved. Searching a different project with a same-named PDF must never return the first project's passage.
4. For automated window acceptance on macOS, build with `bun apps/tinker-rust/scripts/build-channels-native-qa.ts`. Pass the resulting app's `Contents/MacOS/tinker-channels-native-qa` executable to `python3 apps/tinker-rust/scripts/native-project-document-search-qa.py`. The harness uses a fresh synthetic profile and records requests to its two loopback listeners. File import uses the QA fixture selector. The application under test handles the document panel, search, preview, cite, send, quit and reopen.

No new file type, on-disk field, background scanner, credential or provider dependency is required. The existing quota of 64 documents and 4 MiB of extracted text per project bounds each search. A project can be restored in an empty preview data root using the existing portable backup, then searched again. Switching back to Electron leaves native data in its own profile.

## Results on Apple Silicon

| Check | Observed result |
| --- | --- |
| Packaged WKWebView, synthetic projects | One query in the first project matched Markdown line 2, TXT line 3 and PDF page 2 line 2. Each hit opened the matching stored line. A second project with a different PDF of the same name returned only its own passage. |
| Attachment boundary | Opening a result and closing the composer panel did not attach anything. The tester chose the ordinary conversation mode and explicitly attached and sent one PDF line. The receiving fixture verified the request body. |
| Requests and restart | The two mock channels recorded two model-discovery GETs on A and none on B. Generation POSTs on A/B were 0/0 while browsing, 1/0 after send and 1/0 after restart. All original inputs had moved before the new process started. PDF page 2 line 2 opened from the historical message, and Chinese search worked. |
| Test application | QA executable SHA-256 `148dd589975776c6446e8231eed1dbbef009a40e630da4b6cf00cab2d44475ba`. Both processes exited normally, PIDs 85201 and 85525. The fixture picker supplied the test files. This run exercised the actual window and local mock, without an external provider or a physical file panel. |
| Rust | `cargo fmt --all -- --check`, Clippy with warnings denied, and `cargo test --locked --offline --features formal-native-qa -- --test-threads=1` passed. 658 tests passed, 3 ignored. |
| TypeScript and builds | Repository typecheck and Bun tests passed (3,711 passed, 4 skipped). The focused renderer/bridge suite passed 38 tests. The Electron build and both native channel bundle builds succeeded. |
| Review regression | Editing the query while Rust still held the search slot could cause a second submission to fail. The panel now discards stale results and only enables resubmission after completion. Tests cover repeated Enter and retry after a different panel occupied the slot. |

![Native project documents showing three imported documents with matching lines and the physical PDF page](assets/native-project-document-search/results.png)
