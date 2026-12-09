use std::path::{Path, PathBuf};

use orch_core::{AgentEvent, ConversationId, SubagentId, SubagentOutcome};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::GUARD_HOOK_TIMEOUT;
use crate::bounded::{REASON_CHARS, bounded};
use crate::failure::failure_kind;
use crate::shell::quote;

pub(super) const HOOKS_DIR: &str = ".orch-agy";
const HOOKS_FILE: &str = ".agents/hooks.json";
const QUESTION_TOOL: &str = "ask_question";
pub(super) const INVOKE_SUBAGENT: &str = "invoke_subagent";
const SHARED_WORKSPACES: [&str; 2] = ["share", "inherit"];
pub(super) const PATH_ARGS: [&str; 7] = [
    "Path",
    "TargetFile",
    "AbsolutePath",
    "File",
    "FilePath",
    "TargetPath",
    "NotebookPath",
];
const BRANCH_REFUSED: &str = "orch refuses subagents on their own branch: they would run outside \
     this Session's Worktree and its Guards. Invoke the subagent again with Workspace \"share\" \
     or \"inherit\".";
const UNREADABLE: &str = "orch could not read this tool call from agy, so it cannot check it \
     against this Session's Guards.";
const TURN_EVENTS: [&str; 4] = ["SessionStart", "PreInvocation", "PostInvocation", "Stop"];
const GUARD_EVENT: &str = "PreToolUse";
const TOOL_EVENTS: [&str; 2] = [GUARD_EVENT, "PostToolUse"];

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Hook {
    #[serde(default)]
    pub(super) conversation_id: String,
    #[serde(default)]
    pub(super) root_conversation_id: String,
    #[serde(default)]
    workspace_paths: Vec<String>,
    #[serde(default)]
    cwd: Option<String>,
    #[serde(default)]
    pub(super) transcript_path: Option<PathBuf>,
    #[serde(flatten)]
    pub(super) event: Event,
}

impl Hook {
    pub(super) fn parse(payload: &str) -> Result<Self, crate::PayloadError> {
        serde_json::from_str(payload).map_err(|err| crate::PayloadError(err.to_string()))
    }

    pub(super) fn of_subagent(&self) -> bool {
        self.conversation_id != self.root_conversation_id
    }
}

#[derive(Debug, Deserialize)]
#[serde(tag = "hookEventName")]
pub(super) enum Event {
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
        #[serde(default)]
        result: Option<String>,
    },
    Stop(Stop),
    #[serde(other)]
    Other,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Stop {
    #[serde(default)]
    fully_idle: bool,
    #[serde(default)]
    termination_reason: TerminationReason,
    #[serde(default)]
    error: String,
}

#[derive(Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
enum TerminationReason {
    Error,
    #[default]
    #[serde(other)]
    Other,
}

impl Stop {
    fn failure(&self) -> Option<&str> {
        let error = self.error.trim();
        match (&self.termination_reason, error.is_empty()) {
            (_, false) => Some(error),
            (TerminationReason::Error, true) => Some("unknown"),
            (TerminationReason::Other, true) => None,
        }
    }
}

#[derive(Debug, Deserialize)]
pub(super) struct ToolCall {
    pub(super) name: String,
    #[serde(default)]
    pub(super) args: Value,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ToolClass {
    Command(&'static str),
    Write,
    Subagent,
    Opaque,
    Other,
}

fn tool_class(name: &str) -> ToolClass {
    match name {
        "run_command" => ToolClass::Command("CommandLine"),
        "send_command_input" => ToolClass::Command("Input"),
        "write_file"
        | "write_to_file"
        | "edit_file"
        | "replace_file_content"
        | "multi_replace_file_content"
        | "sed_file"
        | "notebook_edit" => ToolClass::Write,
        INVOKE_SUBAGENT | "define_subagent" | "manage_subagents" => ToolClass::Subagent,
        "run_workflow" | "schedule" | "notebook_execution" => ToolClass::Opaque,
        _ => ToolClass::Other,
    }
}

#[derive(Debug, PartialEq)]
enum Verdict {
    Check { tool: &'static str, input: Value },
    Refuse(String),
    Unguarded,
}

impl ToolCall {
    fn verdict(&self) -> Verdict {
        if names_branch_workspace(&self.args) {
            return Verdict::Refuse(BRANCH_REFUSED.into());
        }
        let arg = |key: &str| self.args.get(key).and_then(Value::as_str);
        match tool_class(&self.name) {
            ToolClass::Command(key) => match arg(key) {
                Some(command) => Verdict::Check {
                    tool: "Bash",
                    input: json!({"command": command}),
                },
                None => Verdict::Refuse(unknown_shape(&self.name, &[key])),
            },
            ToolClass::Write => {
                let mut paths: Vec<&str> = PATH_ARGS.iter().filter_map(|key| arg(key)).collect();
                paths.dedup();
                match paths[..] {
                    [path] => Verdict::Check {
                        tool: "Write",
                        input: json!({"file_path": path}),
                    },
                    _ => Verdict::Refuse(unknown_shape(&self.name, &PATH_ARGS)),
                }
            }
            ToolClass::Subagent
                if self.name == INVOKE_SUBAGENT
                    && !arg("Workspace").is_some_and(|ws| SHARED_WORKSPACES.contains(&ws)) =>
            {
                Verdict::Refuse(BRANCH_REFUSED.into())
            }
            ToolClass::Subagent | ToolClass::Other => Verdict::Unguarded,
            ToolClass::Opaque => Verdict::Refuse(format!(
                "orch refuses {}: it runs code orch cannot see, so this Session's Guards \
                 cannot check it. Use run_command instead.",
                self.name
            )),
        }
    }

    fn guard_check(&self, cwd: Option<String>) -> Option<AgentEvent> {
        match self.verdict() {
            Verdict::Check { tool, input } => Some(AgentEvent::GuardCheck {
                tool: tool.into(),
                input_json: input.to_string(),
                cwd,
            }),
            _ => None,
        }
    }
}

fn names_branch_workspace(args: &Value) -> bool {
    match args {
        Value::Object(map) => map.iter().any(|(key, value)| {
            (key == "Workspace"
                && value
                    .as_str()
                    .is_some_and(|ws| ws.eq_ignore_ascii_case("branch")))
                || names_branch_workspace(value)
        }),
        Value::Array(items) => items.iter().any(names_branch_workspace),
        _ => false,
    }
}

fn unknown_shape(tool: &str, keys: &[&str]) -> String {
    format!(
        "orch cannot check {tool} against this Session's Guards: it expects exactly one of \
         the arguments {}.",
        keys.join(", ")
    )
}

fn guard_verdict(payload: &str) -> Verdict {
    let Ok(hook) = serde_json::from_str::<Value>(payload) else {
        return Verdict::Refuse(UNREADABLE.into());
    };
    if hook.get("hookEventName").and_then(Value::as_str) != Some(GUARD_EVENT) {
        return Verdict::Unguarded;
    }
    match hook
        .get("toolCall")
        .cloned()
        .map(serde_json::from_value::<ToolCall>)
    {
        Some(Ok(call)) => call.verdict(),
        _ => Verdict::Refuse(UNREADABLE.into()),
    }
}

pub(super) fn is_guard_payload(payload: &str) -> bool {
    guard_verdict(payload) != Verdict::Unguarded
}

pub(super) fn guard_refusal(payload: &str) -> Option<String> {
    match guard_verdict(payload) {
        Verdict::Refuse(reason) => Some(reason),
        _ => None,
    }
}

pub(super) fn map_hook(payload: &str) -> Result<Vec<AgentEvent>, crate::PayloadError> {
    let hook = Hook::parse(payload)?;
    if hook.of_subagent() {
        return Ok(subagent_events(hook));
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
        Event::PostToolUse { tool_call, .. } => vec![AgentEvent::ToolFinished {
            tool: tool_call.name,
            subagent: None,
        }],
        Event::Stop(stop) => match stop.failure() {
            Some(error) => vec![AgentEvent::Failed {
                kind: failure_kind(error),
            }],
            None if stop.fully_idle => vec![AgentEvent::TurnEnded],
            None => vec![AgentEvent::TurnContinues],
        },
        _ => vec![],
    };
    Ok(cwd.into_iter().chain(events).collect())
}

fn subagent_events(hook: Hook) -> Vec<AgentEvent> {
    let id = SubagentId(hook.conversation_id);
    match hook.event {
        Event::SessionStart => vec![AgentEvent::SubagentSeen { id }],
        Event::PreToolUse { tool_call } => {
            let check = tool_call.guard_check(hook.cwd);
            std::iter::once(AgentEvent::ToolStarted {
                tool: tool_call.name,
                subagent: Some(id),
            })
            .chain(check)
            .collect()
        }
        Event::PostToolUse { tool_call, .. } => vec![AgentEvent::ToolFinished {
            tool: tool_call.name,
            subagent: Some(id),
        }],
        Event::Stop(stop) => vec![AgentEvent::SubagentFinished {
            id,
            outcome: SubagentOutcome {
                errored: stop.failure().is_some(),
                failure: bounded(&stop.error, REASON_CHARS),
                ..SubagentOutcome::default()
            },
        }],
        _ => vec![],
    }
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
            hooks[0]["timeout"] = json!(GUARD_HOOK_TIMEOUT.as_secs());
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
