use std::path::{Path, PathBuf};
use std::time::Duration;

use orch_agent::{AgentAdapter, Agy, Argv, DraftResult, DraftSpec, RunOutput};
use orch_core::ConversationId;
use serde_json::Value;

const LIVE: &str = "607966c7-e574-4c6a-8c08-47602ba08868";
const DRAFTED: &str = "ab45db98-6c4c-40d7-8219-e5d9974ebb83";
const DRAFT: &str = "Add a.txt\n";
const WORKTREE: &str = "/repos/app/.orchestrator/worktrees/fix";

fn agy() -> Agy {
    agy_at(PathBuf::from("/home/dev"))
}

fn agy_at(home: PathBuf) -> Agy {
    Agy {
        program: "/opt/agy".into(),
        home: Some(home),
    }
}

fn spec(timeout: Duration) -> DraftSpec {
    DraftSpec {
        timeout,
        ..DraftSpec::new(Some(ConversationId(LIVE.into())), WORKTREE)
    }
}

fn flag<'a>(args: &'a [String], name: &str) -> Option<&'a str> {
    args.iter()
        .position(|arg| arg == name)
        .and_then(|at| args.get(at + 1))
        .map(String::as_str)
}

fn print(name: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/agy/print");
    std::fs::read_to_string(path.join(name)).unwrap()
}

fn read(stdout: &str, status: i32, stderr: &str) -> DraftResult {
    agy().read_draft(&RunOutput {
        status: Some(status),
        stdout: stdout.into(),
        stderr: stderr.into(),
    })
}

fn cleanup(conversation: &str) -> Option<Result<Argv, String>> {
    Some(Ok(Argv {
        program: "/opt/agy".into(),
        args: ["conversations", "clean", "--yes", conversation]
            .map(String::from)
            .into(),
    }))
}

#[test]
fn an_agy_draft_is_a_fresh_print_run_in_the_default_mode_outside_the_sessions_conversation_and_hooks()
 {
    let run = agy()
        .draft(&spec(Duration::from_secs(180)), &|_| None)
        .unwrap()
        .expect("agy drafts");

    assert_eq!(run.argv.program, "/opt/agy");
    let args = &run.argv.args;
    assert_eq!(flag(args, "-p"), Some(""));
    assert_eq!(flag(args, "--input-format"), Some("stream-json"));
    assert_eq!(flag(args, "--output-format"), Some("stream-json"));
    for absent in [
        "--mode",
        "--conversation",
        "--add-dir",
        "-i",
        "--dangerously-skip-permissions",
    ] {
        assert!(
            !args.iter().any(|arg| arg == absent),
            "{absent} in {args:?}"
        );
    }
    assert!(!args.iter().any(|arg| arg.contains(LIVE)), "{args:?}");
    let settings: Value = serde_json::from_str(flag(args, "--settings").unwrap()).unwrap();
    assert_eq!(settings["trustedWorkspaces"], serde_json::json!([WORKTREE]));
    assert!(settings.get("statusLine").is_none(), "{settings}");
    assert!(run.pipe_base_diff);
}

#[test]
fn an_agy_draft_runs_strict_with_the_users_deny_rules_but_none_of_their_allow_rules() {
    let home = tempfile::tempdir().unwrap();
    let state = home.path().join(".gemini/antigravity-cli");
    std::fs::create_dir_all(&state).unwrap();
    std::fs::write(
        state.join("settings.json"),
        r#"{"permissions": {"allow": ["command(git)"], "deny": ["command(rm)"], "ask": ["command(curl)"]}}"#,
    )
    .unwrap();

    for agy in [agy_at(home.path().into()), agy()] {
        let run = agy.draft(&spec(Duration::from_secs(180)), &|_| None);

        let args = run.unwrap().unwrap().argv.args;
        let settings: Value = serde_json::from_str(flag(&args, "--settings").unwrap()).unwrap();
        assert_eq!(settings["toolPermission"], "strict");
        assert_eq!(settings["permissions"]["allow"], serde_json::json!([]));
        assert!(settings["permissions"].get("ask").is_none(), "{settings}");
        let deny = &settings["permissions"]["deny"];
        match agy.home.as_deref() == Some(home.path()) {
            true => assert_eq!(deny, &serde_json::json!(["command(rm)"])),
            false => assert_eq!(deny, &serde_json::json!([])),
        }
    }
}

#[test]
fn an_agy_draft_is_the_same_run_whether_or_not_the_sessions_conversation_is_known() {
    let known = spec(Duration::from_secs(180));
    let unknown = DraftSpec {
        conversation: None,
        ..known.clone()
    };

    assert_eq!(
        agy().draft(&unknown, &|_| None),
        agy().draft(&known, &|_| None)
    );
}

#[test]
fn agy_gives_up_on_a_draft_before_the_daemon_kills_it() {
    for daemon in [Duration::from_secs(180), Duration::from_millis(1500)] {
        let run = agy().draft(&spec(daemon), &|_| None).unwrap().unwrap();

        let limit = flag(&run.argv.args, "--print-timeout").expect("a print timeout");
        let millis: u64 = limit.strip_suffix("ms").unwrap().parse().unwrap();
        assert!(millis > 0, "{limit} waits forever");
        assert!(
            Duration::from_millis(millis) < daemon,
            "{limit} for {daemon:?}"
        );
    }
}

#[test]
fn the_draft_instruction_and_base_diff_go_in_as_one_stream_json_user_line() {
    let input = "Write a commit message.\n\nDiff:\n+\"quoted\"\t\\ line\n";

    let line = agy().draft_input(input);

    let (json, rest) = line.split_once('\n').expect("one line");
    assert_eq!(rest, "");
    let message: Value = serde_json::from_str(json).unwrap();
    assert_eq!(message["event"], "user");
    assert_eq!(message["message"]["content"], input);
}

#[test]
fn the_draft_is_the_final_results_response_and_its_one_shot_conversation_is_cleaned() {
    for (fixture, conversation, response) in [
        ("draft.jsonl", DRAFTED, DRAFT),
        ("plan-mode.jsonl", LIVE, "Reply with the word ok.\n"),
    ] {
        let drafted = read(&print(fixture), 0, "");

        assert_eq!(drafted.text, Ok(response.into()), "{fixture}");
        assert_eq!(drafted.cleanup, cleanup(conversation), "{fixture}");
    }
}

#[test]
fn a_failed_timed_out_or_empty_draft_is_an_error_and_still_cleaned() {
    for (fixture, status, stderr, expected) in [
        (
            "error.jsonl",
            3,
            "AGY_ERROR: {\"message\":\"model unavailable\"}",
            "model unavailable: RESOURCE_EXHAUSTED",
        ),
        ("timeout.jsonl", 3, "", "timed out"),
        ("draft.jsonl", 3, "AGY_ERROR: {\"code\":13}", "AGY_ERROR"),
        ("denied.jsonl", 0, "", "Bash"),
    ] {
        let drafted = read(&print(fixture), status, stderr);

        let error = drafted.text.expect_err(fixture);
        assert!(error.contains(expected), "{fixture}: {error}");
        assert!(drafted.cleanup.is_some(), "{fixture}");
    }
}

#[test]
fn a_draft_that_never_started_a_conversation_is_an_error_with_nothing_to_clean() {
    let drafted = read("", 1, "Error: --settings: unknown setting \"bogusKey\"");

    let error = drafted.text.unwrap_err();
    assert!(error.contains("unknown setting"), "{error}");
    assert_eq!(drafted.cleanup, None);
}

#[test]
fn a_draft_conversation_id_that_is_not_a_uuid_is_never_cleaned() {
    for id in [
        "--all",
        "-ab45db98-6c4c-40d7-8219-e5d9974ebb8",
        "fake-draft",
        "ab45db98-6c4c-40d7-8219-e5d9974ebb8",
        "ab45db98-6c4c-40d7-8219-e5d9974ebb83 --all",
        "ab45db98+6c4c-40d7-8219-e5d9974ebb83",
        "zb45db98-6c4c-40d7-8219-e5d9974ebb83",
    ] {
        let stdout = print("draft.jsonl").replace(DRAFTED, id);

        let drafted = read(&stdout, 0, "");

        assert_eq!(drafted.text, Ok(DRAFT.into()), "{id}");
        let skipped = drafted.cleanup.expect(id).expect_err(id);
        assert!(skipped.contains(id), "{skipped}");
    }
}
