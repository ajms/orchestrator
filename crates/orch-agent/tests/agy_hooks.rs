use std::path::Path;

use orch_agent::{AgentAdapter, Agy, GUARD_WAIT, LaunchSpec, Preset, ProfileRender};
use orch_core::{
    AgentEvent, ConversationId, FailureKind, PermissionMode, SessionId, SubagentId, SubagentOutcome,
};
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

fn hook_without_guard_checks(name: &str) -> Vec<AgentEvent> {
    hook(name)
        .into_iter()
        .filter(|event| !matches!(event, AgentEvent::GuardCheck { .. }))
        .collect()
}

fn all_tap_events(name: &str) -> Vec<AgentEvent> {
    Agy::default().map_tap(&fixture("taps", name)).unwrap()
}

fn tap(name: &str) -> Vec<AgentEvent> {
    all_tap_events(name)
        .into_iter()
        .filter(|event| {
            !matches!(
                event,
                AgentEvent::ModeChanged { .. } | AgentEvent::UsageSample(_)
            )
        })
        .collect()
}

fn tapped_mode(name: &str) -> Option<PermissionMode> {
    all_tap_events(name)
        .into_iter()
        .find_map(|event| match event {
            AgentEvent::ModeChanged { mode } => Some(mode),
            _ => None,
        })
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
        ("stop-waiting-on-subagent", vec![AgentEvent::TurnContinues]),
        (
            "stop-error",
            vec![AgentEvent::Failed {
                kind: FailureKind::RateLimited,
            }],
        ),
    ];
    for (name, events) in cases {
        assert_eq!(hook_without_guard_checks(name), events, "{name}");
    }
}

const CHILD: &str = "1d1ad019-d431-4d3c-9480-f0f69995ee39";

fn subagent_run() -> Vec<String> {
    let run = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/agy/hooks/subagent-run.jsonl"),
    )
    .unwrap();
    run.lines().map(String::from).collect()
}

#[test]
fn a_subagent_run_is_its_own_row_and_never_ends_the_sessions_turn() {
    let child = || Some(SubagentId(CHILD.into()));
    let events: Vec<AgentEvent> = subagent_run()
        .iter()
        .flat_map(|payload| Agy::default().map_hook(payload).unwrap())
        .filter(|event| {
            !matches!(
                event,
                AgentEvent::RunningIn { .. } | AgentEvent::GuardCheck { .. }
            )
        })
        .collect();
    assert_eq!(
        events,
        [
            AgentEvent::ToolStarted {
                tool: "invoke_subagent".into(),
                subagent: None,
            },
            AgentEvent::ToolFinished {
                tool: "invoke_subagent".into(),
                subagent: None,
            },
            AgentEvent::SubagentSeen {
                id: SubagentId(CHILD.into()),
            },
            AgentEvent::TurnContinues,
            AgentEvent::ToolStarted {
                tool: "write_file".into(),
                subagent: child(),
            },
            AgentEvent::ToolFinished {
                tool: "write_file".into(),
                subagent: child(),
            },
            AgentEvent::ToolStarted {
                tool: "send_message".into(),
                subagent: child(),
            },
            AgentEvent::ToolFinished {
                tool: "send_message".into(),
                subagent: child(),
            },
            AgentEvent::SubagentFinished {
                id: SubagentId(CHILD.into()),
                outcome: SubagentOutcome::default(),
            },
        ]
    );
    assert_eq!(hook("stop-after-subagent"), [AgentEvent::TurnEnded]);
}

#[test]
fn a_subagent_that_stopped_on_an_error_is_errored_without_failing_the_session() {
    assert_eq!(
        hook("subagent-stop-error"),
        [AgentEvent::SubagentFinished {
            id: SubagentId(CHILD.into()),
            outcome: SubagentOutcome {
                errored: true,
                failure: Some("model request failed: 503 Service Unavailable".into()),
                ..SubagentOutcome::default()
            },
        }]
    );
}

#[test]
fn a_stop_with_an_error_fails_the_root_and_errors_a_subagent_alike() {
    let with_error_only = |name: &str| {
        let mut stop: Value = serde_json::from_str(&fixture("hooks", name)).unwrap();
        stop["terminationReason"] = "NO_TOOL_CALL".into();
        stop["error"] = "model call failed: 429 Too Many Requests".into();
        Agy::default().map_hook(&stop.to_string()).unwrap()
    };
    assert!(
        with_error_only("stop").contains(&AgentEvent::Failed {
            kind: FailureKind::RateLimited
        }),
        "the root"
    );
    assert!(
        matches!(
            &with_error_only("subagent-stop-error")[..],
            [AgentEvent::SubagentFinished { outcome, .. }] if outcome.errored
        ),
        "a Subagent"
    );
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
fn taps_report_the_mode_the_user_cycled_to_once_agy_is_up() {
    assert_eq!(tapped_mode("plan-mode"), Some(PermissionMode::Plan));
    assert_eq!(
        tapped_mode("accept-edits-mode"),
        Some(PermissionMode::AcceptEdits)
    );
    for name in ["idle", "working", "permission"] {
        assert_eq!(tapped_mode(name), Some(PermissionMode::Default), "{name}");
    }
    assert_eq!(tapped_mode("authenticating"), None);
}

#[test]
fn a_tap_with_a_null_conversation_id_still_reports_its_state() {
    let mut idle: Value = serde_json::from_str(&fixture("taps", "idle")).unwrap();
    idle["conversation_id"] = Value::Null;
    idle["subagents"] = json!([{ "status": null }]);
    let events = Agy::default().map_tap(&idle.to_string()).unwrap();
    assert!(events.contains(&AgentEvent::TurnEnded), "{events:?}");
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
    let mut hooks = worktree.hooks_file();
    let guard = hooks["orch"]["PreToolUse"][0]["hooks"][0]
        .as_object_mut()
        .unwrap()
        .remove("timeout");
    assert_eq!(
        hooks,
        json!({"orch": {
            "SessionStart": orch,
            "PreInvocation": orch,
            "PostInvocation": orch,
            "Stop": orch,
            "PreToolUse": per_tool,
            "PostToolUse": per_tool,
        }})
    );
    let timeout = guard.and_then(|timeout| timeout.as_u64()).unwrap_or(0);
    assert!(
        timeout > GUARD_WAIT.as_secs(),
        "agy gives up on orch's Guard after {timeout}s, before orch does"
    );
}
