//! 确定性行级 unified diff 生成器；超出字节上限时拒绝而不是截断。
use crate::{run_types::RunError, tool_types::MAX_EDIT_DIFF_BYTES};

#[derive(Debug, PartialEq, Eq)]
pub struct DiffOutput {
    pub diff: String,
    pub additions: u32,
    pub deletions: u32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Op<'a> {
    Keep(&'a str),
    Del(&'a str),
    Add(&'a str),
}

fn split_lines(text: &str) -> Vec<&str> {
    if text.is_empty() {
        return Vec::new();
    }
    let trimmed = text.strip_suffix('\n').unwrap_or(text);
    trimmed.split('\n').collect()
}

fn lcs_ops<'a>(old: &[&'a str], new: &[&'a str]) -> Vec<Op<'a>> {
    let prefix = old
        .iter()
        .zip(new.iter())
        .take_while(|(a, b)| a == b)
        .count();
    let old_rest = &old[prefix..];
    let new_rest = &new[prefix..];
    let suffix = old_rest
        .iter()
        .rev()
        .zip(new_rest.iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    let old_mid = &old_rest[..old_rest.len() - suffix];
    let new_mid = &new_rest[..new_rest.len() - suffix];

    let mut ops = Vec::with_capacity(old.len() + new.len());
    for &line in &old[..prefix] {
        ops.push(Op::Keep(line));
    }

    let m = old_mid.len();
    let n = new_mid.len();
    if m.saturating_mul(n) > 250_000 {
        for &line in old_mid {
            ops.push(Op::Del(line));
        }
        for &line in new_mid {
            ops.push(Op::Add(line));
        }
    } else {
        let mut dp = vec![0u32; (m + 1) * (n + 1)];
        let stride = n + 1;
        for i in (0..m).rev() {
            for j in (0..n).rev() {
                dp[i * stride + j] = if old_mid[i] == new_mid[j] {
                    dp[(i + 1) * stride + (j + 1)] + 1
                } else {
                    dp[(i + 1) * stride + j].max(dp[i * stride + (j + 1)])
                };
            }
        }
        let (mut i, mut j) = (0, 0);
        while i < m && j < n {
            if old_mid[i] == new_mid[j] {
                ops.push(Op::Keep(old_mid[i]));
                i += 1;
                j += 1;
            } else if dp[(i + 1) * stride + j] >= dp[i * stride + (j + 1)] {
                ops.push(Op::Del(old_mid[i]));
                i += 1;
            } else {
                ops.push(Op::Add(new_mid[j]));
                j += 1;
            }
        }
        while i < m {
            ops.push(Op::Del(old_mid[i]));
            i += 1;
        }
        while j < n {
            ops.push(Op::Add(new_mid[j]));
            j += 1;
        }
    }

    for &line in &old_rest[old_rest.len() - suffix..] {
        ops.push(Op::Keep(line));
    }
    ops
}

/// 生成带 3 行上下文的标准 unified diff，并按完整 JSON 编码校验上限。
pub fn unified_diff(path: &str, old_text: &str, new_text: &str) -> Result<DiffOutput, RunError> {
    let old_lines = split_lines(old_text);
    let new_lines = split_lines(new_text);
    let ops = lcs_ops(&old_lines, &new_lines);
    let mut additions = 0u32;
    let mut deletions = 0u32;

    let mut old_pos = Vec::with_capacity(ops.len());
    let mut new_pos = Vec::with_capacity(ops.len());
    let (mut oi, mut ni) = (1usize, 1usize);
    for op in &ops {
        old_pos.push(oi);
        new_pos.push(ni);
        match op {
            Op::Keep(_) => {
                oi += 1;
                ni += 1;
            }
            Op::Del(_) => {
                deletions += 1;
                oi += 1;
            }
            Op::Add(_) => {
                additions += 1;
                ni += 1;
            }
        }
    }

    let change_indices: Vec<usize> = ops
        .iter()
        .enumerate()
        .filter_map(|(idx, op)| (!matches!(op, Op::Keep(_))).then_some(idx))
        .collect();
    if change_indices.is_empty() {
        return Err(RunError::ToolArguments);
    }

    const CONTEXT: usize = 3;
    let mut hunks: Vec<(usize, usize)> = Vec::new();
    for idx in change_indices {
        let start = idx.saturating_sub(CONTEXT);
        let end = (idx + CONTEXT + 1).min(ops.len());
        if let Some(last) = hunks.last_mut() {
            if start <= last.1 {
                last.1 = last.1.max(end);
                continue;
            }
        }
        hunks.push((start, end));
    }

    let mut out = format!("--- a/{path}\n+++ b/{path}\n");
    for (start, end) in hunks {
        let old_start = old_pos[start];
        let new_start = new_pos[start];
        let mut old_count = 0usize;
        let mut new_count = 0usize;
        for op in &ops[start..end] {
            match op {
                Op::Keep(_) => {
                    old_count += 1;
                    new_count += 1;
                }
                Op::Del(_) => old_count += 1,
                Op::Add(_) => new_count += 1,
            }
        }
        out.push_str(&format!(
            "@@ -{old_start},{old_count} +{new_start},{new_count} @@\n"
        ));
        for op in &ops[start..end] {
            match op {
                Op::Keep(line) => {
                    out.push(' ');
                    out.push_str(line);
                    out.push('\n');
                }
                Op::Del(line) => {
                    out.push('-');
                    out.push_str(line);
                    out.push('\n');
                }
                Op::Add(line) => {
                    out.push('+');
                    out.push_str(line);
                    out.push('\n');
                }
            }
        }
    }

    if serde_json::to_vec(&out)
        .map_err(|_| RunError::ToolLimit)?
        .len()
        > MAX_EDIT_DIFF_BYTES
    {
        return Err(RunError::ToolLimit);
    }
    Ok(DiffOutput {
        diff: out,
        additions,
        deletions,
    })
}
