mod settings;
mod tap;

use std::path::{Path, PathBuf};

use orch_core::{AgentEvent, ConversationId, PermissionMode};

use crate::{AgentAdapter, Argv, Capabilities, LaunchSpec, PayloadError, SandboxNeeds};

pub const AGY: &str = "agy";

const STATE: &str = ".gemini/antigravity-cli";
const TOKEN: &str = "antigravity-oauth-token";
const READ_ONLY: [&str; 5] = [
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

fn home(lookup: &dyn Fn(&str) -> Option<String>) -> Option<PathBuf> {
    lookup("HOME")
        .filter(|home| !home.is_empty())
        .map(PathBuf::from)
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
        lookup: &dyn Fn(&str) -> Option<String>,
    ) -> Option<String> {
        settings::user_statusline_command(&settings::user_settings(&home(lookup)?)?)
    }

    fn prepare_sandbox(&self, lookup: &dyn Fn(&str) -> Option<String>) -> Result<(), String> {
        let home = home(lookup).ok_or("agy needs HOME to be set")?;
        let token = home.join(STATE).join(TOKEN);
        match token.is_file() {
            true => Ok(()),
            false => Err(format!(
                "agy has no sign-in token at {} for the Sandbox, which has no keyring; \
                 sign in once with AGY_CLI_FORCE_FILE_TOKEN_STORAGE=1 agy, then start again",
                token.display()
            )),
        }
    }

    fn sandbox_needs(&self, lookup: &dyn Fn(&str) -> Option<String>) -> SandboxNeeds {
        let Some(home) = home(lookup) else {
            return SandboxNeeds::default();
        };
        let state = home.join(STATE);
        SandboxNeeds {
            writable: vec![state.clone()],
            carve_outs: vec![state.join(settings::SETTINGS)],
            read_only: READ_ONLY.map(|path| home.join(path)).into(),
            ..SandboxNeeds::default()
        }
    }
}
