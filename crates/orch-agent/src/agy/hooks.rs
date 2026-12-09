use std::path::Path;

use orch_core::{AgentEvent, ConversationId};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::GUARD_WAIT;
use crate::failure::failure_kind;
use crate::shell::quote;

pub(super) const HOOKS_DIR: &str = ".orch-agy";
const HOOKS_FILE: &str = ".agents/hooks.json";
const QUESTION_TOOL: &str = "ask_question";
const COMMAND_TOOL: &str = "run_command";
const SUBAGENT_TOOL: &str = "invoke_subagent";
const WRITE_TOOLS: [&str; 7] = [
    "write_file",
    "write_to_file",
    "edit_file",
    "replace_file_content",
    "multi_replace_file_content",
    "sed_file",
    "notebook_edit",
];
const BRANCH_REFUSED: &str = "orch refuses subagents on their own branch: they would run outside \
     this Session's Worktree and its Guards. Invoke the subagent again with Workspace \"share\" \
     or \"inherit\".";
const TURN_EVENTS: [&str; 4] = ["SessionStart", "PreInvocation", "PostInvocation", "Stop"];
const GUARD_EVENT: &str = "PreToolUse";
const TOOL_EVENTS: [&str; 2] = [GUARD_EVENT, "PostToolUse"];
const GUARD_TIMEOUT_MARGIN_SECS: u64 = 60;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Hook {
    #[serde(default)]
    conversation_id: String,
    #[serde(default)]
    root_conversation_id: String,
    #[serde(default)]
    workspace_paths: Vec<String>,
    #[serde(default)]
    cwd: Option<String>,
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
    #[serde(default)]
    args: Value,
}

impl ToolCall {
    fn guard_check(&self, cwd: Option<String>) -> Option<AgentEvent> {
        let arg = |key: &str| self.args.get(key).and_then(Value::as_str);
        let (tool, input) = match self.name.as_str() {
            COMMAND_TOOL => ("Bash", json!({"command": arg("CommandLine")?})),
            name if WRITE_TOOLS.contains(&name) => ("Write", json!({"file_path": arg("Path")?})),
            _ => return None,
        };
        Some(AgentEvent::GuardCheck {
            tool: tool.into(),
            input_json: input.to_string(),
            cwd,
        })
    }

    fn guarded(&self) -> bool {
        self.name == COMMAND_TOOL
            || self.name == SUBAGENT_TOOL
            || WRITE_TOOLS.contains(&self.name.as_str())
    }
}

fn pre_tool_call(payload: &str) -> Option<ToolCall> {
    match serde_json::from_str::<Hook>(payload).ok()?.event {
        Event::PreToolUse { tool_call } => Some(tool_call),
        _ => None,
    }
}

pub(super) fn is_guard_payload(payload: &str) -> bool {
    pre_tool_call(payload).is_some_and(|call| call.guarded())
}

pub(super) fn guard_refusal(payload: &str) -> Option<String> {
    let call = pre_tool_call(payload)?;
    let branch = call.name == SUBAGENT_TOOL && call.args["Workspace"] == "branch";
    branch.then(|| BRANCH_REFUSED.into())
}

pub(super) fn map_hook(payload: &str) -> Result<Vec<AgentEvent>, crate::PayloadError> {
    let hook: Hook =
        serde_json::from_str(payload).map_err(|err| crate::PayloadError(err.to_string()))?;
    if hook.conversation_id != hook.root_conversation_id {
        return Ok(match hook.event {
            Event::PreToolUse { tool_call } => {
                tool_call.guard_check(hook.cwd).into_iter().collect()
            }
            _ => vec![],
        });
    }
    let cwd = hook
        .workspace_paths
        .into_iter()
        .next()
        .map(|cwd| AgentEvent::RunningIn { cwd: cwd.into() });
    let events = match hook.event {
        Event::SessionStart => vec![AgentEvent::ConversationChanged {
            id: ConversationId(hook.conversation_id),
        }],
        Event::PreInvocation { invocation_num: 0 } => vec![AgentEvent::PromptSubmitted],
        Event::PreToolUse { tool_call } if tool_call.name == QUESTION_TOOL => {
            vec![AgentEvent::QuestionAsked]
        }
        Event::PreToolUse { tool_call } => {
            let check = tool_call.guard_check(hook.cwd);
            std::iter::once(AgentEvent::ToolStarted {
                tool: tool_call.name,
                subagent: None,
            })
            .chain(check)
            .collect()
        }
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
    };
    Ok(cwd.into_iter().chain(events).collect())
}

pub(super) fn hooks_file(orch_program: &str, session: &str) -> Value {
    let command = format!(
        "{} hook --agent {} --session {}",
        quote(orch_program),
        super::AGY,
        quote(session)
    );
    let orch = json!([{"type": "command", "command": command}]);
    let per_tool = |event: &str| {
        let mut hooks = orch.clone();
        if event == GUARD_EVENT {
            hooks[0]["timeout"] = json!(GUARD_WAIT.as_secs() + GUARD_TIMEOUT_MARGIN_SECS);
        }
        json!([{"matcher": "*", "hooks": hooks}])
    };
    let events = TURN_EVENTS
        .map(|event| (event.to_string(), orch.clone()))
        .into_iter()
        .chain(TOOL_EVENTS.map(|event| (event.to_string(), per_tool(event))));
    json!({"orch": events.collect::<serde_json::Map<_, _>>()})
}

pub(super) fn write_hooks(worktree: &Path, hooks: &Value) -> std::io::Result<()> {
    let path = worktree.join(HOOKS_DIR).join(HOOKS_FILE);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, hooks.to_string())
}
