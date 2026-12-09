mod common;

use std::time::{Duration, Instant};

use common::*;
use orch_core::{
    AgentEvent, AgentState, Attention, ConversationId, Effect, FailureKind, Observation,
    ROOT_STOP_WAIT, SessionStatus, SubagentId, SubagentOutcome, TAP_SETTLE,
};

fn tap(status: &mut SessionStatus, event: AgentEvent) {
    status.observe_tap(event, Instant::now() + 2 * TAP_SETTLE);
}

fn ms(millis: u64) -> Duration {
    Duration::from_millis(millis)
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

struct Race {
    status: SessionStatus,
    hooked_at: Instant,
}

impl Race {
    fn after_a_new_prompt() -> Self {
        let mut status = idle_session();
        status.flag_needs_rebase();
        let hooked_at = Instant::now();
        status.observe(Observation::Agent(AgentEvent::PromptSubmitted), hooked_at);
        status.take_attention();
        Race { status, hooked_at }
    }

    fn after_answering_a_permission_prompt() -> Self {
        let mut status = working_session();
        tap(&mut status, AgentEvent::PermissionRequested);
        let hooked_at = Instant::now() + 3 * TAP_SETTLE;
        status.observe(Observation::UserInput, hooked_at);
        status.take_attention();
        Race { status, hooked_at }
    }

    fn tap(&mut self, event: AgentEvent, after: Duration) -> Vec<Effect> {
        self.status.observe_tap(event, self.hooked_at + after)
    }

    fn settle(&mut self) -> Vec<Effect> {
        self.status
            .tick(self.hooked_at + 2 * TAP_SETTLE, Duration::MAX)
    }
}

struct RaceCase {
    case: &'static str,
    race: fn() -> Race,
    tap: AgentEvent,
    if_real: (AgentState, Attention),
}

const RACES: [RaceCase; 2] = [
    RaceCase {
        case: "idle after a new prompt",
        race: Race::after_a_new_prompt,
        tap: AgentEvent::TurnEnded,
        if_real: (AgentState::Idle, Attention::TurnEnded),
    },
    RaceCase {
        case: "a permission prompt after the user answered one",
        race: Race::after_answering_a_permission_prompt,
        tap: AgentEvent::PermissionRequested,
        if_real: (AgentState::NeedsInput, Attention::NeedsInput),
    },
];

#[test]
fn a_stale_tap_right_after_a_newer_signal_is_dropped_when_agy_reports_work() {
    for RaceCase {
        case, race, tap, ..
    } in RACES
    {
        let mut race = race();
        let mut effects = race.tap(tap, ms(100));
        effects.extend(race.tap(AgentEvent::PromptSubmitted, ms(400)));
        effects.extend(race.settle());
        assert_eq!(
            race.status.agent_state(),
            Some(AgentState::Working),
            "{case}"
        );
        assert_eq!(race.status.take_attention(), vec![], "{case}");
        assert_eq!(effects, vec![], "{case}");
    }
}

#[test]
fn a_stale_tap_too_late_for_the_window_is_undone_by_the_next_working_tap() {
    for RaceCase {
        case, race, tap, ..
    } in RACES
    {
        let mut race = race();
        race.tap(tap, 2 * TAP_SETTLE);
        race.tap(AgentEvent::PromptSubmitted, 3 * TAP_SETTLE);
        assert_eq!(
            race.status.agent_state(),
            Some(AgentState::Working),
            "{case}"
        );
    }
}

#[test]
fn a_real_change_right_after_a_newer_signal_applies_once_the_window_closes() {
    for RaceCase {
        case,
        race,
        tap,
        if_real: (state, attention),
    } in RACES
    {
        let mut race = race();
        assert_eq!(race.tap(tap, ms(100)), vec![], "{case}");
        assert_eq!(
            race.status.agent_state(),
            Some(AgentState::Working),
            "{case}"
        );
        race.settle();
        assert_eq!(race.status.agent_state(), Some(state), "{case}");
        assert_eq!(race.status.take_attention(), vec![attention], "{case}");
    }
}

#[test]
fn a_turn_ended_by_esc_right_after_a_prompt_rechecks_the_rebase() {
    let mut race = Race::after_a_new_prompt();
    race.tap(AgentEvent::TurnEnded, ms(100));
    assert_eq!(race.settle(), vec![Effect::RecheckRebase]);
}

#[test]
fn a_held_tap_that_a_hook_overtook_changes_nothing() {
    let mut race = Race::after_a_new_prompt();
    race.tap(AgentEvent::PermissionRequested, ms(100));
    race.status.observe(
        Observation::Agent(AgentEvent::TurnEnded),
        race.hooked_at + ms(200),
    );
    race.status.take_attention();
    race.settle();
    assert_eq!(race.status.agent_state(), Some(AgentState::Idle));
    assert_eq!(race.status.take_attention(), vec![]);
}

struct SubagentTurn {
    status: SessionStatus,
    at: Instant,
}

impl SubagentTurn {
    fn after_its_subagent_stopped(opener: AgentEvent) -> Self {
        let mut status = working_session();
        let at = Instant::now();
        let child = || SubagentId("child".into());
        for event in [
            opener,
            AgentEvent::SubagentSeen { id: child() },
            AgentEvent::SubagentFinished {
                id: child(),
                outcome: SubagentOutcome::default(),
            },
        ] {
            status.observe(Observation::Agent(event), at);
        }
        status.take_attention();
        Self { status, at }
    }

    fn openers() -> [(&'static str, AgentEvent); 2] {
        [
            (
                "the root's Stop before it is fully idle",
                AgentEvent::TurnContinues,
            ),
            (
                "a Subagent of this turn",
                AgentEvent::SubagentSeen {
                    id: SubagentId("child".into()),
                },
            ),
        ]
    }

    fn idle_tap(&mut self, after: Duration) {
        self.status
            .observe_tap(AgentEvent::TurnEnded, self.at + after);
    }

    fn root_stops(&mut self, after: Duration) {
        self.status
            .observe(Observation::Agent(AgentEvent::TurnEnded), self.at + after);
    }

    fn tick(&mut self, after: Duration) {
        self.status.tick(self.at + after, Duration::MAX);
    }
}

#[test]
fn an_idle_tap_after_a_subagent_waits_for_the_roots_last_stop() {
    for (case, opener) in SubagentTurn::openers() {
        let mut turn = SubagentTurn::after_its_subagent_stopped(opener);
        turn.idle_tap(2 * TAP_SETTLE);
        turn.tick(3 * TAP_SETTLE);
        assert_eq!(
            turn.status.agent_state(),
            Some(AgentState::Working),
            "{case}"
        );
        assert_eq!(turn.status.take_attention(), vec![], "{case}");

        turn.root_stops(4 * TAP_SETTLE);
        turn.tick(4 * TAP_SETTLE + ROOT_STOP_WAIT);
        assert_eq!(turn.status.agent_state(), Some(AgentState::Idle), "{case}");
        assert_eq!(
            turn.status.take_attention(),
            vec![Attention::TurnEnded],
            "{case}"
        );
    }
}

#[test]
fn an_idle_tap_after_the_roots_last_stop_changes_nothing() {
    for (case, opener) in SubagentTurn::openers() {
        let mut turn = SubagentTurn::after_its_subagent_stopped(opener);
        turn.root_stops(TAP_SETTLE);
        turn.idle_tap(3 * TAP_SETTLE);
        turn.tick(3 * TAP_SETTLE + ROOT_STOP_WAIT);
        assert_eq!(turn.status.agent_state(), Some(AgentState::Idle), "{case}");
        assert_eq!(
            turn.status.take_attention(),
            vec![Attention::TurnEnded],
            "{case}"
        );
    }
}

#[test]
fn an_esc_during_a_subagent_run_ends_the_turn_once_no_stop_comes() {
    for (case, opener) in SubagentTurn::openers() {
        let mut turn = SubagentTurn::after_its_subagent_stopped(opener);
        turn.idle_tap(2 * TAP_SETTLE);
        turn.tick(2 * TAP_SETTLE + ROOT_STOP_WAIT - ms(1));
        assert_eq!(
            turn.status.agent_state(),
            Some(AgentState::Working),
            "{case}"
        );

        turn.tick(2 * TAP_SETTLE + ROOT_STOP_WAIT);
        assert_eq!(turn.status.agent_state(), Some(AgentState::Idle), "{case}");
        assert_eq!(
            turn.status.take_attention(),
            vec![Attention::TurnEnded],
            "{case}"
        );
    }
}

#[test]
fn a_subagents_hooks_keep_an_idle_tap_waiting_for_the_root() {
    let [(_, opener), _] = SubagentTurn::openers();
    let mut turn = SubagentTurn::after_its_subagent_stopped(opener);
    turn.idle_tap(2 * TAP_SETTLE);
    let later = 2 * TAP_SETTLE + ROOT_STOP_WAIT / 2;
    turn.status.observe(
        Observation::Agent(AgentEvent::ToolStarted {
            tool: "write_file".into(),
            subagent: Some(SubagentId("child".into())),
        }),
        turn.at + later,
    );
    turn.tick(2 * TAP_SETTLE + ROOT_STOP_WAIT);
    assert_eq!(turn.status.agent_state(), Some(AgentState::Working));
    turn.tick(later + ROOT_STOP_WAIT);
    assert_eq!(turn.status.agent_state(), Some(AgentState::Idle));
}
