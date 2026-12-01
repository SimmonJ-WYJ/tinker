//! 受管项目的 Coding 工具绑定与执行入口；不污染非受管预览路径。
use super::{
    execution::validate_send,
    protocol::*,
    session::{Binding, Entry},
    DesktopRuntime,
};
use crate::{run_types::is_terminal, session_lifecycle::RunStatus};
use serde_json::{json, Value};

impl DesktopRuntime {
    /// 绑定并启动受管项目的 Coding 工具执行（只限 OpenAI Chat 兼容渠道）。
    pub(crate) fn send_coding_tools(
        &self,
        p: Send,
        executor: std::sync::Arc<dyn crate::tool_types::ToolExecutor>,
        options: crate::tool_types::ToolRunOptions,
    ) -> Result<Value> {
        validate_send(&p)?;
        let mut inner = self
            .inner
            .lock()
            .map_err(|_| DesktopError("runtimeUnavailable"))?;
        if !inner.managed {
            return Err(DesktopError("toolUnsupported"));
        }
        let session = inner.session(&p.session_id)?.clone();
        inner.require_import_seed(&p.session_id)?;
        if inner
            .imported
            .get(&p.session_id)
            .is_some_and(|seed| seed.has_archived_request(&p.request_id))
        {
            return Err(DesktopError("requestConflict"));
        }
        if inner.imported.contains_key(&p.session_id) {
            return Err(DesktopError("contextUnsupported"));
        }
        for bindings in inner.bindings.values() {
            if let Some(b) = bindings
                .iter()
                .find(|b| b.request.request_id == p.request_id)
            {
                return if b.request == p
                    && b.task_mode.as_deref() == Some("coding")
                    && b.document_source.is_none()
                    && inner.binding_revision_matches(b)
                {
                    inner.turn_reply(b)
                } else {
                    Err(DesktopError("requestConflict"))
                };
            }
        }
        if inner
            .chains
            .values()
            .any(|c| c.session_id == p.session_id && c.closure.is_none())
            || inner.chains.contains_key(&p.request_id)
            || inner
                .chains
                .values()
                .any(|c| c.messages.iter().any(|m| m.input.uuid == p.request_id))
        {
            return Err(DesktopError("runBusy"));
        }
        if inner.parked_revision(&p.session_id).is_some_and(|draft| {
            let r = &draft.route;
            r.channel_id == p.profile_id
                && r.model_id == p.model_id
                && !inner.text_route_available(&p.profile_id, &p.model_id, &r.config_revision)
        }) {
            return Err(DesktopError("sourceChannelUnavailable"));
        }
        let profile = inner
            .profiles
            .get(&p.profile_id)
            .ok_or(DesktopError("profileNotFound"))?
            .clone();
        if profile.protocol != crate::chat_http::HttpProtocol::OpenaiChat {
            return Err(DesktopError("toolUnsupported"));
        }
        inner.require_available(&p.profile_id, &p.model_id)?;
        let provider = profile.provider(&p.model_id, p.effort.as_deref())?;
        provider.validate_tool_metadata(&json!(p))?;
        if inner.request_count(&p.session_id) >= MAX_REQUESTS {
            return Err(DesktopError("requestLimit"));
        }
        let mut active = 0;
        let mut parent = None;
        for (sid, list) in &inner.bindings {
            for b in list {
                let t = inner.turn(b)?;
                if !is_terminal(t.status) {
                    if *sid == p.session_id {
                        return Err(DesktopError("runBusy"));
                    }
                    active += 1;
                }
                if *sid == p.session_id && t.status == RunStatus::Completed {
                    parent = Some(b.request.request_id.clone());
                }
            }
        }
        if active >= MAX_ACTIVE {
            return Err(DesktopError("activeLimit"));
        }
        let controller = inner
            .controllers
            .get(&p.session_id)
            .ok_or(DesktopError("sessionNotFound"))?;
        controller.preflight_tools(
            &p.request_id,
            parent.as_deref(),
            &p.user_message,
            provider.as_ref(),
            executor.as_ref(),
            &options,
        )?;
        controller.require_confirmed_storage()?;
        let binding = Binding {
            request: p.clone(),
            document_source: None,
            config_revision: profile.config_revision,
            task_mode: Some("coding".into()),
            accepted_at: super::activity_time(session.updated_at)?,
            parent_run_id: parent.clone(),
        };
        provider.validate_tool_metadata(
            &serde_json::to_value(&binding).map_err(|_| DesktopError("invalidParams"))?,
        )?;
        inner.journal.append(Entry::Bind {
            binding: binding.clone(),
        })?;
        inner.apply_binding(binding.clone())?;
        inner
            .controllers
            .get(&p.session_id)
            .ok_or(DesktopError("sessionNotFound"))?
            .start_tools(
                p.request_id,
                parent,
                p.user_message,
                provider,
                executor,
                options,
            )?;
        inner.turn_reply(&binding)
    }
}
