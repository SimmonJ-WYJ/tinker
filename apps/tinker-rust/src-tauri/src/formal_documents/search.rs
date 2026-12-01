//! 在已验证的不可变项目快照内按行查找，不获取文件系统或模型权限。
use super::{
    export_portable, DesktopError, DocumentSearchHit, DocumentSearchResult, Result, TrustedRoot,
    MAX_SEARCH_QUERY_BYTES,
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
            for (line_number, line) in lines.by_ref().take(count).enumerate() {
                let Some(offset) = lowercase(line).find(&query) else {
                    continue;
                };
                if result.hits.len() == MAX_HITS {
                    result.truncated = true;
                    return Ok(result);
                }
                result.hits.push(DocumentSearchHit {
                    document_id: doc.document_id.clone(),
                    filename: doc.filename.clone(),
                    page: doc.page_line_counts.as_ref().map(|_| index + 1),
                    start_line: line_number + 1,
                    end_line: line_number + 1,
                    snippet: snippet(line, offset),
                });
            }
        }
    }
    Ok(result)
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
