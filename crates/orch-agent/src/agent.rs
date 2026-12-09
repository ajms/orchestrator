use std::path::{Path, PathBuf};
use std::time::Duration;

use orch_core::{
    AgentEvent, ConversationId, PermissionMode, SessionId, SessionStatus, SubagentId,
    TranscriptEntry,
};

use crate::{GuardAnswer, Preset, SandboxNeeds};

#[derive(Debug, Clone, Copy)]
pub struct ProfileRender<'a> {
    pub env: &'a [(String, String)],
    pub worktree: &'a Path,
    pub conversation: Option<&'a ConversationId>,
    pub launch: &'a LaunchSpec,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Capabilities {
    pub hooks: bool,
    pub resume: bool,
    pub usage: bool,
    pub modes: bool,
    pub guards: bool,
    pub subagents: bool,
    pub titles: bool,
    pub transcripts: bool,
}

impl Capabilities {
    pub fn session_status(&self) -> SessionStatus {
        if self.hooks {
            SessionStatus::new()
        } else {
            SessionStatus::unobserved()
        }
    }

    pub fn guards_available(&self) -> bool {
        self.hooks && self.guards
    }

    pub fn effective_preset(&self, preset: Preset) -> Preset {
        if self.modes {
            preset
        } else {
            Preset::inherit()
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Argv {
    pub program: String,
    pub args: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaunchSpec {
    pub session: SessionId,
    pub orch_program: String,
    pub preset: Preset,
    pub prompt: Option<String>,
    pub worktree: Option<PathBuf>,
    pub agent_profile: Option<PathBuf>,
}

impl LaunchSpec {
    pub fn new(session: SessionId, orch_program: impl Into<String>, preset: Preset) -> Self {
        Self {
            session,
            orch_program: orch_program.into(),
            preset,
            prompt: None,
            worktree: None,
            agent_profile: None,
        }
    }

    pub fn with_prompt(self, prompt: impl Into<String>) -> Self {
        Self {
            prompt: Some(prompt.into()),
            ..self
        }
    }

    pub fn with_worktree(self, worktree: impl Into<PathBuf>) -> Self {
        Self {
            worktree: Some(worktree.into()),
            ..self
        }
    }

    pub fn with_agent_profile(self, profile: impl Into<PathBuf>) -> Self {
        Self {
            agent_profile: Some(profile.into()),
            ..self
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DraftSpec {
    pub conversation: Option<ConversationId>,
    pub worktree: PathBuf,
    pub scratch: Option<PathBuf>,
    pub timeout: Duration,
}

impl DraftSpec {
    pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(180);

    pub fn new(conversation: Option<ConversationId>, worktree: impl Into<PathBuf>) -> Self {
        Self {
            conversation,
            worktree: worktree.into(),
            scratch: None,
            timeout: Self::DEFAULT_TIMEOUT,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DraftRun {
    pub argv: Argv,
    pub env: Vec<(String, String)>,
    pub pipe_base_diff: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunOutput {
    pub status: Option<i32>,
    pub stdout: String,
    pub stderr: String,
}

impl RunOutput {
    pub fn stdout_or_failure(&self, what: &str) -> Result<String, String> {
        match self.status {
            Some(0) => Ok(self.stdout.clone()),
            _ => Err(format!("{what} failed: {}", self.stderr.trim())),
        }
    }
}

impl From<std::process::Output> for RunOutput {
    fn from(output: std::process::Output) -> Self {
        Self {
            status: output.status.code(),
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DraftResult {
    pub text: Result<String, String>,
    pub cleanup: Option<Result<Argv, String>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorktreeRequest {
    Create { name: String },
    Remove { path: PathBuf },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PayloadError(pub String);

pub trait TitleWatch: Send {
    fn follow(&mut self, payload: &str);
    fn poll(&mut self) -> Vec<AgentEvent>;
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TranscriptRead {
    pub reset: bool,
    pub entries: Vec<TranscriptEntry>,
}

pub trait SubagentTranscripts: Send {
    fn follow(&mut self, payload: &str);
    fn locate(&self, subagent: &SubagentId) -> Option<PathBuf>;
    fn describe(&self, subagent: &SubagentId) -> Option<String>;
    fn agent_type(&self, _subagent: &SubagentId) -> Option<String> {
        None
    }
    fn reader(&self) -> Box<dyn TranscriptReader>;
}

pub trait TranscriptReader: Send {
    fn read(&mut self, path: &Path) -> TranscriptRead;
}

pub trait AgentAdapter {
    fn capabilities(&self) -> Capabilities;

    fn launch(&self, spec: &LaunchSpec) -> Argv;

    fn launch_conversation(&self, _spec: &LaunchSpec) -> Option<ConversationId> {
        None
    }

    fn resume(
        &self,
        _spec: &LaunchSpec,
        _conversation: &ConversationId,
        _mode: Option<PermissionMode>,
    ) -> Option<Argv> {
        None
    }

    fn restart(
        &self,
        spec: &LaunchSpec,
        conversation: Option<&ConversationId>,
        mode: Option<PermissionMode>,
    ) -> Argv {
        conversation
            .and_then(|conversation| self.resume(spec, conversation, mode))
            .unwrap_or_else(|| self.launch(spec))
    }

    fn needs_draft_scratch(&self) -> bool {
        false
    }

    fn draft(
        &self,
        _spec: &DraftSpec,
        _lookup: &dyn Fn(&str) -> Option<String>,
    ) -> Result<Option<DraftRun>, String> {
        Ok(None)
    }

    fn draft_input(&self, input: &str) -> String {
        input.into()
    }

    fn read_draft(&self, output: &RunOutput) -> DraftResult {
        DraftResult {
            text: output.stdout_or_failure("the Agent's draft"),
            cleanup: None,
        }
    }

    fn map_hook(&self, _payload: &str) -> Result<Vec<AgentEvent>, PayloadError> {
        Ok(Vec::new())
    }

    fn map_tap(&self, _payload: &str) -> Result<Vec<AgentEvent>, PayloadError> {
        Ok(Vec::new())
    }

    fn title_watch(&self) -> Option<Box<dyn TitleWatch>> {
        None
    }

    fn subagent_transcripts(
        &self,
        _lookup: &dyn Fn(&str) -> Option<String>,
    ) -> Option<Box<dyn SubagentTranscripts>> {
        None
    }

    fn is_guard_payload(&self, _payload: &str) -> bool {
        false
    }

    fn guard_answer(&self, _answer: &GuardAnswer) -> Option<String> {
        None
    }

    fn launch_warnings(&self, _spec: &LaunchSpec) -> Vec<String> {
        Vec::new()
    }

    /// A reason to deny a guarded call outright, without asking the Daemon.
    fn guard_refusal(&self, _payload: &str) -> Option<String> {
        None
    }

    fn worktree_request(&self, _payload: &str) -> Option<WorktreeRequest> {
        None
    }

    fn user_statusline_command(
        &self,
        _cwd: &Path,
        _lookup: &dyn Fn(&str) -> Option<String>,
    ) -> Option<String> {
        None
    }

    fn agent_dirs(&self, _lookup: &dyn Fn(&str) -> Option<String>) -> Vec<PathBuf> {
        Vec::new()
    }

    fn agent_profile(
        &self,
        _lookup: &dyn Fn(&str) -> Option<String>,
    ) -> Result<Option<PathBuf>, String> {
        Ok(None)
    }

    fn prepare(&self, _lookup: &dyn Fn(&str) -> Option<String>) -> Result<(), String> {
        Ok(())
    }

    /// Checks what a sandboxed launch needs on the host before the Holder spawns.
    fn prepare_sandbox(&self, _lookup: &dyn Fn(&str) -> Option<String>) -> Result<(), String> {
        Ok(())
    }

    /// Renders launch-time files into the Agent profile, after env resolution
    /// and before the Holder spawns.
    fn render_profile(
        &self,
        _lookup: &dyn Fn(&str) -> Option<String>,
        _render: &ProfileRender<'_>,
    ) -> Result<(), String> {
        Ok(())
    }

    fn env(&self, _lookup: &dyn Fn(&str) -> Option<String>) -> Vec<(String, String)> {
        Vec::new()
    }

    fn sandbox_needs(&self, _lookup: &dyn Fn(&str) -> Option<String>) -> SandboxNeeds {
        SandboxNeeds::default()
    }
}
