mod draft;
mod hooks;
mod settings;
mod subagents;
mod tap;

use std::path::{Path, PathBuf};

use orch_core::{AgentEvent, ConversationId, PermissionMode};
use serde_json::json;

use crate::{
    AgentAdapter, Argv, Capabilities, DraftResult, DraftRun, DraftSpec, GuardAnswer, LaunchSpec,
    PayloadError, ProfileRender, RunOutput, SandboxNeeds, SubagentTranscripts,
};
use subagents::{AgySubagentTranscripts, BRAIN_DIR};

pub const AGY: &str = "agy";

const STATE_DIR: &str = ".gemini/antigravity-cli";
const TOKEN_FILE: &str = "antigravity-oauth-token";
const SKIP_PERMISSIONS: &str = "--dangerously-skip-permissions";
const UNCHECKED: &str = "orch could not check this tool call: its Daemon is not running or did \
     not answer. Start orch again, then retry.";
const READ_ONLY_PATHS: [&str; 5] = [
    ".gemini/config",
    ".gemini/skills",
    ".gemini/plugins",
    ".agents",
    ".local/bin",
];

const CYCLE_MODES: [(PermissionMode, &str); 3] = [
    (PermissionMode::AcceptEdits, "accept-edits"),
    (PermissionMode::Plan, "plan"),
    (PermissionMode::Auto, "auto"),
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Agy {
    pub program: String,
    pub home: Option<PathBuf>,
}

impl Default for Agy {
    fn default() -> Self {
        Self {
            program: "agy".into(),
            home: None,
        }
    }
}

impl Agy {
    fn brain(&self) -> Option<PathBuf> {
        Some(self.home.as_deref()?.join(STATE_DIR).join(BRAIN_DIR))
    }

    fn user_settings(&self) -> Option<serde_json::Value> {
        settings::user_settings(self.home.as_deref()?)
    }

    fn settings(&self, spec: &LaunchSpec) -> (serde_json::Value, Vec<String>) {
        settings::launch_settings(spec, self.user_settings().as_ref())
    }

    fn interactive(&self, spec: &LaunchSpec, mode: Option<PermissionMode>, tail: &[&str]) -> Argv {
        let (settings, _) = self.settings(spec);
        let hooks_dir = spec.worktree.as_ref().map(|worktree| {
            [
                "--add-dir".to_string(),
                worktree.join(hooks::HOOKS_DIR).to_string_lossy().into(),
            ]
        });
        let skip_permissions = (spec.preset.mode == Some(PermissionMode::BypassPermissions))
            .then(|| SKIP_PERMISSIONS.to_string());
        Argv {
            program: self.program.clone(),
            args: ["--settings".to_string(), settings.to_string()]
                .into_iter()
                .chain(hooks_dir.into_iter().flatten())
                .chain(skip_permissions)
                .chain(
                    cycle_mode(mode)
                        .map(|mode| ["--mode".to_string(), mode.to_string()])
                        .into_iter()
                        .flatten(),
                )
                .chain(tail.iter().map(|arg| arg.to_string()))
                .collect(),
        }
    }
}

fn cycle_mode(mode: Option<PermissionMode>) -> Option<&'static str> {
    let mode = match mode? {
        PermissionMode::DontAsk => PermissionMode::AcceptEdits,
        mode => mode,
    };
    CYCLE_MODES
        .iter()
        .find_map(|(known, name)| (*known == mode).then_some(*name))
}

fn permission_mode(cycle_mode: &str) -> Option<PermissionMode> {
    CYCLE_MODES
        .iter()
        .find_map(|(mode, name)| (*name == cycle_mode).then_some(*mode))
}

impl AgentAdapter for Agy {
    fn capabilities(&self) -> Capabilities {
        Capabilities {
            hooks: true,
            resume: true,
            usage: true,
            modes: true,
            guards: true,
            titles: true,
            subagents: true,
            transcripts: true,
        }
    }

    fn launch(&self, spec: &LaunchSpec) -> Argv {
        let mode = spec.preset.mode;
        match &spec.prompt {
            Some(prompt) => self.interactive(spec, mode, &["-i", prompt]),
            None => self.interactive(spec, mode, &[]),
        }
    }

    fn resume(
        &self,
        spec: &LaunchSpec,
        conversation: &ConversationId,
        observed_mode: Option<PermissionMode>,
    ) -> Option<Argv> {
        let mode = spec.preset.resume_mode(observed_mode);
        Some(self.interactive(spec, mode, &["--conversation", conversation.as_str()]))
    }

    fn draft(
        &self,
        spec: &DraftSpec,
        _lookup: &dyn Fn(&str) -> Option<String>,
    ) -> Result<Option<DraftRun>, String> {
        Ok(Some(DraftRun {
            argv: draft::argv(&self.program, spec, self.user_settings().as_ref()),
            env: Vec::new(),
            pipe_base_diff: true,
        }))
    }

    fn draft_input(&self, input: &str) -> String {
        draft::input(input)
    }

    fn read_draft(&self, output: &RunOutput) -> DraftResult {
        draft::read(&self.program, output)
    }

    fn launch_warnings(&self, spec: &LaunchSpec) -> Vec<String> {
        self.settings(spec).1
    }

    fn map_hook(&self, payload: &str) -> Result<Vec<AgentEvent>, PayloadError> {
        hooks::map_hook(payload)
    }

    fn is_guard_payload(&self, payload: &str) -> bool {
        hooks::is_guard_payload(payload)
    }

    fn guard_refusal(&self, payload: &str) -> Option<String> {
        hooks::guard_refusal(payload)
    }

    fn guard_answer(&self, answer: &GuardAnswer) -> Option<String> {
        let output = match answer {
            GuardAnswer::Proceed => json!({"decision": "ask"}),
            GuardAnswer::Ask => json!({"decision": "deny", "reason": UNCHECKED}),
            GuardAnswer::Deny { reason } => json!({"decision": "deny", "reason": reason}),
        };
        Some(output.to_string())
    }

    fn map_tap(&self, payload: &str) -> Result<Vec<AgentEvent>, PayloadError> {
        tap::map_tap(payload)
    }

    fn subagent_transcripts(
        &self,
        _lookup: &dyn Fn(&str) -> Option<String>,
    ) -> Option<Box<dyn SubagentTranscripts>> {
        Some(Box::new(AgySubagentTranscripts::new(self.brain()?)))
    }

    fn agent_dirs(&self, _lookup: &dyn Fn(&str) -> Option<String>) -> Vec<PathBuf> {
        self.brain().into_iter().collect()
    }

    fn user_statusline_command(
        &self,
        _cwd: &Path,
        _lookup: &dyn Fn(&str) -> Option<String>,
    ) -> Option<String> {
        settings::user_statusline_command(&self.user_settings()?)
    }

    fn prepare_sandbox(&self, _lookup: &dyn Fn(&str) -> Option<String>) -> Result<(), String> {
        let home = self.home.as_deref().ok_or("agy needs HOME to be set")?;
        let token = home.join(STATE_DIR).join(TOKEN_FILE);
        match token.is_file() {
            true => Ok(()),
            false => Err(format!(
                "agy has no sign-in token at {} for the Sandbox, which has no keyring; \
                 sign in once with AGY_CLI_FORCE_FILE_TOKEN_STORAGE=1 agy, then start again",
                token.display()
            )),
        }
    }

    fn render_profile(
        &self,
        _lookup: &dyn Fn(&str) -> Option<String>,
        render: &ProfileRender<'_>,
    ) -> Result<(), String> {
        let file = hooks::hooks_file(&render.launch.orch_program, render.launch.session.as_str());
        hooks::write_hooks(render.worktree, &file)
            .map_err(|err| format!("writing agy's hooks dir: {err}"))
    }

    fn sandbox_needs(&self, _lookup: &dyn Fn(&str) -> Option<String>) -> SandboxNeeds {
        let Some(home) = &self.home else {
            return SandboxNeeds::default();
        };
        let state = home.join(STATE_DIR);
        let settings = state.join(settings::SETTINGS_FILE);
        SandboxNeeds {
            writable: vec![state],
            carve_outs: settings.exists().then_some(settings).into_iter().collect(),
            read_only: READ_ONLY_PATHS.map(|path| home.join(path)).into(),
            worktree_carve_outs: vec![hooks::HOOKS_DIR.into()],
            ..SandboxNeeds::default()
        }
    }
}
