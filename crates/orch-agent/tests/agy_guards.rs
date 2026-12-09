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

fn calling(tool: &str, args: Value) -> String {
    let mut payload: Value = serde_json::from_str(&fixture("edit-file")).unwrap();
    payload["toolCall"]["name"] = json!(tool);
    payload["toolCall"]["args"] = args;
    payload.to_string()
}

fn refused(payload: &str) -> String {
    let agy = Agy::default();
    assert!(agy.is_guard_payload(payload), "{payload}");
    agy.guard_refusal(payload)
        .unwrap_or_else(|| panic!("not refused: {payload}"))
}

#[test]
fn a_write_is_guarded_whichever_argument_names_its_file() {
    for key in ["Path", "TargetFile", "AbsolutePath", "File", "FilePath"] {
        let payload = calling("write_to_file", json!({key: "/elsewhere/a.txt"}));
        assert_eq!(Agy::default().guard_refusal(&payload), None, "{key}");
        assert_eq!(
            guard_check(&payload).map(|(tool, input, _)| (tool, input)),
            Some(("Write".into(), json!({"file_path": "/elsewhere/a.txt"}))),
            "{key}"
        );
    }
}

#[test]
fn a_guarded_tool_whose_arguments_orch_cannot_read_is_denied_naming_the_tool() {
    for (tool, args) in [
        (
            "replace_file_content",
            json!({"Target": "a", "Replacement": "b"}),
        ),
        (
            "write_to_file",
            json!({"Path": "a.txt", "TargetFile": "/etc/passwd"}),
        ),
        ("run_command", json!({"Command": "git push origin main"})),
        ("send_command_input", json!({"Keys": "git push\n"})),
    ] {
        let reason = refused(&calling(tool, args));
        assert!(reason.contains(tool), "{tool}: {reason}");
    }
}

#[test]
fn typing_into_a_running_command_is_guarded_as_a_shell_command() {
    let payload = calling(
        "send_command_input",
        json!({"CommandId": "c1", "Input": "git push origin main\n"}),
    );
    assert_eq!(Agy::default().guard_refusal(&payload), None);
    assert_eq!(
        guard_check(&payload).map(|(tool, input, _)| (tool, input)),
        Some(("Bash".into(), json!({"command": "git push origin main\n"})))
    );
}

#[test]
fn every_subagent_tool_is_refused_a_branch_workspace() {
    for (tool, args) in [
        (
            "define_subagent",
            json!({"Name": "x", "Workspace": "branch"}),
        ),
        (
            "manage_subagents",
            json!({"Subagents": [{"Name": "x", "Workspace": "branch"}]}),
        ),
        (
            "invoke_subagent",
            json!({"Prompt": "p", "Workspace": "Branch"}),
        ),
    ] {
        let reason = refused(&calling(tool, args.clone()));
        assert!(reason.contains("share"), "{tool} {args}: {reason}");
    }
}

#[test]
fn subagents_not_asking_for_a_branch_workspace_are_allowed() {
    let agy = Agy::default();
    for (tool, args) in [
        (
            "invoke_subagent",
            json!({"Prompt": "p", "TypeName": "self"}),
        ),
        (
            "invoke_subagent",
            json!({"Prompt": "p", "Workspace": "inherit"}),
        ),
        (
            "define_subagent",
            json!({"Name": "x", "Workspace": "share"}),
        ),
        ("manage_subagents", json!({"Subagents": [{"Name": "x"}]})),
    ] {
        assert_eq!(
            agy.guard_refusal(&calling(tool, args.clone())),
            None,
            "{tool} {args}"
        );
    }
}

#[test]
fn tools_that_run_code_orch_cannot_see_are_denied_naming_the_tool() {
    for tool in ["run_workflow", "schedule", "notebook_execution"] {
        let reason = refused(&calling(tool, json!({"Name": "deploy"})));
        assert!(reason.contains(tool), "{tool}: {reason}");
    }
}

#[test]
fn a_pre_tool_use_orch_cannot_read_is_denied() {
    let mut no_call: Value = serde_json::from_str(&fixture("run-command")).unwrap();
    no_call.as_object_mut().unwrap().remove("toolCall");
    let mut unnamed: Value = serde_json::from_str(&fixture("run-command")).unwrap();
    unnamed["toolCall"]["name"] = json!(7);
    for payload in [
        no_call.to_string(),
        unnamed.to_string(),
        "not json".into(),
        String::new(),
    ] {
        assert!(refused(&payload).contains("orch"), "{payload}");
    }
}
