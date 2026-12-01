# Search and cite passages across stored line breaks

Status: implemented in the native preview. Base: merged native project search (#53). Domain: managed project documents, physical PDF pages, one-based line ranges.

## Behavior

- A phrase typed with a space can match text wrapped across consecutive lines within one paragraph of one stored page. Single-line literal search, project isolation and one result per starting line remain compatible.
- A hit identifies the original inclusive line range. The preview and explicit citation use the ordinary document reader, retaining the original line breaks. Browsing and recovering a source make no inference request.
- Pasting a multi-line phrase into the search field inserts spaces at the copied line breaks. The user can edit it before searching.
- Exclude matches across blank lines, pages, documents or projects, and skip ranges exceeding the existing citation limits. No full-text index, background scan or storage format change.

## Verification

Use synthetic TXT/Markdown and PDFs and the isolated native QA host. Inspect an actual two-line model payload and the historical source after a process restart. The existing portable text representation and Electron default remain unchanged. To roll back, run the previous preview build. The stored ranges continue to use its existing citation format.

## Observed in the packaged macOS window

| Scenario | Evidence |
| --- | --- |
| Base and candidate | On the #53 QA build, the query `copper latch before closing` returned zero results. On the candidate, it found page 2, lines 3–4 in the Cedar project's PDF. The same-named PDF in the Birch project split those words across pages and returned zero. |
| Preview and send | The panel displayed both original numbered lines. After explicit attach and send, the local provider verified the exact user message, document name, page, line numbers and two-line excerpt including its original newline. |
| Offline recovery | The first process exited normally (PID 96335). All synthetic originals were moved. In the new process (PID 96886), both project searches reproduced their results and the saved message opened page 2, lines 3–4. |
| Observed network | The two fixtures recorded discovery GETs of 2/0. Inference POSTs were 0/0 during browsing, 1/0 after send and still 1/0 after reopening. No external provider was used. |
| Reproduce | Run `bun apps/tinker-rust/scripts/build-channels-native-qa.ts`, then pass the resulting QA bundle's executable to `python3 apps/tinker-rust/scripts/native-project-document-search-qa.py`. The verified executable's SHA-256 was `6c1f14c9872549f420fa720922ba4c1bb5322919f29392eda33dfb8f4873d2a2`. |
| Limits | The window harness used the QA fixture file picker and typed a spaced query. Component coverage checked multiline paste, replacement of selected text and caret position. OCR, dehyphenation and semantic matches are outside this feature. |

![Native search result with page and line range above the original two-line preview](assets/native-wrapped-passages/preview.png)
