use orch_core::{AgentEvent, ConversationId};
use serde::Deserialize;

use crate::PayloadError;

#[derive(Debug, Deserialize)]
struct Tap {
    #[serde(default)]
    conversation_id: String,
}

pub(super) fn map_tap(payload: &str) -> Result<Vec<AgentEvent>, PayloadError> {
    let tap: Tap = serde_json::from_str(payload).map_err(|err| PayloadError(err.to_string()))?;
    Ok(Some(tap.conversation_id)
        .filter(|id| !id.is_empty())
        .map(|id| AgentEvent::ConversationChanged {
            id: ConversationId(id),
        })
        .into_iter()
        .collect())
}
