use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use orch_agent::{AGY, AgentAdapter, Agy, LaunchSpec, Preset, adapter_named};
use orch_core::{AgentEvent, ConversationId, PermissionMode, SessionId};
use serde_json::{Value, json};
use tempfile::TempDir;

const SESSION: &str = "5f0c6a52-6a3e-4d3b-9d7e-0b1f8c1e2a90";
const WORKTREE: &str = "/repos/app/.orchestrator/worktrees/fix";
const SETTINGS_KEYS: [&str; 39] = [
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

    fn lookup(&self) -> impl Fn(&str) -> Option<String> + use<> {
        let home = self.path().to_string_lossy().into_owned();
        move |key: &str| (key == "HOME").then(|| home.clone())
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
fn launch_injects_settings_and_submits_the_initial_prompt() {
    let argv = Home::new()
        .agy()
        .launch(&spec().with_prompt("-fix the bug"));
    let (_, rest) = settings_and_rest(&argv.args);
    assert_eq!(rest, strings(&["-i", "-fix the bug"]));
}

#[test]
fn launch_without_a_prompt_only_injects_settings() {
    let argv = Home::new().agy().launch(&spec());
    assert_eq!(settings_and_rest(&argv.args).1, Vec::<String>::new());
}

#[test]
fn agy_picks_the_conversation_id_itself() {
    assert_eq!(Home::new().agy().launch_conversation(&spec()), None);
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
    assert_eq!(settings["trustedWorkspaces"], json!([WORKTREE]));
    assert_eq!(settings["notifications"], json!(false));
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
fn resume_continues_the_conversation_with_the_same_settings_and_no_prompt() {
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
    assert_eq!(rest, strings(&["--conversation", conversation.as_str()]));
}

#[test]
fn the_users_statusline_is_read_from_agys_settings() {
    let home = Home::with_settings(
        r#"{"statusLine": {"type": "command", "command": "my-status --short"}}"#,
    );
    assert_eq!(
        home.agy()
            .user_statusline_command(Path::new(WORKTREE), &home.lookup()),
        Some("my-status --short".into())
    );
}

#[test]
fn without_a_user_statusline_orch_prints_its_own() {
    let home = Home::with_settings(r#"{"permissions": {}}"#);
    assert_eq!(
        home.agy()
            .user_statusline_command(Path::new(WORKTREE), &home.lookup()),
        None
    );
}

fn tap(name: &str) -> String {
    std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("tests/fixtures/agy/taps/{name}.json")),
    )
    .unwrap()
}

#[test]
fn a_tap_reports_the_conversation_agy_is_in() {
    assert_eq!(
        Agy::default().map_tap(&tap("working")),
        Ok(vec![AgentEvent::ConversationChanged {
            id: ConversationId("607966c7-e574-4c6a-8c08-47602ba08868".into())
        }])
    );
}

#[test]
fn a_tap_before_the_first_prompt_reports_nothing() {
    assert_eq!(Agy::default().map_tap(&tap("authenticating")), Ok(vec![]));
}

#[test]
fn a_malformed_tap_is_an_error() {
    assert!(Agy::default().map_tap("{").is_err());
}

#[test]
fn the_sandbox_lets_agy_keep_its_state_but_not_change_its_config() {
    let home = Home::new();
    let needs = home.agy().sandbox_needs(&home.lookup());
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
fn a_sandboxed_launch_needs_agys_file_token() {
    let home = Home::new();
    let refused = home.agy().prepare_sandbox(&home.lookup()).unwrap_err();
    assert!(refused.contains("antigravity-oauth-token"), "{refused}");
    assert!(
        refused.contains("AGY_CLI_FORCE_FILE_TOKEN_STORAGE=1"),
        "{refused}"
    );

    home.seed(".gemini/antigravity-cli/antigravity-oauth-token", "{}");
    assert_eq!(home.agy().prepare_sandbox(&home.lookup()), Ok(()));
}
