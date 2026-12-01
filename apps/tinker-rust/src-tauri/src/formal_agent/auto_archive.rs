//! 按已保存策略维护最近会话列表。宿主负责保护尚未进入文字日志的任务和草稿。
use super::actor::Actor;
use crate::desktop_runtime::protocol::{DesktopError, Result};
use serde_json::Value;
use std::{
    collections::BTreeSet,
    time::{SystemTime, UNIX_EPOCH},
};

const DAY_MS: u64 = 86_400_000;
impl Actor {
    pub(super) fn archive_session_list(&mut self, args: &[Value]) -> Result<Vec<Value>> {
        let rows = self.sessions()?;
        // 渲染端只上报非空草稿的会话 ID。超出边界时仍可读取，不做本次归档。
        let mut editing = BTreeSet::new();
        if let Some(hint) = args.first() {
            if hint.is_null() {
                return Ok(rows);
            }
            let ids = hint.as_array().ok_or(DesktopError("invalidParams"))?;
            if ids.len() > crate::desktop_runtime::protocol::MAX_SESSIONS {
                return Ok(rows);
            }
            for id in ids {
                let sid = id.as_str().ok_or(DesktopError("invalidParams"))?;
                if sid.is_empty() || sid.len() > 128 {
                    return Ok(rows);
                }
                editing.insert(sid.to_owned());
            }
        }
        if !self.gate.allows_send() || self.draining {
            return Ok(rows);
        }
        let result = self.platform.archive_after_days().and_then(|days| {
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_err(|_| DesktopError("invalidTime"))?;
            self.archive_due(&rows, days, now.as_millis() as u64, &editing)
        });
        match result {
            Ok(0) => Ok(rows),
            Ok(_) => self.sessions(),
            Err(error) => {
                // 维护失败不阻止浏览；之前已提交的条目可见，下次刷新可幂等续跑。
                eprintln!("[自动归档] 未完成本次检查：{}", error.0);
                self.sessions()
            }
        }
    }

    pub(super) fn archive_due(
        &mut self,
        rows: &[Value],
        days: u32,
        now_ms: u64,
        editing: &BTreeSet<String>,
    ) -> Result<usize> {
        let check = (days, now_ms / DAY_MS);
        if days == 0 || self.archive_check == Some(check) {
            self.archive_check = Some(check);
            return Ok(0);
        }
        let cutoff = now_ms.saturating_sub(u64::from(days) * DAY_MS);
        let drafts = self.platform.bootstrap()?.settings.session_drafts;
        let mut protected = BTreeSet::new();
        for row in rows {
            if row["archived"] == true
                || row["pinned"] == true
                || row["updatedAt"].as_u64().is_none_or(|t| t >= cutoff)
            {
                continue;
            }
            let sid = row["sessionId"]
                .as_str()
                .ok_or(DesktopError("invalidReply"))?;
            let pending = editing.contains(sid)
                || self.entries.contains_key(sid)
                || self.images.as_ref().is_some_and(|i| i.has_delivery(sid))
                || self.image_busy(sid)
                || self
                    .credentialed
                    .as_ref()
                    .is_some_and(|c| c.preparing_text_for(sid))
                || drafts.get(sid).is_some_and(|draft| !draft.is_empty())
                || !row["nativeRevisionRoute"].is_null();
            // 图像活动不在文字 session 的 updatedAt 中。只查过期候选的托管账本。
            let keep = pending
                || self.images.as_ref().is_some_and(|images| {
                    images.store.snapshot(sid).map_or(true, |(turns, files)| {
                        turns.iter().any(|turn| turn.created_at >= cutoff)
                            || files.iter().any(|file| file.created_at >= cutoff)
                    })
                });
            if keep {
                protected.insert(sid.to_owned());
            }
        }
        let count = self.runtime.auto_archive(cutoff, &protected)?;
        self.archive_check = Some(check);
        Ok(count)
    }
}
