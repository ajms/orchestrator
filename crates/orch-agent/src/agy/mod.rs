mod settings;
mod tap;

use std::path::{Path, PathBuf};

use orch_core::{AgentEvent, ConversationId, PermissionMode};

use crate::{AgentAdapter, Argv, Capabilities, LaunchSpec, PayloadError, SandboxNeeds};

pub const AGY: &str = "agy";

const STATE_DIR: &str = ".gemini/antigravity-cli";
const TOKEN_FILE: &str = "antigravity-oauth-token";
const READ_ONLY_PATHS: [&str; 5] = [
    ".gemini/config",
    ".gemini/skills",
    ".gemini/plugins",
    ".agents",
    ".local/bin",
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
    fn interactive(&self, spec: &LaunchSpec, tail: &[&str]) -> Argv {
        let user = self.home.as_deref().and_then(settings::user_settings);
        let settings = settings::launch_settings(spec, user.as_ref()).to_string();
        Argv {
            program: self.program.clone(),
            args: ["--settings", &settings]
                .into_iter()
                .chain(tail.iter().copied())
                .map(String::from)
                .collect(),
        }
    }
}

impl AgentAdapter for Agy {
    fn capabilities(&self) -> Capabilities {
        Capabilities {
            resume: true,
            ..Capabilities::default()
        }
    }

    fn launch(&self, spec: &LaunchSpec) -> Argv {
        match &spec.prompt {
            Some(prompt) => self.interactive(spec, &["-i", prompt]),
            None => self.interactive(spec, &[]),
        }
    }

    fn resume(
        &self,
        spec: &LaunchSpec,
        conversation: &ConversationId,
        _mode: Option<PermissionMode>,
    ) -> Option<Argv> {
        Some(self.interactive(spec, &["--conversation", conversation.as_str()]))
    }

    fn map_tap(&self, payload: &str) -> Result<Vec<AgentEvent>, PayloadError> {
        tap::map_tap(payload)
    }

    fn user_statusline_command(
        &self,
        _cwd: &Path,
        _lookup: &dyn Fn(&str) -> Option<String>,
    ) -> Option<String> {
        settings::user_statusline_command(&settings::user_settings(self.home.as_deref()?)?)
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
            ..SandboxNeeds::default()
        }
    }
}
