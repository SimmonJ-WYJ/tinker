//! 宿主的自动归档策略只提交会话元数据，沿用旧预览可回放的 v1 journal。
use super::{protocol::*, session::Entry, DesktopRuntime};
use crate::run_types::is_terminal;
use std::collections::BTreeSet;

impl DesktopRuntime {
    /// cutoff 使用 Unix 毫秒；宿主保护尚未结束的外部图片、投递等任务。
    pub(crate) fn auto_archive(
        &self,
        cutoff_ms: u64,
        protected: &BTreeSet<String>,
    ) -> Result<usize> {
        if cutoff_ms > MAX_SAFE_INTEGER || protected.len() > MAX_SESSIONS {
            return Err(DesktopError("invalidParams"));
        }
        for sid in protected {
            id(sid)?;
        }
        let mut inner = self
            .inner
            .lock()
            .map_err(|_| DesktopError("runtimeUnavailable"))?;
        inner.queue_writable()?;
        let open_chains: BTreeSet<_> = inner
            .chains
            .values()
            .filter(|chain| chain.closure.is_none())
            .map(|chain| chain.session_id.as_str())
            .collect();
        // 控制器每个会话只有一个活动执行；无需打开历史日志或解析消息。
        let eligible: Vec<_> = inner
            .sessions
            .values()
            .filter(|s| {
                let sid = &s.session_id;
                !s.deleted
                    && !s.archived
                    && !s.pinned
                    && s.updated_at < cutoff_ms
                    && !protected.contains(sid)
                    && !open_chains.contains(sid.as_str())
                    && inner.require_import_seed(sid).is_ok()
                    && inner.controllers.get(sid).is_some_and(|controller| {
                        controller.inner.lock().is_ok_and(|state| {
                            !state.blocked
                                && state
                                    .current
                                    .as_ref()
                                    .is_none_or(|run| is_terminal(run.status()))
                        })
                    })
            })
            .cloned()
            .collect();
        let count = eligible.len();
        for mut session in eligible {
            session.archived = true;
            // v1 回放要求严格递增。只推进一个毫秒，不把后台操作计作今天的活动。
            session.updated_at += 1;
            inner.journal.append(Entry::Session {
                session: session.clone(),
            })?;
            inner.sessions.insert(session.session_id.clone(), session);
        }
        Ok(count)
    }
}
