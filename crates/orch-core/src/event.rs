use std::path::PathBuf;

use crate::SubagentOutcome;

#[derive(Debug, Clone, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(transparent)]
pub struct SessionId(pub String);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InvalidSessionId(pub String);

impl SessionId {
    const MAX_LEN: usize = 64;

    pub fn parse(id: &str) -> Result<Self, InvalidSessionId> {
        let safe = id.len() <= Self::MAX_LEN
            && !id.starts_with('.')
            && !id.is_empty()
            && id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
        if safe {
            Ok(Self(id.into()))
        } else {
            Err(InvalidSessionId(id.into()))
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, serde::Deserialize)]
#[serde(transparent)]
pub struct ConversationId(pub String);

impl ConversationId {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SubagentId(pub String);

impl SubagentId {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PermissionMode {
    Default,
    AcceptEdits,
    Plan,
    Auto,
    DontAsk,
    BypassPermissions,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FailureKind {
    RateLimited,
    Authentication,
    Billing,
    InvalidRequest,
    Server,
    MaxOutputTokens,
    OutsideWorktree { cwd: PathBuf, worktree: PathBuf },
    Other(String),
}

impl FailureKind {
    pub fn message(&self) -> Option<String> {
        match self {
            FailureKind::OutsideWorktree { cwd, worktree } => Some(format!(
                "The Agent runs in {}, not in its Worktree {}; \
                 a dir its args add likely took the Worktree's place",
                cwd.display(),
                worktree.display()
            )),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RateLimit {
    pub used_percent: f64,
    pub resets_at_unix: Option<i64>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct UsageSample {
    pub conversation: Option<ConversationId>,
    pub model: Option<String>,
    pub context_used_percent: Option<f64>,
    pub context_window_tokens: Option<u64>,
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    pub cost_usd: Option<f64>,
    pub five_hour: Option<RateLimit>,
    pub seven_day: Option<RateLimit>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum AgentEvent {
    SessionStarted,
    PromptSubmitted,
    ToolStarted {
        tool: String,
        subagent: Option<SubagentId>,
    },
    ToolFinished {
        tool: String,
        subagent: Option<SubagentId>,
    },
    PermissionRequested,
    PermissionDenied,
    QuestionAsked,
    TurnEnded,
    TurnContinues,
    Failed {
        kind: FailureKind,
    },
    ModeChanged {
        mode: PermissionMode,
    },
    ConversationChanged {
        id: ConversationId,
    },
    TitleChanged {
        title: String,
    },
    UsageSample(UsageSample),
    SubagentStarted {
        id: SubagentId,
        agent_type: String,
        description: String,
    },
    SubagentSeen {
        id: SubagentId,
    },
    SubagentFinished {
        id: SubagentId,
        outcome: SubagentOutcome,
    },
    GuardCheck {
        tool: String,
        input_json: String,
        cwd: Option<String>,
    },
    RunningIn {
        cwd: PathBuf,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub enum Observation {
    Spawned,
    Agent(AgentEvent),
    Exited { code: Option<i32> },
    UserInput,
    GuardPrompted,
}
