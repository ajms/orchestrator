use std::path::Path;

use orch_agent::{AgentAdapter, Agy, GuardAnswer};
use orch_core::AgentEvent;
use serde_json::{Value, json};

const WORKTREE: &str = "<probe>/ws1";

fn fixture(name: &str) -> String {
    std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("tests/fixtures/agy/hooks/{name}.json")),
    )
    .unwrap()
}

fn with_tool(name: &str, tool: &str) -> String {
    let mut payload: Value = serde_json::from_str(&fixture(name)).unwrap();
    payload["toolCall"]["name"] = json!(tool);
    payload.to_string()
}

fn guard_check(payload: &str) -> Option<(String, Value, Option<String>)> {
    Agy::default()
        .map_hook(payload)
        .unwrap()
        .into_iter()
        .find_map(|event| match event {
            AgentEvent::GuardCheck {
                tool,
                input_json,
                cwd,
            } => Some((tool, serde_json::from_str(&input_json).unwrap(), cwd)),
            _ => None,
        })
}

fn answer(answer: GuardAnswer) -> Value {
    let output = Agy::default()
        .guard_answer(&answer)
        .expect("agy always gets an explicit decision");
    serde_json::from_str(&output).unwrap()
}

#[test]
fn run_command_is_guarded_as_the_shell_command_it_runs() {
    assert_eq!(
        guard_check(&fixture("run-command")),
        Some((
            "Bash".into(),
            json!({"command": "touch b.txt"}),
            Some(WORKTREE.into())
        ))
    );
}

#[test]
fn every_tool_that_writes_a_file_is_guarded_as_a_write_to_its_path() {
    for tool in [
        "write_file",
        "write_to_file",
        "edit_file",
        "replace_file_content",
        "multi_replace_file_content",
        "sed_file",
        "notebook_edit",
    ] {
        assert_eq!(
            guard_check(&with_tool("edit-file", tool)),
            Some((
                "Write".into(),
                json!({"file_path": format!("{WORKTREE}/a.txt")}),
                Some(WORKTREE.into())
            )),
            "{tool}"
        );
    }
}

#[test]
fn a_subagents_tool_calls_are_guarded_too() {
    assert_eq!(
        guard_check(&fixture("subagent-pre-tool-use")).map(|(tool, input, _)| (tool, input)),
        Some((
            "Write".into(),
            json!({"file_path": format!("{WORKTREE}/sub.txt")})
        ))
    );
}

#[test]
fn only_calls_the_guard_checks_wait_for_orchs_answer() {
    let agy = Agy::default();
    for name in ["run-command", "edit-file", "subagent-pre-tool-use"] {
        assert!(agy.is_guard_payload(&fixture(name)), "{name}");
    }
    for name in ["read-file", "ask-question", "post-tool-use", "stop"] {
        assert!(!agy.is_guard_payload(&fixture(name)), "{name}");
        assert_eq!(guard_check(&fixture(name)), None, "{name}");
    }
}

#[test]
fn a_call_orch_lets_through_is_left_to_agys_own_permissions() {
    assert_eq!(answer(GuardAnswer::Proceed), json!({"decision": "ask"}));
}

#[test]
fn a_denial_reaches_agy_with_its_reason() {
    assert_eq!(
        answer(GuardAnswer::Deny {
            reason: "denied by the user".into()
        }),
        json!({"decision": "deny", "reason": "denied by the user"})
    );
}

#[test]
fn a_call_orch_could_not_check_is_denied_with_why() {
    let denied = answer(GuardAnswer::Ask);
    assert_eq!(denied["decision"], "deny");
    assert!(
        denied["reason"].as_str().unwrap().contains("orch"),
        "{denied}"
    );
}

#[test]
fn a_subagent_on_its_own_branch_is_refused_with_the_workspaces_to_use_instead() {
    let agy = Agy::default();
    let reason = agy
        .guard_refusal(&fixture("invoke-subagent-branch"))
        .expect("a branch subagent is refused");
    assert!(
        reason.contains("share") && reason.contains("inherit"),
        "{reason}"
    );
    assert!(agy.is_guard_payload(&fixture("invoke-subagent-branch")));
    assert_eq!(agy.guard_refusal(&fixture("invoke-subagent")), None);
    assert_eq!(agy.guard_refusal(&fixture("run-command")), None);
}
