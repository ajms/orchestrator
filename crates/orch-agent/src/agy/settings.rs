use std::path::Path;

use serde_json::{Value, json};

use crate::LaunchSpec;
use crate::shell::quote;

pub(super) const SETTINGS_FILE: &str = "settings.json";

pub(super) fn user_settings(home: &Path) -> Option<Value> {
    let path = home.join(super::STATE_DIR).join(SETTINGS_FILE);
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

pub(super) fn launch_settings(spec: &LaunchSpec, user: Option<&Value>) -> (Value, Vec<String>) {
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
    let mut permissions = user
        .and_then(|user| user.get("permissions"))
        .cloned()
        .unwrap_or_else(|| json!({}));
    let mut dropped = Vec::new();
    for (list, rules) in [("allow", &spec.preset.allow), ("deny", &spec.preset.deny)] {
        for rule in rules {
            let dropped_because = match agy_rule(rule) {
                Some(translated) => add_rule(&mut permissions, list, translated)
                    .is_none()
                    .then(|| format!("permissions.{list} in agy's settings.json is not a list")),
                None => Some("agy has no equivalent".into()),
            };
            if let Some(why) = dropped_because {
                dropped.push(format!("the Preset rule {rule} is left out: {why}"));
            }
        }
    }
    if permissions
        .as_object()
        .is_some_and(|rules| !rules.is_empty())
    {
        settings["permissions"] = permissions;
    }
    (settings, dropped)
}

fn agy_rule(rule: &str) -> Option<String> {
    let prefix = rule.strip_prefix("Bash(")?.strip_suffix(":*)")?.trim();
    (!prefix.is_empty()).then(|| format!("command({prefix})"))
}

fn add_rule(permissions: &mut Value, list: &str, rule: String) -> Option<()> {
    let rules = permissions
        .as_object_mut()?
        .entry(list)
        .or_insert_with(|| json!([]))
        .as_array_mut()?;
    if !rules.iter().any(|existing| existing == &rule) {
        rules.push(rule.into());
    }
    Some(())
}

pub(super) fn user_statusline_command(user: &Value) -> Option<String> {
    let command = user["statusLine"]["command"].as_str()?.trim();
    (!command.is_empty()).then(|| command.to_string())
}
