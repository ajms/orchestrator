use std::path::Path;

use orch_agent::{AgentAdapter, Agy, LaunchSpec, Preset, ProfileRender};
use orch_core::{AgentEvent, ConversationId, FailureKind, SessionId};
use serde_json::{Value, json};

const SESSION: &str = "5f0c6a52-6a3e-4d3b-9d7e-0b1f8c1e2a90";
const ROOT: &str = "607966c7-e574-4c6a-8c08-47602ba08868";

fn fixture(kind: &str, name: &str) -> String {
    std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join(format!("tests/fixtures/agy/{kind}/{name}.json")),
    )
    .unwrap()
}

fn hook_and_cwd(name: &str) -> Vec<AgentEvent> {
    Agy::default().map_hook(&fixture("hooks", name)).unwrap()
}

fn hook(name: &str) -> Vec<AgentEvent> {
    hook_and_cwd(name)
        .into_iter()
        .filter(|event| !matches!(event, AgentEvent::RunningIn { .. }))
        .collect()
}

fn tap(name: &str) -> Vec<AgentEvent> {
    Agy::default().map_tap(&fixture("taps", name)).unwrap()
}

fn conversation(id: &str) -> AgentEvent {
    AgentEvent::ConversationChanged {
        id: ConversationId(id.into()),
    }
}

#[test]
fn hooks_report_the_turn_of_the_root_conversation() {
    let tool = |name: &str| name.to_string();
    let cases = [
        ("session-start", vec![conversation(ROOT)]),
        ("pre-invocation", vec![AgentEvent::PromptSubmitted]),
        ("pre-invocation-continued", vec![]),
        ("post-invocation", vec![]),
        (
            "pre-tool-use",
            vec![AgentEvent::ToolStarted {
                tool: tool("write_file"),
                subagent: None,
            }],
        ),
        (
            "post-tool-use",
            vec![AgentEvent::ToolFinished {
                tool: tool("write_file"),
                subagent: None,
            }],
        ),
        ("ask-question", vec![AgentEvent::QuestionAsked]),
        ("stop", vec![AgentEvent::TurnEnded]),
        ("stop-waiting-on-subagent", vec![]),
        (
            "stop-error",
            vec![AgentEvent::Failed {
                kind: FailureKind::RateLimited,
            }],
        ),
    ];
    for (name, events) in cases {
        assert_eq!(hook(name), events, "{name}");
    }
}

#[test]
fn a_subagents_hooks_report_nothing_yet() {
    for name in [
        "subagent-session-start",
        "subagent-pre-tool-use",
        "subagent-stop",
    ] {
        assert_eq!(hook(name), vec![], "{name}");
    }
}

#[test]
fn every_root_hook_first_reports_where_agy_runs() {
    for (name, cwd) in [
        ("session-start-in-worktree", "<probe>/ws1"),
        ("pre-tool-use", "<probe>/ws1"),
        ("session-start-outside-worktree", "<probe>/extra"),
        ("pre-tool-use-outside-worktree", "<probe>/extra"),
    ] {
        assert_eq!(
            hook_and_cwd(name).first(),
            Some(&AgentEvent::RunningIn { cwd: cwd.into() }),
            "{name}"
        );
    }
}

#[test]
fn a_malformed_hook_is_an_error() {
    assert!(Agy::default().map_hook("{").is_err());
}

#[test]
fn taps_report_what_no_hook_sees() {
    let cases = [
        ("authenticating", vec![]),
        ("ready", vec![AgentEvent::TurnEnded]),
        (
            "working",
            vec![conversation(ROOT), AgentEvent::PromptSubmitted],
        ),
        (
            "forked",
            vec![
                conversation("3f1d2b8e-9a4c-4e7b-b6d5-1c2e3f4a5b6c"),
                AgentEvent::PromptSubmitted,
            ],
        ),
        (
            "permission",
            vec![conversation(ROOT), AgentEvent::PermissionRequested],
        ),
        (
            "question",
            vec![conversation(ROOT), AgentEvent::PromptSubmitted],
        ),
        ("idle", vec![conversation(ROOT), AgentEvent::TurnEnded]),
        (
            "titled",
            vec![
                conversation(ROOT),
                AgentEvent::TurnEnded,
                AgentEvent::TitleChanged {
                    title: "Reply With Ok".into(),
                },
            ],
        ),
    ];
    for (name, events) in cases {
        assert_eq!(tap(name), events, "{name}");
    }
}

#[test]
fn a_malformed_tap_is_an_error() {
    assert!(Agy::default().map_tap("{").is_err());
}

#[test]
fn agy_idle_while_its_subagent_runs_has_not_ended_the_turn() {
    let parent = "d5510a79-bb8d-4e04-b508-2c4aeb339d4c";
    assert_eq!(
        tap("subagent-working"),
        vec![conversation(parent), AgentEvent::PromptSubmitted]
    );
    assert_eq!(tap("subagent-idle"), vec![conversation(parent)]);
}

struct Worktree(tempfile::TempDir);

impl Worktree {
    fn new() -> Self {
        Self(tempfile::tempdir().unwrap())
    }

    fn render(&self) -> Result<(), String> {
        let render = ProfileRender {
            env: &[],
            worktree: self.0.path(),
            conversation: None,
            launch: &LaunchSpec::new(
                SessionId(SESSION.into()),
                "/opt/orch/bin/orch",
                Preset::inherit(),
            ),
        };
        Agy::default().render_profile(&|_| None, &render)
    }

    fn hooks_file(&self) -> Value {
        let path = self.0.path().join(".orch-agy/.agents/hooks.json");
        serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
    }
}

#[test]
fn every_hook_event_runs_orch_hook_for_the_session() {
    let worktree = Worktree::new();
    worktree.render().unwrap();
    let orch = json!([{
        "type": "command",
        "command": format!("'/opt/orch/bin/orch' hook --agent agy --session '{SESSION}'"),
    }]);
    let per_tool = json!([{"matcher": "*", "hooks": orch}]);
    assert_eq!(
        worktree.hooks_file(),
        json!({"orch": {
            "SessionStart": orch,
            "PreInvocation": orch,
            "PostInvocation": orch,
            "Stop": orch,
            "PreToolUse": per_tool,
            "PostToolUse": per_tool,
        }})
    );
}
