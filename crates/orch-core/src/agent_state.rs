use crate::{AgentEvent, Observation};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AgentState {
    Starting,
    Working,
    NeedsInput,
    Idle,
    Errored,
    Exited,
    Unknown,
}

impl AgentState {
    pub(crate) fn after(self, observation: &Observation, observed: bool) -> AgentState {
        match observation {
            Observation::Spawned if observed => AgentState::Starting,
            Observation::Spawned => AgentState::Unknown,
            Observation::Exited { code: Some(0) } => AgentState::Exited,
            Observation::Exited { .. } => AgentState::Errored,
            Observation::GuardPrompted => AgentState::NeedsInput,
            Observation::UserInput => match self {
                AgentState::NeedsInput => AgentState::Working,
                other => other,
            },
            Observation::Agent(event) => self.after_event(event),
        }
    }

    fn after_event(self, event: &AgentEvent) -> AgentState {
        state_after(event).unwrap_or(self)
    }
}

pub(crate) fn state_after(event: &AgentEvent) -> Option<AgentState> {
    match event {
        AgentEvent::SessionStarted | AgentEvent::TurnEnded => Some(AgentState::Idle),
        AgentEvent::ToolStarted {
            subagent: Some(_), ..
        }
        | AgentEvent::ToolFinished {
            subagent: Some(_), ..
        }
        | AgentEvent::SubagentStarted { .. } => None,
        AgentEvent::PromptSubmitted
        | AgentEvent::ToolStarted { .. }
        | AgentEvent::ToolFinished { .. }
        | AgentEvent::PermissionDenied => Some(AgentState::Working),
        AgentEvent::PermissionRequested | AgentEvent::QuestionAsked => Some(AgentState::NeedsInput),
        AgentEvent::Failed { .. } => Some(AgentState::Errored),
        AgentEvent::ModeChanged { .. }
        | AgentEvent::ConversationChanged { .. }
        | AgentEvent::TitleChanged { .. }
        | AgentEvent::UsageSample(_)
        | AgentEvent::TurnContinues
        | AgentEvent::SubagentSeen { .. }
        | AgentEvent::SubagentFinished { .. }
        | AgentEvent::GuardCheck { .. }
        | AgentEvent::RunningIn { .. } => None,
    }
}
