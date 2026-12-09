use orch_core::TranscriptEntry;
use orch_protocol::{
    AgentStateView as State, CreateSession, GuardChoice, GuardKindView, PhaseView, Reply, Request,
    SubagentStateView,
};

use crate::bwrap::bwrap_runs;
use crate::common::*;

const AGY: &str = "[defaults.agent]\nname = \"agy\"\n";
const TOKEN: &str = "home/.gemini/antigravity-cli/antigravity-oauth-token";
const SETTINGS: &str = "home/.gemini/antigravity-cli/settings.json";
const CONVERSATION: &str = "607966c7-e574-4c6a-8c08-47602ba08868";
const FORKED: &str = "3f1d2b8e-9a4c-4e7b-b6d5-1c2e3f4a5b6c";

fn agy_env() -> Env {
    agy_env_with("")
}

fn agy_env_with(config: &str) -> Env {
    let env = Env::new();
    let orch = env!("CARGO_BIN_EXE_orch");
    env.write_config(&format!(
        "{AGY}{config}[defaults.agents.agy]\nbinary = {orch:?}\nargs = [\"fake-agent\", \"--\"]\n"
    ));
    env
}

fn signed_in(env: &Env) {
    let token = env.path(TOKEN);
    std::fs::create_dir_all(token.parent().unwrap()).unwrap();
    std::fs::write(token, "{}").unwrap();
}

#[tokio::test]
async fn an_agy_session_resumes_the_conversation_and_mode_its_statusline_last_reported() {
    let env = agy_env();
    signed_in(&env);
    let _daemon = env.start_daemon().await;
    let mut client = env.client().await;
    let repo = env.repo("app");
    let create = CreateSession {
        title: Some("Fix it".into()),
        preset: Some("edits".into()),
        ..CreateSession::new(&repo, "Fix it")
    };
    let id = client.create(create).await;

    let view = client
        .until(&id, "running", |view| view.agent_state.is_some())
        .await;
    assert_eq!(view.agent, "agy");
    assert_eq!(view.conversation, None);
    assert!(
        !env.path(SETTINGS).exists(),
        "orch wrote agy's settings.json"
    );
    let mut pane = env.pane(&id, PANE).await;
    pane.wait_for_text("arg> -i").await;
    pane.wait_for_text("arg> Fix it").await;
    pane.wait_for_text("mode> accept-edits").await;

    for (conversation, reported) in [(CONVERSATION, "the first tap"), (FORKED, "the /fork")] {
        pane.type_line(&format!(
            r#"tap --agent agy {{"agent_state":"working","conversation_id":"{conversation}","cycle_mode":"plan"}}"#
        ))
        .await;
        client
            .until(&id, reported, |view| {
                view.conversation.as_deref() == Some(conversation)
                    && view.mode.as_deref() == Some("plan")
            })
            .await;
    }
    pane.type_line("exit 0").await;
    client
        .until(&id, "Exited", |view| {
            view.agent_state == Some(State::Exited)
        })
        .await;

    let resumed = client
        .request(Request::Resume {
            session: id.clone(),
        })
        .await;
    assert_eq!(resumed, Ok(Reply::Done));
    client
        .until(&id, "running again", |view| {
            view.phase == PhaseView::Active && view.holder_pid.is_some()
        })
        .await;
    let mut pane = env.pane(&id, PANE).await;
    pane.wait_for_text(&format!("conversation> {FORKED}")).await;
    pane.wait_for_text("mode> plan").await;
    pane.type_line("print announced").await;
    pane.wait_for_text("announced").await;
    assert!(!pane.text().contains("arg> -i"));
}

#[derive(Clone, Copy)]
enum Report {
    Hook,
    Tap,
}

impl Report {
    fn command(self) -> &'static str {
        match self {
            Report::Hook => "hook",
            Report::Tap => "tap",
        }
    }

    fn fixture(self, name: &str) -> String {
        let dir = match self {
            Report::Hook => "hooks",
            Report::Tap => "taps",
        };
        std::fs::read_to_string(format!(
            "{}/../orch-agent/tests/fixtures/agy/{dir}/{name}.json",
            env!("CARGO_MANIFEST_DIR")
        ))
        .unwrap()
    }
}

const PROBE_WORKTREE: &str = "<probe>/ws1";

fn report(env: &Env, id: &orch_core::SessionId, via: Report, payload: &str) {
    use std::io::Write;
    let mut child = env
        .orch()
        .args([via.command(), "--agent", "agy", "--session", id.as_str()])
        .env("ORCH_HOLDER_SOCKET", env.holder_socket(id))
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(payload.as_bytes())
        .unwrap();
    assert!(child.wait().unwrap().success());
}

#[tokio::test]
async fn what_only_agys_statusline_shows_reaches_the_session_even_right_after_a_hook() {
    let env = agy_env();
    signed_in(&env);
    let _daemon = env.start_daemon().await;
    let mut client = env.client().await;
    let repo = env.repo("app");
    let id = client.create(CreateSession::new(&repo, "Fix it")).await;
    let view = client
        .until(&id, "running", |view| view.holder_pid.is_some())
        .await;
    assert!(view.worktree.join(".orch-agy/.agents/hooks.json").is_file());
    let status = std::process::Command::new("git")
        .arg("-C")
        .arg(&view.worktree)
        .args(["status", "--porcelain"])
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&status.stdout), "");
    let worktree = view.worktree.to_str().unwrap();
    let reported = |via: Report, name: &str| {
        report(
            &env,
            &id,
            via,
            &via.fixture(name).replace(PROBE_WORKTREE, worktree),
        );
    };

    let steps = [
        (Report::Hook, "pre-invocation", State::Working),
        (Report::Tap, "permission", State::NeedsInput),
        (Report::Hook, "post-tool-use", State::Working),
        (Report::Tap, "idle", State::Idle),
        (Report::Hook, "pre-invocation", State::Working),
        (Report::Hook, "stop", State::Idle),
    ];
    for (via, name, state) in steps {
        reported(via, name);
        client
            .until(&id, name, |view| view.agent_state == Some(state))
            .await;
    }

    reported(Report::Tap, "titled");
    client
        .until(&id, "agy's title", |view| {
            view.title.as_deref() == Some("Reply With Ok")
        })
        .await;
    reported(Report::Tap, "working");
    reported(Report::Tap, "subagent-idle");
    let later = client
        .until(&id, "the later tap", |view| {
            view.conversation.as_deref() == Some("d5510a79-bb8d-4e04-b508-2c4aeb339d4c")
        })
        .await;
    assert_eq!(
        later.agent_state,
        Some(State::Idle),
        "a stale tap overrode Stop"
    );
}

const CHILD: &str = "1d1ad019-d431-4d3c-9480-f0f69995ee39";

fn subagent_run() -> Vec<String> {
    std::fs::read_to_string(format!(
        "{}/../orch-agent/tests/fixtures/agy/hooks/subagent-run.jsonl",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap()
    .lines()
    .map(String::from)
    .collect()
}

async fn agy_session<'a>(
    env: &'a Env,
    client: &mut TestClient,
) -> (orch_core::SessionId, impl Fn(&str) + use<'a>) {
    let id = client
        .create(CreateSession::new(env.repo("app"), "Fix it"))
        .await;
    let view = client
        .until(&id, "running", |view| view.holder_pid.is_some())
        .await;
    let worktree = view.worktree.to_string_lossy().into_owned();
    let home = format!("{}/", env.path("home").display());
    let session = id.clone();
    let reported = move |payload: &str| {
        let payload = payload
            .replace(PROBE_WORKTREE, &worktree)
            .replace("~/", &home);
        report(env, &session, Report::Hook, &payload);
    };
    (id, reported)
}

#[tokio::test]
async fn an_agy_subagent_is_a_row_with_its_role_and_a_live_transcript_while_its_session_works() {
    let env = agy_env();
    signed_in(&env);
    let _daemon = env.start_daemon().await;
    let mut client = env.client().await;
    let (id, reported) = agy_session(&env, &mut client).await;

    for payload in subagent_run() {
        reported(&payload);
    }
    let view = client
        .until(&id, "the Subagent done", |view| {
            view.subagents.iter().any(|subagent| subagent.finished())
        })
        .await;
    let row = &view.subagents[0];
    assert_eq!(
        (
            row.id.as_str(),
            row.agent_type.as_str(),
            row.description.as_str(),
            row.state,
        ),
        (CHILD, "self", "File Creator", SubagentStateView::Done)
    );
    assert_eq!(
        view.agent_state,
        Some(State::Working),
        "agy's Stops before the root is fully idle ended the turn"
    );

    let transcript = env.path(&format!(
        "home/.gemini/antigravity-cli/brain/{CHILD}/.system_generated/logs/transcript_full.jsonl"
    ));
    std::fs::create_dir_all(transcript.parent().unwrap()).unwrap();
    std::fs::copy(
        format!(
            "{}/../orch-agent/tests/fixtures/agy/transcripts/subagent.jsonl",
            env!("CARGO_MANIFEST_DIR")
        ),
        &transcript,
    )
    .unwrap();
    client
        .request(Request::SubscribeSubagent {
            session: id.clone(),
            subagent: CHILD.into(),
        })
        .await
        .unwrap();
    client
        .until_received("the transcript", |client| !client.transcripts.is_empty())
        .await;
    assert_eq!(
        client.transcripts[0].entries.first(),
        Some(&TranscriptEntry::Prompt {
            text: "Create the file sub.txt containing \"pong\", then reply \"pong\".".into()
        })
    );

    reported(&Report::Hook.fixture("stop-after-subagent"));
    client
        .until(&id, "the root fully idle", |view| {
            view.agent_state == Some(State::Idle)
        })
        .await;
}

#[tokio::test]
async fn an_agy_subagent_whose_last_tool_starts_before_its_invocation_returns_is_named_and_can_error()
 {
    let env = agy_env();
    signed_in(&env);
    let _daemon = env.start_daemon().await;
    let mut client = env.client().await;
    let (id, reported) = agy_session(&env, &mut client).await;
    let run = subagent_run();
    let (invoked, child_started, child_tool) = (&run[1], &run[2], &run[5]);

    reported(child_started);
    reported(child_tool);
    reported(invoked);
    client
        .until(&id, "the named Subagent", |view| {
            view.subagents.iter().any(|subagent| {
                subagent.agent_type == "self" && subagent.description == "File Creator"
            })
        })
        .await;

    reported(&Report::Hook.fixture("subagent-stop-error"));
    let view = client
        .until(&id, "the Subagent errored", |view| {
            view.subagents.iter().any(|subagent| subagent.finished())
        })
        .await;
    let row = &view.subagents[0];
    assert_eq!(row.state, SubagentStateView::Errored);
    assert_eq!(
        row.failure.as_deref(),
        Some("model request failed: 503 Service Unavailable")
    );
    assert_ne!(view.agent_state, Some(State::Errored));
}

#[tokio::test]
async fn an_agy_session_shows_its_context_and_tokens_but_no_cost_or_rate_limits() {
    let env = agy_env();
    signed_in(&env);
    let _daemon = env.start_daemon().await;
    let mut client = env.client().await;
    let repo = env.repo("app");
    let id = client.create(CreateSession::new(&repo, "Fix it")).await;
    client
        .until(&id, "running", |view| view.holder_pid.is_some())
        .await;

    report(&env, &id, Report::Tap, &Report::Tap.fixture("quota-used"));
    let tapped = client
        .until(&id, "the context gauge", |view| {
            view.context_used_percent == Some(1.2604713439941406)
        })
        .await;
    assert_eq!(tapped.cost_usd, None);
    report(&env, &id, Report::Tap, &Report::Tap.fixture("plan-mode"));
    let resumed = client
        .until(&id, "the tap without a model", |view| {
            view.mode.as_deref() == Some("plan")
        })
        .await;
    assert_eq!(resumed.context_used_percent, Some(1.2604713439941406));

    let report = match client.request(Request::Usage).await {
        Ok(Reply::Usage(report)) => report,
        other => panic!("usage failed: {other:?}"),
    };
    let [app] = report.per_repo.as_slice() else {
        panic!("one Repo expected: {report:?}");
    };
    assert_eq!(
        (
            app.totals.input_tokens,
            app.totals.output_tokens,
            app.totals.cost_usd
        ),
        (13_217, 1, 0.0)
    );
    settled(&mut client).await;
    assert!(client.rate_limits.is_empty(), "{:?}", client.rate_limits);
}

#[tokio::test]
async fn an_agy_session_running_outside_its_worktree_is_errored_with_where_it_runs() {
    let env = agy_env();
    signed_in(&env);
    let _daemon = env.start_daemon().await;
    let mut client = env.client().await;
    let repo = env.repo("app");
    let id = client.create(CreateSession::new(&repo, "Fix it")).await;
    client
        .until(&id, "running", |view| view.holder_pid.is_some())
        .await;

    let probe = Report::Hook;
    report(&env, &id, probe, &probe.fixture("session-start"));
    let view = client
        .until(&id, "Errored", |view| {
            view.agent_state == Some(State::Errored)
        })
        .await;
    let error = view.error.unwrap_or_default();
    assert!(error.contains(PROBE_WORKTREE), "{error}");
    assert!(error.contains(view.worktree.to_str().unwrap()), "{error}");
    assert_eq!(view.conversation, None);
}

#[tokio::test]
async fn a_sandboxed_agy_session_without_its_file_token_is_refused_with_a_hint() {
    let env = agy_env();
    let _daemon = env.start_daemon().await;
    let mut client = env.client().await;
    let repo = env.repo("app");
    let id = client.create(CreateSession::new(&repo, "Fix it")).await;

    let view = client
        .until(&id, "a refused launch", |view| view.error.is_some())
        .await;
    assert_eq!(view.agent_state, Some(State::Errored));
    let error = view.error.unwrap_or_default();
    assert!(
        error.contains("AGY_CLI_FORCE_FILE_TOKEN_STORAGE=1"),
        "{error}"
    );
}

fn pushing_from(worktree: &std::path::Path) -> String {
    Report::Hook
        .fixture("run-command")
        .replace(PROBE_WORKTREE, worktree.to_str().unwrap())
        .replace("touch b.txt", "git push origin main")
        .trim_end()
        .to_string()
}

fn guard_answer_from_orch_hook(env: &Env, id: &orch_core::SessionId, payload: &str) -> String {
    answer_from_orch_hook(env, id, payload.as_bytes())
}

fn answer_from_orch_hook(env: &Env, id: &orch_core::SessionId, payload: &[u8]) -> String {
    use std::io::Write;
    let mut child = env
        .orch()
        .args(["hook", "--agent", "agy", "--session", id.as_str()])
        .env("ORCH_HOLDER_SOCKET", env.holder_socket(id))
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(payload).unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success());
    String::from_utf8(output.stdout).unwrap()
}

fn decision(output: &str) -> serde_json::Value {
    serde_json::from_str(output.trim()).unwrap_or_else(|_| panic!("not a decision: {output:?}"))
}

#[tokio::test]
async fn a_guarded_agy_command_asks_the_user_and_agy_gets_their_answer() {
    let env = agy_env();
    signed_in(&env);
    let _daemon = env.start_daemon().await;
    let mut client = env.client().await;
    let id = running_session(&env, &mut client, "Guarded").await;
    let view = client
        .until(&id, "held", |view| view.holder_pid.is_some())
        .await;
    let mut pane = env.pane(&id, PANE).await;

    for (choice, answered) in [
        (GuardChoice::AllowOnce, r#"hook> {"decision":"ask"}"#),
        (GuardChoice::Deny, r#"hook> {"decision":"deny","reason":"#),
    ] {
        pane.type_line(&format!(
            "hook --agent agy {}",
            pushing_from(&view.worktree)
        ))
        .await;
        let prompt = client
            .until(&id, "a Guard prompt", |view| !view.guard_prompts.is_empty())
            .await
            .guard_prompts[0]
            .clone();
        assert_eq!(prompt.tool, "Bash");
        assert_eq!(prompt.kind, GuardKindView::BaseBranch);
        let reply = client
            .request(Request::AnswerGuard {
                session: id.clone(),
                guard: prompt.id,
                choice,
            })
            .await;
        assert_eq!(reply, Ok(Reply::Done));
        pane.wait_for_text(answered).await;
        client
            .until(&id, "no Guard prompt", |view| view.guard_prompts.is_empty())
            .await;
    }
}

#[tokio::test]
async fn answering_a_subagents_guard_prompt_lets_the_session_work_again() {
    let env = agy_env();
    signed_in(&env);
    let _daemon = env.start_daemon().await;
    let mut client = env.client().await;
    let (id, reported) = agy_session(&env, &mut client).await;
    let view = client
        .until(&id, "held", |view| view.holder_pid.is_some())
        .await;
    for payload in &subagent_run()[..3] {
        reported(payload);
    }
    let mut pushing: serde_json::Value =
        serde_json::from_str(&pushing_from(&view.worktree)).unwrap();
    pushing["conversationId"] = CHILD.into();
    pushing["rootConversationId"] = "d5510a79-bb8d-4e04-b508-2c4aeb339d4c".into();
    let mut pane = env.pane(&id, PANE).await;
    pane.type_line(&format!("hook --agent agy {pushing}")).await;

    let prompt = client
        .until(&id, "the Subagent's Guard prompt", |view| {
            !view.guard_prompts.is_empty() && view.agent_state == Some(State::NeedsInput)
        })
        .await
        .guard_prompts[0]
        .clone();
    let reply = client
        .request(Request::AnswerGuard {
            session: id.clone(),
            guard: prompt.id,
            choice: GuardChoice::AllowOnce,
        })
        .await;
    assert_eq!(reply, Ok(Reply::Done));
    client
        .until(&id, "Working again", |view| {
            view.agent_state == Some(State::Working)
        })
        .await;
}

#[tokio::test]
async fn with_the_daemon_stopped_a_guarded_agy_call_is_denied() {
    let env = agy_env();
    signed_in(&env);
    let mut daemon = env.start_daemon().await;
    let mut client = env.client().await;
    let id = running_session(&env, &mut client, "Guarded").await;
    let view = client
        .until(&id, "held", |view| view.holder_pid.is_some())
        .await;
    daemon.kill();

    let answer = decision(&guard_answer_from_orch_hook(
        &env,
        &id,
        &pushing_from(&view.worktree),
    ));
    assert_eq!(answer["decision"], "deny", "{answer}");
    assert!(!process_gone(view.holder_pid.unwrap() as i32));
}

#[test]
fn a_subagent_on_its_own_branch_is_refused_before_orch_is_asked() {
    let env = Env::new();
    let id = orch_core::SessionId("5f0c6a52-6a3e-4d3b-9d7e-0b1f8c1e2a90".into());
    let answer = decision(&guard_answer_from_orch_hook(
        &env,
        &id,
        &Report::Hook.fixture("invoke-subagent-branch"),
    ));
    assert_eq!(answer["decision"], "deny", "{answer}");
    assert!(
        answer["reason"]
            .as_str()
            .unwrap_or_default()
            .contains("share"),
        "{answer}"
    );
}

#[test]
fn a_hook_call_orch_hook_cannot_read_is_denied() {
    let env = Env::new();
    let id = orch_core::SessionId("5f0c6a52-6a3e-4d3b-9d7e-0b1f8c1e2a90".into());
    let answer = decision(&answer_from_orch_hook(&env, &id, &[0xff, 0xfe, b'{']));
    assert_eq!(answer["decision"], "deny", "{answer}");
}

#[tokio::test]
async fn the_daemon_log_names_each_preset_rule_agy_launches_without() {
    let env = agy_env_with(
        "[defaults.presets.careful]\nmode = \"default\"\ndeny = [\"Read(.env)\", \"Bash(git push:*)\"]\n",
    );
    signed_in(&env);
    let log = env.path("daemon.log");
    let mut command = env.daemon_command(std::time::Duration::from_secs(600));
    command.stderr(std::fs::File::create(&log).unwrap());
    let _daemon = env.spawn_daemon(&mut command).await;
    let mut client = env.client().await;
    let repo = env.repo("app");
    let create = CreateSession {
        preset: Some("careful".into()),
        ..CreateSession::new(&repo, "Fix it")
    };
    let id = client.create(create).await;
    client
        .until(&id, "held", |view| view.holder_pid.is_some())
        .await;

    let logged = std::fs::read_to_string(&log).unwrap();
    assert!(logged.contains("Read(.env)"), "{logged}");
    assert!(!logged.contains("git push"), "{logged}");
}

const CLEANED: &str = "cleaned-conversations";
const FAKE_DRAFT: &str = "0d5e6f7a-8b9c-4d0e-9f1a-2b3c4d5e6f70\n";

fn agy_with_launch_args() -> Env {
    let env = Env::new();
    let agy = env.path("bin/fake-agy");
    let orch = env!("CARGO_BIN_EXE_orch");
    std::fs::write(
        &agy,
        format!("#!/bin/sh\nexec {orch:?} fake-agent -- \"$@\"\n"),
    )
    .unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&agy, std::fs::Permissions::from_mode(0o755)).unwrap();
    env.write_config(&format!(
        "{AGY}[defaults.agents.agy]\nbinary = {agy:?}\nargs = [\"--model\", \"launch-only\"]\n"
    ));
    signed_in(&env);
    env
}

async fn agy_session_in_conversation(
    env: &Env,
    client: &mut TestClient,
) -> (orch_core::SessionId, std::path::PathBuf) {
    let id = client
        .create(CreateSession::new(env.repo("app"), "Fix it"))
        .await;
    client
        .until(&id, "running", |view| view.holder_pid.is_some())
        .await;
    report(env, &id, Report::Tap, &Report::Tap.fixture("working"));
    let view = client
        .until(&id, "a Conversation", |view| view.conversation.is_some())
        .await;
    (id, view.worktree)
}

async fn agy_draft(client: &mut TestClient, id: &orch_core::SessionId) -> Result<Reply, String> {
    client
        .request(Request::Draft {
            session: id.clone(),
            mode: orch_protocol::LandingMode::Squash,
        })
        .await
        .map_err(|err| match err {
            orch_protocol::RequestError::Refused { message } => message,
            other => format!("{other:?}"),
        })
}

#[tokio::test]
async fn an_agy_draft_reads_its_base_diff_from_a_stream_json_line_and_its_conversation_is_cleaned()
{
    let env = agy_with_launch_args();
    let _daemon = env.start_daemon().await;
    let mut client = env.client().await;
    let (id, worktree) = agy_session_in_conversation(&env, &mut client).await;
    let conversation = client.sessions[&id].conversation.clone();
    commit(&worktree, "committed.txt", "on the branch\n");
    std::fs::write(worktree.join("untracked.txt"), "not yet added\n").unwrap();

    let Ok(Reply::Drafted { title, body }) = agy_draft(&mut client, &id).await else {
        panic!("agy drafts");
    };

    assert_eq!(title, "Drafted from nothing");
    assert!(body.contains("commit message"), "{body}");
    assert!(body.contains("?? untracked.txt"), "{body}");
    assert!(body.contains("+on the branch"), "{body}");
    assert_eq!(
        std::fs::read_to_string(worktree.join(CLEANED)).unwrap(),
        FAKE_DRAFT
    );
    assert_eq!(client.sessions[&id].conversation, conversation);
}

#[tokio::test]
async fn a_failed_agy_draft_is_an_error_and_its_conversation_is_still_cleaned() {
    let env = agy_with_launch_args();
    let _daemon = env.start_daemon().await;
    let mut client = env.client().await;
    let (id, worktree) = agy_session_in_conversation(&env, &mut client).await;
    std::fs::write(worktree.join("note.txt"), "fail the draft\n").unwrap();

    let failed = agy_draft(&mut client, &id).await.unwrap_err();

    assert!(failed.contains("fake-agent cannot draft"), "{failed}");
    assert_eq!(
        std::fs::read_to_string(worktree.join(CLEANED)).unwrap(),
        FAKE_DRAFT
    );
}

#[tokio::test]
async fn an_agy_session_drafts_from_its_base_diff_before_its_conversation_is_known() {
    let env = agy_with_launch_args();
    let _daemon = env.start_daemon().await;
    let mut client = env.client().await;
    let id = client
        .create(CreateSession::new(env.repo("app"), "Fix it"))
        .await;
    let view = client
        .until(&id, "running", |view| view.holder_pid.is_some())
        .await;
    assert_eq!(view.conversation, None);
    commit(&view.worktree, "committed.txt", "on the branch\n");

    let Ok(Reply::Drafted { title, body }) = agy_draft(&mut client, &id).await else {
        panic!("agy drafts");
    };

    assert_eq!(title, "Drafted from nothing");
    assert!(body.contains("+on the branch"), "{body}");
    assert_eq!(
        std::fs::read_to_string(view.worktree.join(CLEANED)).unwrap(),
        FAKE_DRAFT
    );
}

fn real_agy() -> Option<(std::path::PathBuf, std::path::PathBuf)> {
    if std::env::var("ORCH_REAL_AGY").as_deref() != Ok("1") {
        return None;
    }
    let home = std::path::PathBuf::from(std::env::var_os("HOME")?);
    let path = std::env::var_os("PATH")?;
    let agy = std::env::split_paths(&path)
        .map(|dir| dir.join("agy"))
        .find(|agy| agy.is_file())?;
    Some((agy, home))
}

fn copy_signed_in_state(env: &Env, home: &std::path::Path) {
    for file in [
        "antigravity-oauth-token",
        "cache/onboarding.json",
        "settings.json",
    ] {
        let target = env.path("home/.gemini/antigravity-cli").join(file);
        std::fs::create_dir_all(target.parent().unwrap()).unwrap();
        std::fs::copy(home.join(".gemini/antigravity-cli").join(file), target).unwrap();
    }
}

#[tokio::test]
async fn real_agy_runs_its_prompt_in_the_sandbox_and_resumes_the_conversation() {
    let Some((agy, home)) = real_agy() else {
        return;
    };
    if !bwrap_runs() {
        return;
    }
    let env = Env::new();
    env.write_config(&format!("{AGY}[defaults.agents.agy]\nbinary = {agy:?}\n"));
    env.real_bwrap();
    copy_signed_in_state(&env, &home);
    let settings = env.path(SETTINGS);
    let before = std::fs::read(&settings).unwrap();
    let _daemon = env.start_daemon().await;
    let mut client = env.client().await;
    let repo = env.repo("app");
    let id = client
        .create(CreateSession::new(&repo, "Reply with the word ok"))
        .await;

    let started = client
        .until(&id, "agy's first turn to end", |view| {
            view.conversation.is_some() && view.agent_state == Some(State::Idle)
        })
        .await;
    assert_eq!(started.error, None);
    let conversation = started.conversation;

    kill(client.holder_pid(&id).unwrap(), "-KILL");
    client
        .until(&id, "Suspended", |view| view.phase == PhaseView::Suspended)
        .await;
    let resumed = client
        .request(Request::Resume {
            session: id.clone(),
        })
        .await;
    assert_eq!(resumed, Ok(Reply::Done));
    client
        .until(&id, "running again", |view| {
            view.phase == PhaseView::Active && view.holder_pid.is_some()
        })
        .await;
    let switched = tokio::time::timeout(
        std::time::Duration::from_secs(5),
        client.until(&id, "another Conversation", |view| {
            view.conversation != conversation
        }),
    );
    assert!(switched.await.is_err(), "agy resumed another Conversation");
    assert_eq!(std::fs::read(&settings).unwrap(), before);
}
