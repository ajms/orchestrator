# A Session's state follows its own turn, not its Subagents'

Settled while adding agy (#255): slice 2 (#257) added the statusline tap as a second source of Agent state, slice 5 (#260) agy's Subagents. Both changed the shared `orch-core` state machine (`agent_state.rs`, `SessionStatus`), so they apply to Claude and pi as well. The user confirmed on 2026-12-09 that they stay for every Agent.

## Decisions

- **Events that carry a Subagent id never set the Session's state.** `SubagentStarted`, `SubagentSeen`, `SubagentFinished` and `ToolStarted`/`ToolFinished` with `subagent: Some` update only that Subagent's row and count as activity (so a long Subagent run isn't Stalled). They don't start, end or block the Session's own turn: an Idle or Needs input Session stays so while a background Subagent works, for Claude and pi too. Before, a Subagent's tool hook put an Idle Session back to Working, so a background Task made a finished turn look busy.
- **Answering the last pending Guard prompt counts as user input** (`Observation::UserInput`), for every Agent. The Session goes from Needs input back to Working at once. Before, the next tool hook did that, which a Subagent's hook no longer may.
- **A root `Stop` that waits on Subagents is `TurnContinues`, not `TurnEnded`.** agy fires its root `Stop` with `fullyIdle: false` while a Subagent runs, and again with `fullyIdle: true` when the whole turn ends. `TurnContinues` changes no state; it opens a Subagent turn, as `SubagentStarted` and `SubagentSeen` do.
- **`SubagentSeen { id }` opens a row without a type or description.** agy's child `SessionStart` is the first sign of a Subagent and names neither; the transcript names it later. A repeat for a known row changes nothing.
- **A tap can't override a newer hook.** Hooks and taps come from separate `orch` processes, so a tap can be older than a hook that arrived first. A tap's `PermissionRequested` only interrupts Working, its `PromptSubmitted` only ends an Idle or Needs input that a tap raised, and its `TurnEnded` only ends Working or Needs input.
- **A tap within `TAP_SETTLE` (1 s) of a hook or a user change is held,** not applied. A newer tap replaces it; if none comes, the Daemon's once-a-second tick applies it once the window closes, checked against the state then. A stale `idle` tap after a new prompt is thus dropped by agy's next `working` tap without a notification.
- **During a Subagent turn, a tap's `TurnEnded` is held for the root's own `TurnEnded`.** agy's statusline shows the parent `idle` between a child's `Stop` and the root's last one. The held tap is applied by the tick only if no root `TurnEnded` comes within `ROOT_STOP_WAIT` (10 s) of both the tap and the last hook, so an Esc during a Subagent run still ends Idle.

## Considered options

- **Limit the Subagent and Guard-answer rules to agy.** It would keep two state machines, one per Agent kind, for a rule that is right for every Agent: a Subagent's work isn't the Session's turn. Rejected.
- **Let Subagent hooks keep setting Working.** agy's child hooks would then reopen a turn the root already ended, and an Idle Claude Session with a background Task would flicker back to Working. Rejected.
- **Trust the newest of hook and tap by arrival.** Arrival order isn't event order across processes; a stale `idle` tap would end a turn that had just started, with a notification. Rejected for the settle window.

## Consequences

- An Idle Claude or pi Session with a background Subagent shows Idle; the Subagent's row shows it works.
- A Guard prompt answered from orch shows Working at once, even if the Agent's next hook comes late.
- A tap-only change shows up to a second late, and an `idle` tap during a Subagent turn up to `ROOT_STOP_WAIT` late.
