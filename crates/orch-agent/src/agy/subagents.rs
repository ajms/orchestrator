use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};

use orch_core::{SubagentId, TranscriptEntry};
use serde::Deserialize;
use serde_json::Value;

use super::hooks::INVOKE_SUBAGENT;
use crate::bounded::{NAME_CHARS, bounded_line};
use crate::key_argument::key_argument;
use crate::lines::FollowedLines;
use crate::{SubagentTranscripts, TranscriptRead, TranscriptReader};

pub(super) const BRAIN_DIR: &str = "brain";
const MAX_ID_BYTES: usize = 200;
const KEY_ARGUMENTS: [&str; 13] = [
    "CommandLine",
    "Path",
    "TargetFile",
    "AbsolutePath",
    "File",
    "FilePath",
    "TargetPath",
    "NotebookPath",
    "SearchPath",
    "Query",
    "Url",
    "Prompt",
    "Message",
];
const STEP_TIMES: [&str; 2] = ["Created At: ", "Completed At: "];

#[derive(Debug, Default)]
struct Invocation {
    agent_type: Option<String>,
    role: Option<String>,
}

#[derive(Debug)]
pub(super) struct AgySubagentTranscripts {
    brain: PathBuf,
    invocations: HashMap<SubagentId, Invocation>,
    transcripts: HashMap<SubagentId, PathBuf>,
}

impl AgySubagentTranscripts {
    pub(super) fn new(brain: PathBuf) -> Self {
        Self {
            brain,
            invocations: HashMap::new(),
            transcripts: HashMap::new(),
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Hook {
    #[serde(default)]
    hook_event_name: String,
    #[serde(default)]
    conversation_id: String,
    #[serde(default)]
    root_conversation_id: String,
    #[serde(default)]
    transcript_path: Option<PathBuf>,
    #[serde(default)]
    tool_call: Option<ToolCall>,
    #[serde(default)]
    result: Option<String>,
}

#[derive(Deserialize)]
struct ToolCall {
    name: String,
    #[serde(default)]
    args: Value,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Spawned {
    conversation_id: String,
}

fn plain_name(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MAX_ID_BYTES
        && !id.starts_with('.')
        && !id.contains(['/', '\\', '\0'])
}

fn spawned_child(result: &str) -> Option<SubagentId> {
    let json = &result[result.find('{')?..];
    let spawned = serde_json::Deserializer::from_str(json)
        .into_iter::<Spawned>()
        .next()?
        .ok()?;
    plain_name(&spawned.conversation_id).then_some(SubagentId(spawned.conversation_id))
}

impl SubagentTranscripts for AgySubagentTranscripts {
    fn follow(&mut self, payload: &str) {
        let Ok(hook) = serde_json::from_str::<Hook>(payload) else {
            return;
        };
        if hook.hook_event_name == "PostToolUse"
            && let Some(call) = hook.tool_call.filter(|call| call.name == INVOKE_SUBAGENT)
            && let Some(child) = hook.result.as_deref().and_then(spawned_child)
        {
            let arg = |key: &str| {
                call.args
                    .get(key)
                    .and_then(Value::as_str)
                    .and_then(|value| bounded_line(value, NAME_CHARS))
            };
            self.invocations.insert(
                child,
                Invocation {
                    agent_type: arg("TypeName"),
                    role: arg("Role"),
                },
            );
        }
        let id = hook.conversation_id;
        if id != hook.root_conversation_id
            && plain_name(&id)
            && let Some(path) = hook
                .transcript_path
                .filter(|path| path.starts_with(self.brain.join(&id)))
        {
            self.transcripts.insert(SubagentId(id), path);
        }
    }

    fn locate(&self, subagent: &SubagentId) -> Option<PathBuf> {
        self.transcripts.get(subagent).cloned()
    }

    fn describe(&self, subagent: &SubagentId) -> Option<String> {
        self.invocations.get(subagent)?.role.clone()
    }

    fn agent_type(&self, subagent: &SubagentId) -> Option<String> {
        self.invocations.get(subagent)?.agent_type.clone()
    }

    fn reader(&self) -> Box<dyn TranscriptReader> {
        Box::new(AgyTranscriptReader {
            brain: self.brain.clone(),
            lines: FollowedLines::default(),
            pending: VecDeque::new(),
        })
    }
}

#[derive(Debug)]
struct AgyTranscriptReader {
    brain: PathBuf,
    lines: FollowedLines,
    pending: VecDeque<String>,
}

impl TranscriptReader for AgyTranscriptReader {
    fn read(&mut self, path: &Path) -> TranscriptRead {
        let Ok(brain) = std::fs::canonicalize(&self.brain) else {
            return TranscriptRead::default();
        };
        let Some(read) = self.lines.read_within(&brain, path) else {
            return TranscriptRead::default();
        };
        if read.reset {
            self.pending.clear();
        }
        TranscriptRead {
            reset: read.reset,
            entries: read
                .lines
                .iter()
                .flat_map(|line| self.step_entries(line))
                .collect(),
        }
    }
}

#[derive(Deserialize)]
struct Step {
    step_index: u64,
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    status: String,
    #[serde(default)]
    content: String,
    #[serde(default)]
    error: String,
    #[serde(default)]
    tool_calls: Vec<ToolCall>,
}

impl AgyTranscriptReader {
    fn step_entries(&mut self, line: &[u8]) -> Vec<TranscriptEntry> {
        let Ok(step) = serde_json::from_slice::<Step>(line) else {
            return Vec::new();
        };
        match step.kind.as_str() {
            "USER_INPUT" => {
                let text = user_request(&step.content).trim().to_string();
                (!text.is_empty())
                    .then_some(TranscriptEntry::Prompt { text })
                    .into_iter()
                    .collect()
            }
            "PLANNER_RESPONSE" => {
                let text = step.content.trim();
                let reply = (!text.is_empty()).then(|| TranscriptEntry::Text { text: text.into() });
                let calls: Vec<TranscriptEntry> = step
                    .tool_calls
                    .into_iter()
                    .enumerate()
                    .map(|(n, call)| {
                        let id = format!("{}.{n}", step.step_index);
                        self.pending.push_back(id.clone());
                        TranscriptEntry::ToolCall {
                            id,
                            argument: argument(&call.args),
                            tool: call.name,
                        }
                    })
                    .collect();
                reply.into_iter().chain(calls).collect()
            }
            "GENERIC" => {
                let Some(id) = self.pending.pop_front() else {
                    return Vec::new();
                };
                let text = without_step_times(&step.content);
                let text = match text.is_empty() {
                    true => step.error.trim().to_string(),
                    false => text,
                };
                vec![TranscriptEntry::ToolResult {
                    id,
                    text,
                    error: step.status == "ERROR",
                }]
            }
            _ => Vec::new(),
        }
    }
}

fn user_request(content: &str) -> &str {
    content
        .split_once("<USER_REQUEST>")
        .and_then(|(_, rest)| rest.split_once("</USER_REQUEST>"))
        .map_or(content, |(request, _)| request)
}

fn without_step_times(content: &str) -> String {
    content
        .lines()
        .skip_while(|line| STEP_TIMES.iter().any(|time| line.starts_with(time)))
        .collect::<Vec<_>>()
        .join("\n")
        .trim()
        .to_string()
}

fn argument(args: &Value) -> Option<String> {
    KEY_ARGUMENTS
        .iter()
        .find_map(|key| args.get(key)?.as_str())
        .map(String::from)
        .or_else(|| key_argument(args))
}
