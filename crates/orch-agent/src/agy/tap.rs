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
    if tap.conversation_id.is_empty() {
        return Ok(vec![]);
    }
    Ok(vec![AgentEvent::ConversationChanged {
        id: ConversationId(tap.conversation_id),
    }])
}
