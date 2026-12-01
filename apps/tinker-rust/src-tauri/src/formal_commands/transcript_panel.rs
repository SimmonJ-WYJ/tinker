//! 正文与目标文件只在宿主内流转；取消选择不会读取或写出任何消息。
use super::{file_sheet, image_disk, session_panel::host_step, FormalState, WireError};
use crate::{
    desktop_runtime::protocol::{id, DesktopError, Result as HostResult},
    formal_agent::session_import::{ImportReply, ImportStep},
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::path::Path;
#[cfg(feature = "formal-native-qa")]
use tauri::Manager;
use tauri::{Runtime, WebviewWindow};

#[derive(Deserialize)]
#[serde(
    tag = "command",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
enum Request {
    ExportSessionTranscript {
        generation: String,
        session_id: String,
    },
}

fn parse(value: Value) -> HostResult<(String, String)> {
    let Request::ExportSessionTranscript {
        generation,
        session_id,
    } = serde_json::from_value(value).map_err(|_| DesktopError("invalidEnvelope"))?;
    if generation.is_empty() || generation.len() > 64 {
        return Err(DesktopError("invalidEnvelope"));
    }
    id(&session_id)?;
    Ok((generation, session_id))
}

fn destination(path: &Path, excluded: (u64, u64)) -> HostResult<image_disk::Destination> {
    if !path
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("md"))
    {
        return Err(DesktopError("transcriptFileUnavailable"));
    }
    image_disk::destination(path, Some(excluded))
        .map_err(|_| DesktopError("transcriptFileUnavailable"))
}

fn choose<R: Runtime>(
    window: &WebviewWindow<R>,
    excluded: (u64, u64),
) -> HostResult<Option<image_disk::Destination>> {
    #[cfg(feature = "formal-native-qa")]
    if crate::formal_native_qa::accepts_fixture_panels(&window.app_handle().config().identifier) {
        if let Some(choice) = crate::formal_native_qa::transcript_panel_selection() {
            return choice.map(|path| destination(&path, excluded)).transpose();
        }
    }
    file_sheet::choose(
        window,
        file_sheet::Panel::Save {
            name: "Conversation.md".into(),
            extension: "md",
        },
        move |path| destination(&path, excluded),
    )
}

pub(super) async fn run<R: Runtime>(
    window: WebviewWindow<R>,
    state: FormalState,
    request: Value,
) -> Result<Value, WireError> {
    let (generation, session_id) = parse(request)?;
    let dialog = state.acquire_file_dialog()?;
    tauri::async_runtime::spawn_blocking(move || -> Result<Value, WireError> {
        let _dialog = dialog;
        let call = |step| host_step(&state, &generation, step);
        let ImportReply::Permit {
            destination: root,
            epoch,
        } = call(ImportStep::Begin)?
        else {
            return Err(DesktopError("invalidReply").into());
        };
        let Some(target) = choose(&window, file_sheet::directory_identity(&root)?)? else {
            return Ok(json!({"value":false}));
        };
        super::guard(&window)?;
        let ImportReply::TranscriptBytes(bytes) = call(ImportStep::ExportTranscript {
            session_id: session_id.clone(),
            epoch,
        })?
        else {
            return Err(DesktopError("invalidReply").into());
        };
        let staged = target
            .stage(&bytes)
            .map_err(|_| DesktopError("transcriptFileUnavailable"))?;
        super::guard(&window)?;
        if !matches!(
            call(ImportStep::SaveTranscript {
                session_id,
                epoch,
                staged
            })?,
            ImportReply::Valid
        ) {
            return Err(DesktopError("invalidReply").into());
        }
        Ok(json!({"value":true}))
    })
    .await
    .map_err(|_| WireError {
        code: "hostUnavailable",
    })?
}

#[cfg(test)]
#[path = "transcript_panel_tests.rs"]
mod tests;
