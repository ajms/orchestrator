use std::path::Path;

use serde_json::{Value, json};

use crate::LaunchSpec;
use crate::shell::quote;

pub(super) const SETTINGS_FILE: &str = "settings.json";

pub(super) fn user_settings(home: &Path) -> Option<Value> {
    let path = home.join(super::STATE_DIR).join(SETTINGS_FILE);
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

pub(super) fn launch_settings(spec: &LaunchSpec, user: Option<&Value>) -> Value {
    let tap = format!(
        "{} tap --agent {} --session {}",
        quote(&spec.orch_program),
        super::AGY,
        quote(spec.session.as_str())
    );
    let mut settings = json!({
        "statusLine": { "type": "command", "command": tap },
        "notifications": false,
    });
    if let Some(worktree) = &spec.worktree {
        settings["trustedWorkspaces"] = json!([worktree.to_string_lossy()]);
    }
    if let Some(permissions) = user.and_then(|user| user.get("permissions")) {
        settings["permissions"] = permissions.clone();
    }
    settings
}

pub(super) fn user_statusline_command(user: &Value) -> Option<String> {
    let command = user["statusLine"]["command"].as_str()?.trim();
    (!command.is_empty()).then(|| command.to_string())
}
