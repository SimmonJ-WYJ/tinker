//! 在已验证的不可变项目快照内按行查找，不获取文件系统或模型权限。
use super::{
    export_portable, DesktopError, DocumentSearchHit, DocumentSearchResult, DocumentSummary,
    Result, TrustedRoot, MAX_EXCERPT_BYTES, MAX_EXCERPT_LINES, MAX_SEARCH_QUERY_BYTES,
};

const MAX_HITS: usize = 50;
const SNIPPET_CHARS: usize = 160;
const LEADING_CONTEXT: usize = 40;

pub fn search(root: &TrustedRoot, workspace: &str, query: &str) -> Result<DocumentSearchResult> {
    if query.len() > MAX_SEARCH_QUERY_BYTES {
        return Err(DesktopError("invalidParams"));
    }
    let query = lowercase(query.trim());
    let mut result = DocumentSearchResult::default();
    if query.is_empty() {
        return Ok(result);
    }

    let mut documents = export_portable(root, workspace)?;
    documents.sort_by(|a, b| {
        (&a.document.filename, &a.document.document_id)
            .cmp(&(&b.document.filename, &b.document.document_id))
    });
    for snapshot in documents {
        let doc = snapshot.document;
        let mut lines = snapshot.text.lines();
        let pages = doc
            .page_line_counts
            .as_deref()
            .unwrap_or_else(|| std::slice::from_ref(&doc.line_count));
        for (index, &count) in pages.iter().enumerate() {
            let page = doc.page_line_counts.as_ref().map(|_| index + 1);
            let page_lines: Vec<_> = lines.by_ref().take(count).collect();
            let mut first_line = 1;
            for paragraph in page_lines.split(|line| line.trim().is_empty()) {
                if !paragraph.is_empty() {
                    collect_paragraph_hits(paragraph, first_line, &doc, page, &query, &mut result);
                    if result.truncated {
                        return Ok(result);
                    }
                }
                first_line += paragraph.len() + 1;
            }
        }
    }
    Ok(result)
}

fn collect_paragraph_hits(
    lines: &[&str],
    first_line: usize,
    doc: &DocumentSummary,
    page: Option<usize>,
    query: &str,
    result: &mut DocumentSearchResult,
) {
    // 按段折叠一次，记录每行在匹配文本中的起点；原文仍用于打开与引用。
    let mut folded = String::new();
    let mut starts = Vec::with_capacity(lines.len());
    for line in lines {
        if !folded.is_empty() {
            folded.push(' ');
        }
        starts.push(folded.len());
        folded.extend(line.trim().chars().flat_map(char::to_lowercase));
    }

    let mut cursor = 0;
    while let Some(relative) = folded[cursor..].find(query) {
        let offset = cursor + relative;
        let start = starts.partition_point(|&pos| pos <= offset) - 1;
        let end = starts.partition_point(|&pos| pos < offset + query.len()) - 1;
        let span = &lines[start..=end];
        if span.len() <= MAX_EXCERPT_LINES
            && span.iter().map(|line| line.len()).sum::<usize>() + span.len() - 1
                <= MAX_EXCERPT_BYTES
        {
            if result.hits.len() == MAX_HITS {
                result.truncated = true;
                return;
            }
            let match_offset = offset - starts[start];
            let preview = if start == end {
                let line = lines[start];
                snippet(line, line.len() - line.trim_start().len() + match_offset)
            } else {
                let joined = span
                    .iter()
                    .map(|line| line.trim())
                    .collect::<Vec<_>>()
                    .join(" ");
                snippet(&joined, match_offset)
            };
            result.hits.push(DocumentSearchHit {
                document_id: doc.document_id.clone(),
                filename: doc.filename.clone(),
                page,
                start_line: first_line + start,
                end_line: first_line + end,
                snippet: preview,
            });
        }
        // 每个起始行只返回一次，但后续行可独立匹配同一段中的重叠短语。
        let Some(&next_line) = starts.get(start + 1) else {
            break;
        };
        cursor = next_line;
    }
}

fn lowercase(text: &str) -> String {
    text.chars().flat_map(char::to_lowercase).collect()
}

fn snippet(line: &str, mut offset: usize) -> String {
    // 匹配偏移属于小写副本。例如 İ 会展开为两个字符，截取时需回到原文边界。
    let start_of_match = line
        .char_indices()
        .find_map(|(position, c)| {
            let width: usize = c.to_lowercase().map(char::len_utf8).sum();
            if offset < width {
                Some(position)
            } else {
                offset -= width;
                None
            }
        })
        .unwrap_or(line.len());
    let start = line[..start_of_match]
        .char_indices()
        .rev()
        .nth(LEADING_CONTEXT - 1)
        .map_or(0, |(index, _)| index);
    let rest = &line[start..];
    let end = rest
        .char_indices()
        .nth(SNIPPET_CHARS)
        .map_or(rest.len(), |(index, _)| index);
    let prefix = if start == 0 { "" } else { "…" };
    let suffix = if end == rest.len() { "" } else { "…" };
    format!("{prefix}{}{suffix}", &rest[..end])
}
