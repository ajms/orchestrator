use std::time::{Duration, Instant};

use crate::agent_state::state_after;
use crate::flags::{Attention, ChecksState, Effect, Flags, PrState, PrStatus, ReviewDecision};
use crate::gate::{DiscardPlan, GateRefusal, agent_settled};
use crate::{
    AgentEvent, AgentState, ConversationId, InvalidTransition, Observation, PermissionMode, Phase,
    PhaseEvent, Subagent, SubagentId, SubagentOutcome, SubagentState, UsageSample,
};

pub const TAP_SETTLE: Duration = Duration::from_secs(1);
pub const ROOT_STOP_WAIT: Duration = Duration::from_secs(10);

type PrCondition = fn(&PrStatus) -> bool;

#[derive(Debug, Clone)]
pub struct SessionStatus {
    phase: Phase,
    agent_state: Option<AgentState>,
    agent_process_alive: bool,
    observed: bool,
    flags: Flags,
    watched: bool,
    last_activity: Option<Instant>,
    permission_mode: Option<PermissionMode>,
    conversation: Option<ConversationId>,
    usage: Option<UsageSample>,
    subagents: Vec<Subagent>,
    raised: Vec<Attention>,
    tap_raised: bool,
    settling_since: Option<Instant>,
    held_tap: Option<(AgentEvent, Instant)>,
    turn_open: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Source {
    Observed,
    Tapped,
}

impl Default for SessionStatus {
    fn default() -> Self {
        Self::new()
    }
}

impl SessionStatus {
    pub fn new() -> Self {
        Self {
            phase: Phase::SettingUp,
            agent_state: None,
            agent_process_alive: false,
            observed: true,
            flags: Flags::default(),
            watched: false,
            last_activity: None,
            permission_mode: None,
            conversation: None,
            usage: None,
            subagents: Vec::new(),
            raised: Vec::new(),
            tap_raised: false,
            settling_since: None,
            held_tap: None,
            turn_open: false,
        }
    }

    pub fn unobserved() -> Self {
        Self {
            observed: false,
            ..Self::new()
        }
    }

    pub fn restore(&mut self, phase: Phase, flags: Flags) {
        self.phase = phase;
        self.flags = flags;
    }

    pub fn restore_agent(&mut self, state: AgentState, process_alive: bool) {
        self.agent_state = Some(state);
        self.agent_process_alive = process_alive;
    }

    pub fn phase(&self) -> Phase {
        self.phase
    }

    pub fn agent_state(&self) -> Option<AgentState> {
        self.agent_state
    }

    pub fn flags(&self) -> &Flags {
        &self.flags
    }

    pub fn permission_mode(&self) -> Option<PermissionMode> {
        self.permission_mode
    }

    pub fn conversation(&self) -> Option<&ConversationId> {
        self.conversation.as_ref()
    }

    pub fn usage(&self) -> Option<&UsageSample> {
        self.usage.as_ref()
    }

    pub fn subagents(&self) -> &[Subagent] {
        &self.subagents
    }

    pub fn describe_subagent(&mut self, id: &SubagentId, description: String) {
        if let Some(subagent) = self.subagent_mut(id) {
            subagent.description = description;
        }
    }

    pub fn set_subagent_type(&mut self, id: &SubagentId, agent_type: String) {
        if let Some(subagent) = self.subagent_mut(id) {
            subagent.agent_type = agent_type;
        }
    }

    pub fn take_attention(&mut self) -> Vec<Attention> {
        std::mem::take(&mut self.raised)
    }

    pub fn transition(&mut self, event: PhaseEvent) -> Result<(), InvalidTransition> {
        let pr_closed = self
            .flags
            .pr
            .as_ref()
            .is_some_and(|pr| pr.state == PrState::Closed);
        if event == PhaseEvent::PrAbandoned && !pr_closed {
            return Err(InvalidTransition {
                from: self.phase,
                event,
            });
        }
        self.phase = self.phase.after(event, self.has_pr())?;
        match event {
            PhaseEvent::PrOpened { number } => self.flags.pr = Some(PrStatus::opened(number)),
            PhaseEvent::PrAbandoned => self.flags.pr = None,
            _ => {}
        }
        if !self.phase.is_live() {
            self.agent_state = None;
            self.agent_process_alive = false;
            self.flags.stalled = false;
        }
        match event {
            PhaseEvent::SetupFailed => self.raise(Attention::SetupFailed),
            PhaseEvent::PrMerged => self.raise(Attention::PrMerged),
            _ => {}
        }
        Ok(())
    }

    pub fn observe(&mut self, observation: Observation, at: Instant) -> Vec<Effect> {
        self.apply(observation, at, Source::Observed)
    }

    pub fn observe_tap(&mut self, event: AgentEvent, at: Instant) -> Vec<Effect> {
        if !self.phase.is_live() || !self.agent_process_alive {
            return Vec::new();
        }
        if state_after(&event).is_none() {
            self.record(&event, at);
            return Vec::new();
        }
        let settling = self
            .settling_since
            .is_some_and(|since| at < since + TAP_SETTLE);
        self.held_tap = None;
        match self.tap_allowed(event) {
            Some(event) if settling || self.awaits_root_stop(&event) => {
                self.held_tap = Some((event, at));
                Vec::new()
            }
            Some(event) => self.apply(Observation::Agent(event), at, Source::Tapped),
            None => Vec::new(),
        }
    }

    fn awaits_root_stop(&self, event: &AgentEvent) -> bool {
        self.turn_open && *event == AgentEvent::TurnEnded
    }

    fn releases(&self, event: &AgentEvent, held_at: Instant, now: Instant) -> bool {
        let settled = self
            .settling_since
            .is_none_or(|since| now >= since + TAP_SETTLE);
        let quiet_since = self.last_activity.map_or(held_at, |last| last.max(held_at));
        settled && (!self.awaits_root_stop(event) || now >= quiet_since + ROOT_STOP_WAIT)
    }

    fn tap_allowed(&self, event: AgentEvent) -> Option<AgentEvent> {
        let state = self.agent_state.unwrap_or(AgentState::Starting);
        match (&event, state) {
            (AgentEvent::PermissionRequested, AgentState::Working) => Some(event),
            (AgentEvent::PromptSubmitted, AgentState::NeedsInput | AgentState::Idle)
                if self.tap_raised =>
            {
                Some(event)
            }
            (AgentEvent::TurnEnded, AgentState::Starting) => Some(AgentEvent::SessionStarted),
            (AgentEvent::TurnEnded, AgentState::Working | AgentState::NeedsInput) => Some(event),
            _ => None,
        }
    }

    fn apply(&mut self, observation: Observation, at: Instant, source: Source) -> Vec<Effect> {
        if !self.phase.is_live() {
            return Vec::new();
        }
        match observation {
            Observation::Spawned => self.agent_process_alive = true,
            Observation::Exited { .. } => self.agent_process_alive = false,
            _ if !self.agent_process_alive => return Vec::new(),
            _ => {}
        }
        if !matches!(observation, Observation::Agent(AgentEvent::UsageSample(_))) {
            self.last_activity = Some(at);
            self.flags.stalled = false;
        }

        if let Observation::Agent(event) = &observation {
            self.record(event, at);
        }

        let before = self.agent_state;
        let after = before
            .unwrap_or(AgentState::Starting)
            .after(&observation, self.observed);
        self.agent_state = Some(after);
        if !matches!(after, AgentState::Working | AgentState::NeedsInput) {
            self.turn_open = false;
        }
        let changed = before != Some(after);
        let sets_state = match &observation {
            Observation::Agent(event) => state_after(event).is_some(),
            Observation::UserInput => changed,
            _ => true,
        };
        if sets_state {
            self.tap_raised = source == Source::Tapped;
        }
        if changed && source == Source::Observed {
            self.settling_since = Some(at);
        }

        let turn_ended = observation == Observation::Agent(AgentEvent::TurnEnded);
        let attention = match after {
            _ if !changed => None,
            AgentState::NeedsInput => Some(Attention::NeedsInput),
            AgentState::Errored => Some(Attention::Errored),
            AgentState::Idle if turn_ended => Some(Attention::TurnEnded),
            _ => None,
        };
        if let Some(attention) = attention {
            self.raise(attention);
        }
        match turn_ended && self.flags.needs_rebase {
            true => vec![Effect::RecheckRebase],
            false => Vec::new(),
        }
    }

    pub fn tick(&mut self, now: Instant, stalled_after: Duration) -> Vec<Effect> {
        let effects = match self.held_tap.take() {
            Some((event, held_at)) if self.releases(&event, held_at, now) => {
                self.turn_open = false;
                self.observe_tap(event, now)
            }
            held => {
                self.held_tap = held;
                Vec::new()
            }
        };
        let quiet_for = self
            .last_activity
            .map_or(Duration::ZERO, |last| now.saturating_duration_since(last));
        if self.agent_state == Some(AgentState::Working) && quiet_for >= stalled_after {
            self.flags.stalled = true;
        }
        effects
    }

    pub fn is_watched(&self) -> bool {
        self.watched
    }

    pub fn set_watched(&mut self, watched: bool) {
        self.watched = watched;
        if watched {
            self.flags.unseen = false;
        }
    }

    pub fn flag_needs_rebase(&mut self) {
        self.flags.needs_rebase = true;
    }

    pub fn rebase_checked(&mut self, contains_base_tip: bool) {
        if contains_base_tip {
            self.flags.needs_rebase = false;
        }
    }

    pub fn update_pr(&mut self, pr: PrStatus) {
        let previous = self.flags.pr.replace(pr.clone());
        let news_worth_attention: [(Attention, PrCondition); 3] = [
            (Attention::ChecksFailing, |pr| {
                pr.checks == ChecksState::Failing
            }),
            (Attention::ChangesRequested, |pr| {
                pr.review == ReviewDecision::ChangesRequested
            }),
            (Attention::PrClosed, |pr| pr.state == PrState::Closed),
        ];
        for (attention, holds) in news_worth_attention {
            if holds(&pr) && !previous.as_ref().is_some_and(holds) {
                self.raise(attention);
            }
        }
    }

    pub fn set_recovered(&mut self, recovered: bool) {
        self.flags.recovered = recovered;
    }

    pub fn set_worktree_missing(&mut self, missing: bool) {
        self.flags.worktree_missing = missing;
    }

    pub fn set_base_missing(&mut self, missing: bool) {
        self.flags.base_missing = missing;
    }

    pub fn forget_permission_mode(&mut self) {
        self.permission_mode = None;
    }

    pub fn set_muted(&mut self, muted: bool) {
        self.flags.muted = muted;
    }

    pub fn check_landing(&self) -> Result<(), GateRefusal> {
        self.check_phase_allows(PhaseEvent::Landed)?;
        self.agent_settled()
    }

    pub fn open_pr(&self) -> Option<u64> {
        self.flags
            .pr
            .as_ref()
            .filter(|pr| {
                matches!(self.phase, Phase::PrOpen | Phase::Suspended) && pr.state == PrState::Open
            })
            .map(|pr| pr.number)
    }

    pub fn check_pushing(&self) -> Result<(), GateRefusal> {
        self.agent_settled()
    }

    pub fn check_preset_change(&self) -> Result<(), GateRefusal> {
        match self.phase {
            Phase::Active | Phase::PrOpen | Phase::Suspended => self.agent_settled(),
            phase => Err(GateRefusal::WrongPhase { phase }),
        }
    }

    pub fn check_discard(&self) -> Result<DiscardPlan, GateRefusal> {
        self.check_phase_allows(PhaseEvent::Discarded)?;
        Ok(DiscardPlan {
            stop_agent: self.agent_process_alive,
            stop_setup: self.phase == Phase::SettingUp,
        })
    }

    fn has_pr(&self) -> bool {
        self.flags.pr.is_some()
    }

    fn check_phase_allows(&self, event: PhaseEvent) -> Result<(), GateRefusal> {
        self.phase
            .after(event, self.has_pr())
            .map(|_| ())
            .map_err(|refused| GateRefusal::WrongPhase {
                phase: refused.from,
            })
    }

    fn agent_settled(&self) -> Result<(), GateRefusal> {
        if self.phase == Phase::Suspended {
            return Ok(());
        }
        agent_settled(self.agent_state)
    }

    fn record(&mut self, event: &AgentEvent, at: Instant) {
        match event {
            AgentEvent::ModeChanged { mode } => self.permission_mode = Some(*mode),
            AgentEvent::ConversationChanged { id } => self.conversation = Some(id.clone()),
            AgentEvent::UsageSample(sample) => self.usage = Some(sample.clone()),
            AgentEvent::TurnContinues => self.turn_open = true,
            AgentEvent::SubagentSeen { id } => {
                self.turn_open = true;
                if self.subagent_mut(id).is_none() {
                    self.subagents.push(Subagent::running(id.clone(), at));
                }
            }
            AgentEvent::SubagentStarted {
                id,
                agent_type,
                description,
            } => {
                self.turn_open = true;
                match self.subagent_mut(id) {
                    Some(resumed) => {
                        resumed.state = SubagentState::Working;
                        resumed.started_at = Some(at);
                        resumed.duration = None;
                        resumed.outcome = SubagentOutcome::default();
                    }
                    None => self.subagents.push(Subagent {
                        agent_type: agent_type.clone(),
                        description: description.clone(),
                        ..Subagent::running(id.clone(), at)
                    }),
                }
            }
            AgentEvent::ToolStarted {
                subagent: Some(id), ..
            } => {
                if let Some(subagent) = self.subagent_mut(id) {
                    subagent.tool_count += 1;
                }
            }
            AgentEvent::SubagentFinished { id, outcome } => {
                if let Some(subagent) = self.subagent_mut(id) {
                    subagent.state = match outcome.errored {
                        true => SubagentState::Errored,
                        false => SubagentState::Done,
                    };
                    subagent.duration = subagent
                        .started_at
                        .map(|started| at.saturating_duration_since(started));
                    subagent.outcome = outcome.clone();
                }
            }
            _ => {}
        }
    }

    fn subagent_mut(&mut self, id: &SubagentId) -> Option<&mut Subagent> {
        self.subagents
            .iter_mut()
            .find(|subagent| &subagent.id == id)
    }

    fn raise(&mut self, attention: Attention) {
        if attention.marks_unseen() && !self.watched {
            self.flags.unseen = true;
        }
        self.raised.push(attention);
    }
}
