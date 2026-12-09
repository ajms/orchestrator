use orch_core::{AgentEvent, ConversationId};
use serde::Deserialize;

use crate::PayloadError;

#[derive(Debug, Deserialize)]
struct Tap {
    #[serde(default)]
    conversation_id: String,
    #[serde(default)]
    conversation_title: Option<String>,
    #[serde(default)]
    agent_state: Option<String>,
    #[serde(default)]
    tool_confirmation_pending: Option<bool>,
    #[serde(default)]
    subagents: Option<Vec<Subagent>>,
}

#[derive(Debug, Deserialize)]
struct Subagent {
    #[serde(default)]
    status: Option<String>,
}

pub(super) fn map_tap(payload: &str) -> Result<Vec<AgentEvent>, PayloadError> {
    let tap: Tap = serde_json::from_str(payload).map_err(|err| PayloadError(err.to_string()))?;
    let subagent_runs = tap
        .subagents
        .iter()
        .flatten()
        .any(|subagent| subagent.status.as_deref() == Some("running"));
    let state = match tap.agent_state.as_deref().unwrap_or_default() {
        _ if tap.tool_confirmation_pending == Some(true) => Some(AgentEvent::PermissionRequested),
        "working" | "tool_use" => Some(AgentEvent::PromptSubmitted),
        "idle" if !subagent_runs => Some(AgentEvent::TurnEnded),
        _ => None,
    };
    let title = tap
        .conversation_title
        .filter(|title| !title.trim().is_empty())
        .map(|title| AgentEvent::TitleChanged { title });
    let conversation =
        (!tap.conversation_id.is_empty()).then_some(AgentEvent::ConversationChanged {
            id: ConversationId(tap.conversation_id),
        });
    Ok(conversation.into_iter().chain(state).chain(title).collect())
}
