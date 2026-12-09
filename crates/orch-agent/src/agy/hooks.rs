use std::path::Path;

use orch_core::{AgentEvent, ConversationId, FailureKind};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::failure::failure_kind;
use crate::shell::quote;

pub(super) const HOOKS_DIR: &str = ".orch-agy";
const HOOKS_FILE: &str = ".agents/hooks.json";
const QUESTION_TOOL: &str = "ask_question";
const TURN_EVENTS: [&str; 4] = ["SessionStart", "PreInvocation", "PostInvocation", "Stop"];
const TOOL_EVENTS: [&str; 2] = ["PreToolUse", "PostToolUse"];

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Hook {
    #[serde(default)]
    conversation_id: String,
    #[serde(default)]
    root_conversation_id: String,
    #[serde(default)]
    workspace_paths: Vec<String>,
    #[serde(flatten)]
    event: Event,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "hookEventName")]
enum Event {
    SessionStart,
    #[serde(rename_all = "camelCase")]
    PreInvocation {
        invocation_num: u64,
    },
    #[serde(rename_all = "camelCase")]
    PreToolUse {
        tool_call: ToolCall,
    },
    #[serde(rename_all = "camelCase")]
    PostToolUse {
        tool_call: ToolCall,
    },
    #[serde(rename_all = "camelCase")]
    Stop {
        #[serde(default)]
        fully_idle: bool,
        #[serde(default)]
        termination_reason: String,
        #[serde(default)]
        error: String,
    },
    #[serde(other)]
    Other,
}

#[derive(Debug, Deserialize)]
struct ToolCall {
    name: String,
}

pub(super) fn map_hook(payload: &str) -> Result<Vec<AgentEvent>, crate::PayloadError> {
    let hook: Hook =
        serde_json::from_str(payload).map_err(|err| crate::PayloadError(err.to_string()))?;
    if hook.conversation_id != hook.root_conversation_id {
        return Ok(vec![]);
    }
    if let Some(kind) = outside_worktree(&hook.workspace_paths) {
        return Ok(vec![AgentEvent::Failed { kind }]);
    }
    Ok(match hook.event {
        Event::SessionStart => vec![AgentEvent::ConversationChanged {
            id: ConversationId(hook.conversation_id),
        }],
        Event::PreInvocation { invocation_num: 0 } => vec![AgentEvent::PromptSubmitted],
        Event::PreToolUse { tool_call } if tool_call.name == QUESTION_TOOL => {
            vec![AgentEvent::QuestionAsked]
        }
        Event::PreToolUse { tool_call } => vec![AgentEvent::ToolStarted {
            tool: tool_call.name,
            subagent: None,
        }],
        Event::PostToolUse { tool_call } => vec![AgentEvent::ToolFinished {
            tool: tool_call.name,
            subagent: None,
        }],
        Event::Stop {
            termination_reason,
            error,
            ..
        } if termination_reason == "ERROR" => vec![AgentEvent::Failed {
            kind: failure_kind(if error.is_empty() { "unknown" } else { &error }),
        }],
        Event::Stop {
            fully_idle: true, ..
        } => vec![AgentEvent::TurnEnded],
        _ => vec![],
    })
}

fn outside_worktree(workspaces: &[String]) -> Option<FailureKind> {
    let worktree = workspaces
        .iter()
        .find_map(|path| path.strip_suffix(&format!("/{HOOKS_DIR}")))?;
    let cwd = workspaces.first()?;
    (cwd != worktree).then(|| FailureKind::OutsideWorktree {
        cwd: cwd.clone(),
        worktree: worktree.into(),
    })
}

pub(super) fn hooks_file(orch_program: &str, session: &str) -> Value {
    let command = format!(
        "{} hook --agent {} --session {}",
        quote(orch_program),
        super::AGY,
        quote(session)
    );
    let orch = json!([{"type": "command", "command": command}]);
    let per_tool = json!([{"matcher": "*", "hooks": orch}]);
    let events = TURN_EVENTS
        .map(|event| (event.to_string(), orch.clone()))
        .into_iter()
        .chain(TOOL_EVENTS.map(|event| (event.to_string(), per_tool.clone())));
    json!({"orch": events.collect::<serde_json::Map<_, _>>()})
}

pub(super) fn write_hooks(worktree: &Path, hooks: &Value) -> std::io::Result<()> {
    let path = worktree.join(HOOKS_DIR).join(HOOKS_FILE);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, hooks.to_string())
}
