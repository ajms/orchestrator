use std::collections::{HashMap, VecDeque};
use std::path::{Component, Path, PathBuf};

use orch_core::{SubagentId, TranscriptEntry};
use serde::Deserialize;
use serde_json::Value;

use super::hooks::{Event, Hook, INVOKE_SUBAGENT, PATH_ARGS, ToolCall};
use crate::bounded::{NAME_CHARS, bounded_line};
use crate::key_argument::key_argument;
use crate::lines::FollowedLines;
use crate::{SubagentTranscripts, TranscriptRead, TranscriptReader};

pub(super) const BRAIN_DIR: &str = "brain";
const MAX_ID_BYTES: usize = 200;
const COMMAND_ARG: &str = "CommandLine";
const OTHER_KEY_ARGS: [&str; 5] = ["SearchPath", "Query", "Url", "Prompt", "Message"];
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

    fn note_invocation(&mut self, call: &ToolCall, result: &str) {
        let Some(child) = spawned_child(result) else {
            return;
        };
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

    fn confined(&self, id: &str, path: &Path) -> Option<PathBuf> {
        let path = normalized(path)?;
        let canonical = std::fs::canonicalize(&self.brain).ok();
        [Some(&self.brain), canonical.as_ref()]
            .into_iter()
            .flatten()
            .any(|brain| path.starts_with(brain.join(id)))
            .then_some(path)
    }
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

fn normalized(path: &Path) -> Option<PathBuf> {
    let mut normal = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                if !normal.pop() {
                    return None;
                }
            }
            other => normal.push(other),
        }
    }
    Some(normal)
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
        let Ok(hook) = Hook::parse(payload) else {
            return;
        };
        if let Event::PostToolUse {
            tool_call,
            result: Some(result),
        } = &hook.event
            && tool_call.name == INVOKE_SUBAGENT
        {
            self.note_invocation(tool_call, result);
        }
        let id = &hook.conversation_id;
        if hook.of_subagent()
            && plain_name(id)
            && let Some(path) = hook
                .transcript_path
                .as_deref()
                .and_then(|path| self.confined(id, path))
        {
            self.transcripts.insert(SubagentId(id.clone()), path);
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
    kind: StepKind,
    #[serde(default)]
    status: StepStatus,
    #[serde(default)]
    content: String,
    #[serde(default)]
    error: String,
    #[serde(default)]
    tool_calls: Vec<ToolCall>,
}

#[derive(Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
enum StepKind {
    UserInput,
    PlannerResponse,
    Generic,
    #[serde(other)]
    Other,
}

#[derive(Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
enum StepStatus {
    Error,
    #[default]
    #[serde(other)]
    Other,
}

impl AgyTranscriptReader {
    fn step_entries(&mut self, line: &[u8]) -> Vec<TranscriptEntry> {
        let Ok(step) = serde_json::from_slice::<Step>(line) else {
            return Vec::new();
        };
        match step.kind {
            StepKind::UserInput => {
                let text = user_request(&step.content).trim().to_string();
                (!text.is_empty())
                    .then_some(TranscriptEntry::Prompt { text })
                    .into_iter()
                    .collect()
            }
            StepKind::PlannerResponse => {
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
            StepKind::Generic => {
                let Some(id) = self.pending.pop_front() else {
                    return Vec::new();
                };
                let content = without_step_times(&step.content);
                let text = if content.is_empty() {
                    step.error.trim().to_string()
                } else {
                    content
                };
                vec![TranscriptEntry::ToolResult {
                    id,
                    text,
                    error: step.status == StepStatus::Error,
                }]
            }
            StepKind::Other => Vec::new(),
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
    std::iter::once(&COMMAND_ARG)
        .chain(&PATH_ARGS)
        .chain(&OTHER_KEY_ARGS)
        .find_map(|key| args.get(key)?.as_str())
        .map(String::from)
        .or_else(|| key_argument(args))
}
