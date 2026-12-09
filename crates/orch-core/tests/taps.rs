mod common;

use std::time::{Duration, Instant};

use common::*;
use orch_core::{AgentEvent, AgentState, Attention, ConversationId, FailureKind, SessionStatus};

fn tap(status: &mut SessionStatus, event: AgentEvent) {
    status.observe_tap(event, Instant::now());
}

fn errored_session() -> SessionStatus {
    let mut status = working_session();
    status.feed_event(AgentEvent::Failed {
        kind: FailureKind::Server,
    });
    status
}

fn question_session() -> SessionStatus {
    let mut status = working_session();
    status.feed_event(AgentEvent::QuestionAsked);
    status
}

#[test]
fn a_permission_prompt_only_the_tap_sees_needs_input_until_the_tap_reports_work_again() {
    let mut status = working_session();
    status.take_attention();

    tap(&mut status, AgentEvent::PermissionRequested);
    assert_eq!(status.agent_state(), Some(AgentState::NeedsInput));
    assert_eq!(status.take_attention(), vec![Attention::NeedsInput]);

    tap(&mut status, AgentEvent::PromptSubmitted);
    assert_eq!(status.agent_state(), Some(AgentState::Working));
}

type Case = (&'static str, fn() -> SessionStatus, AgentEvent);

#[test]
fn a_stale_tap_never_overrides_what_a_newer_hook_reported() {
    let cases: [Case; 5] = [
        (
            "working after the turn ended",
            idle_session,
            AgentEvent::PromptSubmitted,
        ),
        (
            "working during a question",
            question_session,
            AgentEvent::PromptSubmitted,
        ),
        (
            "working after a failure",
            errored_session,
            AgentEvent::PromptSubmitted,
        ),
        (
            "a permission prompt after the turn ended",
            idle_session,
            AgentEvent::PermissionRequested,
        ),
        (
            "idle after a failure",
            errored_session,
            AgentEvent::TurnEnded,
        ),
    ];
    for (case, session, event) in cases {
        let mut status = session();
        let before = status.agent_state();
        status.take_attention();
        tap(&mut status, event);
        assert_eq!(status.agent_state(), before, "{case}");
        assert_eq!(status.take_attention(), vec![], "{case}");
    }
}

#[test]
fn an_idle_tap_ends_an_interrupted_turn() {
    for session in [working_session, question_session, needs_input_session] {
        let mut status = session();
        status.take_attention();
        tap(&mut status, AgentEvent::TurnEnded);
        assert_eq!(status.agent_state(), Some(AgentState::Idle));
        assert_eq!(status.take_attention(), vec![Attention::TurnEnded]);
    }
}

#[test]
fn an_idle_tap_at_launch_means_ready_not_a_finished_turn() {
    let mut status = starting_session();
    tap(&mut status, AgentEvent::TurnEnded);
    assert_eq!(status.agent_state(), Some(AgentState::Idle));
    assert_eq!(status.take_attention(), vec![]);
}

#[test]
fn taps_that_change_no_state_are_not_activity_so_a_hung_turn_still_stalls() {
    let stall = Duration::from_secs(60);
    let start = Instant::now();
    let mut status = working_session();
    status.observe_tap(
        AgentEvent::ConversationChanged {
            id: ConversationId("c1".into()),
        },
        start + stall,
    );
    status.tick(start + stall + Duration::from_secs(1), stall);
    assert!(status.flags().stalled);
    assert_eq!(status.conversation(), Some(&ConversationId("c1".into())));
}
