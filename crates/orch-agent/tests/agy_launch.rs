use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use orch_agent::{AGY, AgentAdapter, Agy, LaunchSpec, Preset, adapter_named};
use orch_core::{ConversationId, PermissionMode, SessionId};
use serde_json::{Value, json};
use tempfile::TempDir;

const SESSION: &str = "5f0c6a52-6a3e-4d3b-9d7e-0b1f8c1e2a90";
const WORKTREE: &str = "/repos/app/.orchestrator/worktrees/fix";
const HOOKS_DIR: &str = "/repos/app/.orchestrator/worktrees/fix/.orch-agy";
const SETTINGS_KEYS: [&str; 40] = [
    "agentMode",
    "allowNonWorkspaceAccess",
    "altScreenMode",
    "artifactReviewPolicy",
    "clearScrollbackOnResize",
    "colorScheme",
    "contextWindow",
    "copyOnSelect",
    "customModelsConfig",
    "darkColorScheme",
    "disableSlashCommands",
    "editor",
    "editorMode",
    "enableTerminalSandbox",
    "gcp",
    "hideActiveItems",
    "historySize",
    "lightColorScheme",
    "model",
    "modelProvider",
    "notifications",
    "orchestrator",
    "permissions",
    "pickerGrouping",
    "queuedMessages",
    "runningLightSpeed",
    "sandboxProxy",
    "seasonalThemesOff",
    "seasonalThemesOptIn",
    "showFeedbackSurvey",
    "showThinking",
    "showTips",
    "statusLine",
    "title",
    "toolPermission",
    "trustedWorkspaces",
    "useG1Credits",
    "useTerminalCursor",
    "verbosity",
    "vimInsertFirst",
];

struct Home {
    dir: TempDir,
}

impl Home {
    fn new() -> Self {
        Self {
            dir: tempfile::tempdir().unwrap(),
        }
    }

    fn with_settings(settings: &str) -> Self {
        let home = Self::new();
        home.seed(".gemini/antigravity-cli/settings.json", settings);
        home
    }

    fn path(&self) -> &Path {
        self.dir.path()
    }

    fn seed(&self, path: &str, content: &str) {
        let path = self.path().join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, content).unwrap();
    }

    fn agy(&self) -> Agy {
        Agy {
            home: Some(self.path().to_path_buf()),
            ..Agy::default()
        }
    }
}

fn spec() -> LaunchSpec {
    LaunchSpec::new(
        SessionId(SESSION.into()),
        "/opt/orch/bin/orch",
        Preset::inherit(),
    )
    .with_worktree(WORKTREE)
}

fn no_env(_: &str) -> Option<String> {
    None
}

fn strings(args: &[&str]) -> Vec<String> {
    args.iter().map(|arg| arg.to_string()).collect()
}

fn settings_and_rest(args: &[String]) -> (Value, Vec<String>) {
    assert_eq!(args[0], "--settings", "{args:?}");
    let settings = serde_json::from_str(&args[1]).expect("--settings is JSON");
    (settings, args[2..].to_vec())
}

fn launched_settings(agy: &Agy) -> Value {
    settings_and_rest(&agy.launch(&spec()).args).0
}

#[test]
fn agy_is_known_by_its_config_name_and_runs_agy() {
    let agy = adapter_named(AGY, None).expect("agy is registered");
    assert_eq!(agy.launch(&spec()).program, "agy");
}

#[test]
fn launch_injects_settings_and_orchs_hooks_dir_and_submits_the_initial_prompt() {
    let argv = Home::new()
        .agy()
        .launch(&spec().with_prompt("-fix the bug"));
    let (_, rest) = settings_and_rest(&argv.args);
    assert_eq!(
        rest,
        strings(&["--add-dir", HOOKS_DIR, "-i", "-fix the bug"])
    );
}

#[test]
fn launch_without_a_prompt_only_injects_settings_and_the_hooks_dir() {
    let argv = Home::new().agy().launch(&spec());
    assert_eq!(
        settings_and_rest(&argv.args).1,
        strings(&["--add-dir", HOOKS_DIR])
    );
}

#[test]
fn the_settings_tap_orch_trust_the_worktree_and_mute_agys_notifications() {
    let settings = launched_settings(&Home::new().agy());
    assert_eq!(
        settings,
        json!({
            "statusLine": {
                "type": "command",
                "command": format!("'/opt/orch/bin/orch' tap --agent agy --session '{SESSION}'"),
            },
            "trustedWorkspaces": [WORKTREE],
            "notifications": false,
        })
    );
}

#[test]
fn the_settings_keep_the_users_own_permissions_and_nothing_else_of_theirs() {
    let home = Home::with_settings(
        r#"{
            "permissions": {"allow": ["command(ls)"], "deny": ["command(rm)"]},
            "trustedWorkspaces": ["/home/dev/elsewhere"],
            "statusLine": {"type": "command", "command": "my-status"},
            "colorScheme": "dark"
        }"#,
    );
    let settings = launched_settings(&home.agy());
    assert_eq!(
        settings["permissions"],
        json!({"allow": ["command(ls)"], "deny": ["command(rm)"]})
    );
    assert!(settings.get("colorScheme").is_none(), "{settings}");
    let allowed: BTreeSet<&str> = SETTINGS_KEYS.into();
    for key in settings.as_object().unwrap().keys() {
        assert!(allowed.contains(key.as_str()), "agy rejects {key}");
    }
}

#[test]
fn unreadable_user_settings_launch_without_permissions() {
    let settings = launched_settings(&Home::with_settings("{not json").agy());
    assert!(settings.get("permissions").is_none(), "{settings}");
}

#[test]
fn resume_continues_the_conversation_with_the_same_settings_and_hooks_and_no_prompt() {
    let agy = Home::new().agy();
    let conversation = ConversationId("607966c7-e574-4c6a-8c08-47602ba08868".into());
    let argv = agy
        .resume(
            &spec().with_prompt("fix the bug"),
            &conversation,
            Some(PermissionMode::Plan),
        )
        .expect("agy resumes");
    let (settings, rest) = settings_and_rest(&argv.args);
    assert_eq!(settings, launched_settings(&agy));
    assert_eq!(
        rest,
        strings(&[
            "--add-dir",
            HOOKS_DIR,
            "--conversation",
            conversation.as_str()
        ])
    );
}

#[test]
fn the_users_statusline_is_read_from_agys_settings() {
    let home = Home::with_settings(
        r#"{"statusLine": {"type": "command", "command": "my-status --short"}}"#,
    );
    assert_eq!(
        home.agy()
            .user_statusline_command(Path::new(WORKTREE), &no_env),
        Some("my-status --short".into())
    );
}

#[test]
fn without_a_user_statusline_orch_prints_its_own() {
    let home = Home::with_settings(r#"{"permissions": {}}"#);
    assert_eq!(
        home.agy()
            .user_statusline_command(Path::new(WORKTREE), &no_env),
        None
    );
}

#[test]
fn the_sandbox_lets_agy_keep_its_state_but_not_change_its_config() {
    let home = Home::with_settings("{}");
    let needs = home.agy().sandbox_needs(&no_env);
    let under = |paths: &[&str]| -> Vec<PathBuf> {
        paths.iter().map(|path| home.path().join(path)).collect()
    };
    assert_eq!(needs.writable, under(&[".gemini/antigravity-cli"]));
    assert_eq!(
        needs.carve_outs,
        under(&[".gemini/antigravity-cli/settings.json"])
    );
    assert_eq!(
        needs.read_only,
        under(&[
            ".gemini/config",
            ".gemini/skills",
            ".gemini/plugins",
            ".agents",
            ".local/bin",
        ])
    );
    assert!(needs.env.is_empty(), "{:?}", needs.env);
    assert!(needs.hidden.is_empty() && needs.projected.is_empty());
}

#[test]
fn agys_own_dir_is_its_brain_where_it_keeps_artifacts_and_transcripts() {
    let home = Home::new();
    assert_eq!(
        home.agy().agent_dirs(&no_env),
        [home.path().join(".gemini/antigravity-cli/brain")]
    );
    assert_eq!(
        Agy::default().agent_dirs(&no_env),
        Vec::<std::path::PathBuf>::new()
    );
}

#[test]
fn a_sandboxed_launch_needs_agys_file_token() {
    let home = Home::new();
    let refused = home.agy().prepare_sandbox(&no_env).unwrap_err();
    assert!(refused.contains("antigravity-oauth-token"), "{refused}");
    assert!(
        refused.contains("AGY_CLI_FORCE_FILE_TOKEN_STORAGE=1"),
        "{refused}"
    );

    home.seed(".gemini/antigravity-cli/antigravity-oauth-token", "{}");
    assert_eq!(home.agy().prepare_sandbox(&no_env), Ok(()));
}

fn with_mode(mode: Option<PermissionMode>) -> Preset {
    Preset {
        name: "p".into(),
        mode,
        ..Preset::inherit()
    }
}

fn mode_args(args: &[String]) -> Vec<String> {
    let (_, rest) = settings_and_rest(args);
    rest[2..]
        .iter()
        .take_while(|arg| !["-i", "--conversation"].contains(&arg.as_str()))
        .cloned()
        .collect()
}

fn launched_in(mode: Option<PermissionMode>) -> Vec<String> {
    let spec = LaunchSpec {
        preset: with_mode(mode),
        ..spec().with_prompt("fix it")
    };
    mode_args(&Home::new().agy().launch(&spec).args)
}

#[test]
fn each_presets_mode_launches_agy_in_its_mode() {
    use PermissionMode as M;
    let cases: [(Option<PermissionMode>, &[&str]); 7] = [
        (None, &[]),
        (Some(M::Default), &[]),
        (Some(M::AcceptEdits), &["--mode", "accept-edits"]),
        (Some(M::Plan), &["--mode", "plan"]),
        (Some(M::Auto), &["--mode", "auto"]),
        (
            Some(M::BypassPermissions),
            &["--dangerously-skip-permissions"],
        ),
        (Some(M::DontAsk), &["--mode", "accept-edits"]),
    ];
    for (mode, args) in cases {
        assert_eq!(launched_in(mode), strings(args), "{mode:?}");
    }
}

fn resumed_in(preset: Option<PermissionMode>, observed: Option<PermissionMode>) -> Vec<String> {
    let spec = LaunchSpec {
        preset: with_mode(preset),
        ..spec()
    };
    let conversation = ConversationId("607966c7-e574-4c6a-8c08-47602ba08868".into());
    let argv = Home::new()
        .agy()
        .resume(&spec, &conversation, observed)
        .unwrap();
    mode_args(&argv.args)
}

#[test]
fn resume_keeps_the_mode_the_user_switched_to() {
    use PermissionMode as M;
    assert_eq!(
        resumed_in(Some(M::Default), Some(M::Plan)),
        strings(&["--mode", "plan"])
    );
    assert_eq!(resumed_in(Some(M::Plan), Some(M::Default)), strings(&[]));
    assert_eq!(
        resumed_in(Some(M::AcceptEdits), None),
        strings(&["--mode", "accept-edits"])
    );
    assert_eq!(resumed_in(None, Some(M::Plan)), strings(&[]));
}

#[test]
fn a_bypassing_preset_keeps_skipping_permissions_in_whatever_mode_it_resumes() {
    use PermissionMode as M;
    assert_eq!(
        resumed_in(Some(M::BypassPermissions), Some(M::AcceptEdits)),
        strings(&["--dangerously-skip-permissions", "--mode", "accept-edits"])
    );
    assert_eq!(
        resumed_in(Some(M::BypassPermissions), Some(M::Default)),
        strings(&["--dangerously-skip-permissions"])
    );
}

fn launched_with_rules(home: &Home, allow: &[&str], deny: &[&str]) -> Value {
    launched_and_warned(home, allow, deny).0
}

fn launched_and_warned(home: &Home, allow: &[&str], deny: &[&str]) -> (Value, Vec<String>) {
    let spec = LaunchSpec {
        preset: Preset {
            allow: strings(allow),
            deny: strings(deny),
            ..with_mode(None)
        },
        ..spec()
    };
    let agy = home.agy();
    let permissions = settings_and_rest(&agy.launch(&spec).args).0["permissions"].clone();
    (permissions, agy.launch_warnings(&spec))
}

fn names_each(warnings: &[String], rules: &[&str]) {
    for rule in rules {
        assert!(
            warnings.iter().any(|warning| warning.contains(rule)),
            "{rule} not in {warnings:?}"
        );
    }
}

#[test]
fn preset_command_rules_join_the_users_own_rules() {
    let home = Home::with_settings(
        r#"{"permissions": {"allow": ["command(ls)"], "deny": ["command(rm)"], "ask": ["command(touch)"]}}"#,
    );
    let permissions = launched_with_rules(
        &home,
        &["Bash(git status:*)", "Bash(ls:*)"],
        &["Bash(git push:*)"],
    );
    assert_eq!(
        permissions,
        json!({
            "allow": ["command(ls)", "command(git status)"],
            "deny": ["command(rm)", "command(git push)"],
            "ask": ["command(touch)"],
        })
    );
}

#[test]
fn preset_rules_without_a_clean_agy_equivalent_are_dropped() {
    let dropped = [
        "Bash",
        "Bash(npm test)",
        "Read(./src/**)",
        "WebFetch",
        "Bash(:*)",
    ];
    let (permissions, warnings) = launched_and_warned(
        &Home::new(),
        &dropped,
        &["Edit(/etc/**)", "Bash(git push:*)"],
    );
    assert_eq!(permissions, json!({"deny": ["command(git push)"]}));
    names_each(&warnings, &dropped);
    names_each(&warnings, &["Edit(/etc/**)"]);
    assert!(
        !warnings.iter().any(|warning| warning.contains("git push")),
        "{warnings:?}"
    );
}

#[test]
fn preset_rules_that_cannot_join_misshapen_user_permissions_are_reported_dropped() {
    for user in [
        r#"{"permissions": ["command(ls)"]}"#,
        r#"{"permissions": {"allow": "command(ls)", "deny": {"rm": true}}}"#,
    ] {
        let (_, warnings) = launched_and_warned(
            &Home::with_settings(user),
            &["Bash(git status:*)"],
            &["Bash(git push:*)"],
        );
        names_each(&warnings, &["Bash(git status:*)", "Bash(git push:*)"]);
    }
}
