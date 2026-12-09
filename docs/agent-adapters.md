# Agent adapters

An **Agent adapter** teaches the Orchestrator to launch, resume and observe one kind of Agent. Adapters are compiled in: the trait lives in `crates/orch-agent/src/agent.rs`, and there are three implementations: Claude Code (`crates/orch-agent/src/claude/`), pi (`crates/orch-agent/src/pi/`) and agy (`crates/orch-agent/src/agy/`).

The Agent's own TUI always runs in the Holder's PTY (ADR 0001). The adapter never renders anything. It only builds command lines and translates the Agent's side-channel output (hooks, statusline, and files the Agent writes such as its transcript) into the normalized event vocabulary. The Daemon's status machine depends on nothing else.

## The trait

```rust
pub trait AgentAdapter {
    fn capabilities(&self) -> Capabilities;
    fn launch(&self, spec: &LaunchSpec) -> Argv;
    fn launch_conversation(&self, spec: &LaunchSpec) -> Option<ConversationId>;
    fn resume(&self, spec: &LaunchSpec, conversation: &ConversationId, mode: Option<PermissionMode>) -> Option<Argv>;
    fn restart(&self, spec: &LaunchSpec, conversation: Option<&ConversationId>, mode: Option<PermissionMode>) -> Argv;
    fn needs_draft_scratch(&self) -> bool;
    fn draft(&self, spec: &DraftSpec, lookup: &dyn Fn(&str) -> Option<String>) -> Result<Option<DraftRun>, String>;
    fn map_hook(&self, payload: &str) -> Result<Vec<AgentEvent>, PayloadError>;
    fn map_tap(&self, payload: &str) -> Result<Vec<AgentEvent>, PayloadError>;
    fn title_watch(&self) -> Option<Box<dyn TitleWatch>>;
    fn subagent_transcripts(&self, lookup: &dyn Fn(&str) -> Option<String>) -> Option<Box<dyn SubagentTranscripts>>;
    fn is_guard_payload(&self, payload: &str) -> bool;
    fn guard_answer(&self, answer: &GuardAnswer) -> Option<String>;
    fn worktree_request(&self, payload: &str) -> Option<WorktreeRequest>;
    fn user_statusline_command(&self, cwd: &Path, lookup: &dyn Fn(&str) -> Option<String>) -> Option<String>;
    fn agent_dirs(&self, lookup: &dyn Fn(&str) -> Option<String>) -> Vec<PathBuf>;
    fn agent_profile(&self, lookup: &dyn Fn(&str) -> Option<String>) -> Result<Option<PathBuf>, String>;
    fn prepare(&self, lookup: &dyn Fn(&str) -> Option<String>) -> Result<(), String>;
    fn prepare_sandbox(&self, lookup: &dyn Fn(&str) -> Option<String>) -> Result<(), String>;
    fn env(&self, lookup: &dyn Fn(&str) -> Option<String>) -> Vec<(String, String)>;
    fn sandbox_needs(&self, lookup: &dyn Fn(&str) -> Option<String>) -> SandboxNeeds;
}
```

Only `capabilities` and `launch` are required. Every other method has a default that matches "capability absent".

| Method | Supplies |
|---|---|
| `launch` | The argv that starts a fresh Agent in the Worktree. `LaunchSpec` carries the Session id, the absolute `orch` binary (for hook and tap commands), the effective Preset, an optional initial prompt, the Session's Worktree and the Agent profile, if any. Claude gets `--session-id`, `--settings` JSON (hooks → `orch hook --session <id>`, `WorktreeCreate`/`WorktreeRemove` → `orch worktree-hook --worktree <worktree>`, `statusLine` → `orch tap --session <id>`, the Preset's allow/deny), and `--permission-mode` unless the Preset is `inherit`. |
| `launch_conversation` | The Conversation a fresh launch opens, when the Agent lets orch name it. The Daemon records it as soon as the Holder runs, so an Agent without hooks still resumes the same Conversation. The initial prompt is kept, unlike after a Conversation reported by a hook, so the default Draft of such an Agent still starts from it. Claude names none, because its SessionStart hook reports it. |
| `resume` | The argv that continues the latest Conversation in the last observed mode. `None` means the Agent can't resume, so `restart` falls back to `launch`. |
| `draft` | A headless one-shot that drafts a commit message or PR title/body from a fork of the latest Conversation, without adding turns to it (ADR 0007). `DraftSpec` carries the Conversation, the Worktree and, if `needs_draft_scratch`, a scratch dir that the Daemon creates for each Draft and removes after it, whether the Draft succeeds, fails or times out; otherwise there is none and the Daemon calls `draft` in place. `DraftRun` is the argv, the env it adds, and `pipe_base_diff`, which asks the Daemon to put `git status --short` and the diff against the Base branch (uncommitted and untracked files included) after the Draft instruction on stdin. A diff over 256 KiB is cut there and ends with `[the diff is cut off here]`. The Daemon runs it in the Worktree, outside the Sandbox, with a 180-second limit that also covers writing its stdin, and the first line of its output is the title. `None` gives the default Draft: the Session's first prompt, or its slug. An error, a failed run or one over the limit is refused, as Claude's always was: the Landing popup shows `no draft: <reason>` and leaves the message to the user. Claude uses `-p --resume <conv> --fork-session`, with no scratch dir and no diff. pi's is under pi, below. |
| `map_hook` | Parses one hook payload, which `orch hook` forwards through the Holder, into normalized events. |
| `map_tap` | Parses one statusline payload, which `orch tap` forwards, into `UsageSample`s, or for agy into `ConversationChanged`, `TitleChanged` and the Agent state its statusline shows. A tap can't override a newer hook: `SessionStatus::observe_tap` lets a tap's `PermissionRequested` only interrupt Working, its `PromptSubmitted` only end a Needs input that a tap raised, and its `TurnEnded` only end Working or Needs input (from Starting it means ready, without a finished-turn notification). Taps that change no state are not activity, so they don't hide a Stalled turn. |
| `title_watch` | A stateful `TitleWatch` that reports the Session title. The Daemon keeps one per Holder connection in its own task: it hands the watch every hook and statusline payload (`follow`, which only notes where to look) and calls `poll` right after each payload and about once a second, off the Daemon's state lock, so a title shows without waiting for the next hook. `poll` returns `TitleChanged` only when the title differs from the last one it reported. Claude follows `transcript_path`, reads the transcript incrementally and reports the last `custom-title` entry (`/rename`); the `session_title` field of SessionStart/UserPromptSubmit hooks only fills in while the transcript has no `custom-title` entry, and is forgotten when the transcript changes (a new Conversation). |
| `subagent_transcripts` | A stateful `SubagentTranscripts` per Session that finds each Subagent's transcript file. The Daemon hands it every hook payload (`follow`) and asks it for a Subagent's file (`locate`) and for a `TranscriptReader` per subscribing Client. `read` returns the entries added since the last read, and `reset` when it started over because the file changed or shrank. Both adapters follow the file with one reader (`crates/orch-agent/src/lines.rs`): it opens the file without following a link and without blocking, reads it only if it is a regular file with a single link, resets when the file is replaced (another inode) or shrinks, reads at most 8 MiB at a time, skips a line longer than that, and leaves a line without its newline for the next read. Claude derives `<transcript dir>/<conversation>/subagents/agent-<id>.jsonl` from the `transcript_path` of the Subagent's first hook (so it survives a new Conversation) and switches to `agent_transcript_path` once `SubagentStop` names it. `SubagentStop`'s `last_assistant_message` is the `SubagentFinished` outcome's summary; Claude reports nothing else about how a Subagent ended, so its Subagents are always Done, never Errored. pi's is under pi, below. Both drop thinking, and a tool call's key argument is the first of `command`, `file_path`, `notebook_path`, `pattern`, `url`, `query`, `skill`, `description`, `prompt`, `path` in its input. |
| `is_guard_payload` / `guard_answer` | Marks the hook payloads that block until the Daemon answers a Guard, and renders the answer in the Agent's hook-output format. |
| `worktree_request` | Recognises the hook payloads in which the Agent asks for a Subagent worktree to be created (`Create { name }`) or removed (`Remove { path }`). `orch worktree-hook` answers them itself, outside the event vocabulary: it makes the worktree under `.orchestrator/subagents/<slug>/` and prints its path, so Guards count it as part of the Session. It records the worktree's base as `refs/orch/subagents/<slug>/<name>/base` and, on remove, its tip (uncommitted and untracked files included) as `.../tip`, which the per-Subagent Review diffs (ADR 0020). Claude sends `name` in `WorktreeCreate` and `worktree_path` in `WorktreeRemove`; pi's patched `subagent` extension sends `{"event":"worktree_create","name"}` and `{"event":"worktree_remove","path"}`. |
| `user_statusline_command` | The user's own statusline command for the Worktree, which `orch tap` runs on the payload and prints; without one it prints the model and context gauge. Claude reads it from its settings files, agy from `statusLine.command` in `~/.gemini/antigravity-cli/settings.json`. |
| `agent_dirs` | Directories the Agent keeps its own state in (Claude: `projects` and `plans` under its Agent profile). Guards let the Agent write there, as they do in the Session's Subagent worktrees. |
| `agent_profile` | The Agent profile the Agent runs from, if it has one. The Daemon resolves it with the same env as `prepare` and puts it on `LaunchSpec` (`agent_profile`) for launch, resume and restart. An error leaves the Session Errored before anything launches. Claude's and pi's both need `HOME`. |
| `prepare` | Runs before every launch, resume and restart, before the Sandbox is set up. An error leaves the Session Errored with it. Claude and pi both rebuild their Agent profile (ADR 0018, ADR 0014); Claude's rebuild copies in the user-scope `mcpServers`. |
| `prepare_sandbox` | Runs right after `prepare` when the launch is sandboxed. An error leaves the Session Errored with it, before the Sandbox is set up. agy refuses to launch without its file token (below); Claude and pi need nothing more. |
| `render_profile` | Runs after env resolution, before the Holder spawns, with a `ProfileRender { env, worktree, conversation, session, orch_program }`: the Agent's resolved env (ADR 0016), the Session's Worktree, the Conversation being launched, the Session id and the absolute `orch` binary. pi renders `mcp.json` (ADR 0016); Claude pre-trusts the Worktree in `.claude.json`, copies in the user-scope `mcpServers`, and adopts a Conversation from before its Agent profile (ADR 0018); agy writes its hooks dir (below). |
| `env` | Variables every launch of the Agent sets, sandboxed or not. The Daemon passes them to the Holder. |
| `sandbox_needs` | What the Agent needs from the Sandbox, as `SandboxNeeds { scratch, writable, read_only, carve_outs, worktree_carve_outs, projected, hidden, env, env_prefixes }`. The Agent-agnostic `sandbox_args` (`crates/orch-agent/src/sandbox.rs`) turns these and the Session's paths into bwrap args. `scratch` paths are a tmpfs for the life of the Agent, `writable` paths are bound back read-write, `read_only` paths read-only, and `carve_outs` are read-only again inside a writable path; `worktree_carve_outs` are the same, given relative to the Session's Worktree. `projected` entries bind a `source` at a different `target`, and `hidden` paths are covered with a tmpfs. Missing paths are skipped, except carve-outs, which `orch` creates empty first so the Agent can't create them. These paths beat the user's `[sandbox]` config: a configured `readable`, `writable` or `hidden` entry at or inside one of them is ignored, and they come back inside a hidden directory. Claude: its Agent profile is `scratch`, with `projects/`, `todos/`, `shell-snapshots/` and `plans/` writable in it. `settings.json`, `settings.local.json`, `hooks/`, `skills/`, `agents/`, `commands/`, `rules/`, `plugins/` and `CLAUDE.md` are projected read-only from `~/.claude` (or `$CLAUDE_CONFIG_DIR`), `.credentials.json` writable, and the profile's rendered `.claude.json` read-only. A `$CLAUDE_CONFIG_DIR` outside `$HOME` is `hidden`. `~/.local/share/claude` and `~/.local/bin` are read-only, with `DISABLE_AUTOUPDATER=1` and `CLAUDE_CONFIG_DIR` set (ADR 0018). The rest of `~/.claude` and the user's `~/.claude.json` never enter the Sandbox. The default needs nothing, so such an Agent sees only the shipped allowlist. |

## `orch` in the Session and the Plan

Every Session's Agent can run `orch` itself: the Daemon puts an `orch` shim (a script that `exec`s the Daemon's own `orch` program) in the Session's `shims/` dir, puts that dir first on the Agent's `PATH` and sets `ORCH_BIN` to the program. A sandboxed Session gets it with the Broker's other shims; a Session whose Preset has `sandbox = false` gets just this one. The Holder sets `ORCH_HOLDER_SOCKET`, so `orch plan` reaches the Daemon through the Session's own Holder and writes only that Session's Plan (ADR 0021). The Broker serves `orch plan` for unsandboxed Sessions too; every other Broker request is still sandboxed-only.

A Child Session's Agent (ADR 0022) also gets `ORCH_PARENT_SESSION=<parent id>`, and its initial prompt starts with a preamble that names its parent, its Branch and its Task, and tells it to finish with `orch session done`. The Daemon writes the preamble into the stored prompt, so a relaunch after a failed launch includes it too; a resume doesn't repeat the prompt. Both adapters' guidance says that `ORCH_PARENT_SESSION` being set means the Agent is a Child Session.

Each adapter tells its Agent about `orch plan` and `orch session`:

- **Claude** gets `PLAN_GUIDANCE` (`crates/orch-agent/src/claude/mod.rs`) with `--append-system-prompt` on launch and resume, so nothing is written to the user's `CLAUDE.md`.
- **pi** gets the same lines in the `Plan:` and `Child Sessions:` sections of `UNDER_ORCH` (`prompt.ts`, below).

Both also explain `orch session` (ADR 0022): `spawn`, `wait`, `status`, `land` and `discard` for a parent, `done "<summary>"` for a child. These reach the Daemon through the same Holder socket as `orch plan` (`BrokerRequest::Session`, served for unsandboxed Sessions too), and their input is untrusted: every id must name the calling Session or one of its descendants, and `land` / `discard` only a strict descendant. `spawn` returns at once; a looser Preset than the parent's (`Preset::loosens_beyond`) is put to the user as a `ChildPreset` Guard prompt. `wait` blocks the call until each child is Done (and its Agent no longer working), failed or gone. A Done child whose parent isn't waiting has its summary queued to the parent's Agent as a prompt.

Both say how to name the Task a Subagent serves: a `[task:<id>]` marker in its description (Claude's Task tool `description`, pi's `taskName`, or the start of pi's `task`). When the Daemon learns a Subagent's description it attaches the Subagent to that Task if it exists (`Plan::attach_named`); an unknown id or no marker leaves it unattached, and `orch plan attach <id> <subagent-id>` still works. Claude's description is read from the Subagent's transcript metadata, so the attachment can lag the spawn until the transcript appears.

## Choosing a Session's Agent

A Session's Agent is stored on the Session when it is created (`sessions.agent`) and never changes (ADR 0006). A Session stored before that column existed has `NULL` there, which means `claude`.

- **Config.** `[agent] name = "<agent>"` picks a Repo's default Agent (`[defaults.agent] name` the global default, `claude` if unset). A committed `name` needs no Trust, because it only picks a compiled-in adapter. Each Agent's `binary` and `args` live in its own table, `[agents.<name>]` (e.g. `[agents.claude]`), and a committed `binary` or `args` needs Trust. `[agents.<name>.env]` maps variable names to commands the Daemon runs at launch (`resolve_env` in `crates/orch-daemon/src/agents.rs`); it is personal only (ADR 0015). `RepoConfig::default_agent` reads the name and `RepoConfig::agent(name)` one Agent's binary and args.
- **Resolving.** Launch, resume, Draft and the launch checks resolve the adapter with `adapter_named` (`crates/orch-agent/src/registry.rs`) from the **Session's** Agent, and the binary and args from `[agents.<that name>]`, read again each time. Changing the Repo's default only affects new Sessions. The Holder is started with `--agent` and reports it in its Hello, so a Session rebuilt from an orphaned Holder keeps its Agent (a Holder too old to report one counts as `claude`). An unknown Agent, such as one written by a newer build, leaves the Session Errored with the reason; a missing binary does too. orch never falls back to Claude.
- **Routing.** `orch hook`, `orch tap` and `orch worktree-hook` take `--agent <name>` (default `claude`) and use that Agent's adapter. Claude's command lines leave it out; another adapter puts `--agent <name>` into the commands it builds. The Holder passes the name on with each payload, and the Daemon drops a hook or statusline payload whose Agent differs from the Session's (a dropped Guard is answered with ask), as it does every payload of a Session whose Agent it doesn't know.

## pi

pi (`@earendil-works/pi-coding-agent` 1.1) is registered as `pi`. Its capabilities are `hooks`, `resume`, `titles`, `usage`, `subagents` and `transcripts`, so its Sessions show Agent states, Session titles, usage and Subagents with their transcripts, but have no Guards or Preset modes. It also drafts Landing text.

- **Launch.** `pi -na --session-id <Session id> -e <Agent profile>/extensions/orch/extension/index.ts --orch-bin <orch> --orch-session <Session id> [-- <prompt>]`. The Agent profile comes from `agent_profile`, the same one `prepare` builds; without `HOME` there is none, and the Session is Errored instead of running pi without orch's extension. `-na` ignores a Repo's committed `.pi/`. `--session-id` creates the Conversation on its first message and opens it again later. `launch_conversation` names the Session id, so the Daemon records it before pi starts; pi's own `session_start` then reports the same Conversation, which changes nothing.
- **Resume.** The same, with `--session-id <latest Conversation>` and without the prompt. pi reports each `/new`, resume and fork as `ConversationChanged`, so this is the Conversation pi was last in.
- **Env.** `PI_CODING_AGENT_DIR=<profile>`, `PI_OFFLINE=1` and `PI_INDEX_ROOT=<profile>/index`.
- **Draft** (ADR 0007). `pi -p -ne -ns -np --tools read,grep,find,ls --fork <scratch>/conversation.jsonl --session-dir <scratch>/sessions`, with the env above, and the Daemon pipes in the diff. `draft` copies the Conversation's newest `*_<conversation>.jsonl` from `<profile>/sessions/--<Worktree>--/` (the Worktree as pi encodes a cwd: the leading `/` dropped, `/`, `\` and `:` replaced by `-`; the canonical Worktree is tried too) to `<scratch>/conversation.jsonl`. It opens that file as the transcript reader does, and only if it lies under the canonical profile's `sessions/`. Without such a file the Draft is the default one. pi forks the copy into `<scratch>/sessions`, with the model the Conversation last used, and prints the final answer. `-ne -ns -np` loads no extensions, skills or prompt templates, so neither orch's extension nor `conversation-name` runs. The tools are read-only because pi doesn't ask before a tool runs and the Draft is outside the Sandbox; `read` can still read any file the user can.
- **Agent profile** (ADR 0014). `prepare` rebuilds `$XDG_STATE_HOME/orchestrator/agent-profiles/pi` from `~/.pi/agent` before every launch, and never writes to `~/.pi`:
  - `settings.json` is the user's without `sessionDir`. It lists `~/.pi/agent/{extensions,skills,prompts,themes}` by absolute path, with the user's relative entries resolved against `~/.pi/agent`, and excludes `git-worktree-isolation`, `sandbox`, `notify` and `caffeinate` by their exact `index.ts`. Skill sources orch links (below) are left out of `skills`.
  - `skills/` links each user skill (a directory with a `SKILL.md`) by its directory name, from `~/.pi/agent/skills`, then the user's `skills` entries; the first source wins a name. Tools that resolve skills under the agent dir, like the user's `subagent` extension, find them. Single files and sources with loose `*.md` files or nested skills stay in `settings.json`.
  - `SYSTEM.md`, `AGENTS.md`, `keybindings.json`, `agents/`, `auth.json` and `models-store.json` link to the user's, if the user has them.
  - `extensions/orch/extension/` holds orch's own extension (below). pi only discovers `extensions/*.ts` and `extensions/*/index.ts`, so it loads just through `-e`, never in a Subagent child or `conversation-name`'s `pi -p`.
  - Only these generated entries and the four resource dirs are rebuilt. Everything pi writes itself (`sessions/`, `index/`, `trust.json`, logs, …) and the Subagent transcripts in `subagents/` are left alone. Each entry is staged and renamed into place, and an entry in the way is renamed aside and removed. No write follows a link the Agent may have planted, and a profile that is a link is refused.
- **`sandbox_needs`**:
  - `writable`: the profile, `~/.pi/agent/auth.json` and `~/.pi/agent/models-store.json`.
  - `read_only`: `~/.pi/agent/{install,bin,extensions,skills,prompts,themes,agents,SYSTEM.md,AGENTS.md,keybindings.json,settings.json,sandbox.json}`, `~/.local/share/pi-node`, `~/.local/bin` (the `pi` launcher) and linked skill directories outside `~/.pi/agent`. The user's own `sessions/` stay hidden.
  - `carve_outs`: the profile's `extensions/`, `skills/`, `prompts/` and `themes/`.
  - `env`: the three variables above. No host `PI_*` or provider-key variables pass through.

### orch's pi extension

orch's pi extension (`crates/orch-agent/src/pi/extension/`, TypeScript) is thin: it forwards pi's events for `map_hook`, and for `map_tap` it sums the Conversation's cost and picks the last response's tokens from pi's session entries, as #208 specifies; the rest of the mapping is in Rust. It is embedded with `include_str!` and uses only node built-ins and type-only pi imports, so it needs no `node_modules` at runtime.

- It registers `--orch-bin` (default `orch`) and `--orch-session`, and forwards nothing without a Session or before pi's first `session_start`.
- At `session_start` with a Session it sets `process.env.ORCH_BIN` to `--orch-bin`, so the user's `subagent` extension can call `orch worktree-hook` (`ORCH_WORKTREE` is already in the env).
- On each coarse event it spawns `orch hook --agent pi --session <id>` with a compact JSON payload on stdin: `event` plus the fields orch needs. For usage it spawns `orch tap --agent pi --session <id>` (below). It uses `node:child_process.spawn`, because `pi.exec` ignores stdin and a sync exec freezes the TUI. Spawns are chained, so payloads arrive in order, and no handler waits for one; each is killed after 10 seconds. `message_update` is never forwarded.
- pi rebuilds the extension runtime on `/new`, resume and fork, and `session_start` can fire twice, so every `session_start` reopens the state: the chain (kept if the flags are unchanged) and the last assistant outcome.
- A `subagent` tool call also forwards its `toolCallId`, the Conversation's `sessionId`, and the call's `agent` and `taskName` (or its `task` when it has no `taskName`); its `tool_execution_end` forwards the `toolCallId`, `isError`, and from the result's `details` (the user's extension's `SingleResult`) `exitCode`, `stopReason`, `errorMessage`, `model`, `usage { input, output, cost, turns }`, `worktreePath`, `worktreeBranch` and `worktreeCleanup { merged, skipped, message, preservedBranch, conflictFiles, discarded }` (`conflictFiles` at most 50 names), plus the result's text as `text` (`outcome.ts`). It keeps only fields of the expected type and cuts strings (text to 4000 characters, reasons to 1000, names to 200); orch strips control characters and cuts again (summary 2000, failure 500 on one line), since all of it comes from inside the Sandbox. `stderr`, `modelAttempts`, `partialResults` and `sessionLabel` (the row is already labelled by `taskName`) are not forwarded. Its updates write the Subagent transcript (below).
- `message_end` of an assistant message is kept, not forwarded, and `agent_settled` carries its `stopReason` and `errorMessage`. `ui_prompt_end` carries `idle`, whether pi was at its prompt.

`map_hook` (`crates/orch-agent/src/pi/hooks.rs`):

| Payload | Events | Agent state |
|---|---|---|
| `session_start` | `ConversationChanged { sessionId }` unless `reason` is `reload`, `SessionStarted`, and `TitleChanged` if it has a non-empty `name` | Idle |
| `input`, `agent_start` | `PromptSubmitted` | Working |
| `tool_call` | `ToolStarted`, or `QuestionAsked` for the `question` tool. For the `subagent` tool with a `toolCallId`, also `SubagentStarted { id: toolCallId, agent_type: agent, description: taskName }`; without an `agent` the type is `subagent`, and without a `taskName` the description is the `task` cut to 60 characters at a word | Working, or Needs input |
| `tool_execution_end` | `ToolFinished`, and `SubagentFinished { id: toolCallId, outcome }` for the `subagent` tool. It is errored when `isError` is set, `exitCode` isn't 0 or `stopReason` is `error` or `aborted`; its failure is `errorMessage`, else that `stopReason`, else the exit code. `text` is its summary, unless it restates the failure. `model`, `usage`, `worktreePath`, `worktreeBranch` and `worktreeCleanup` fill the rest; `worktreeCleanup` becomes one merge outcome: abandoned when `discarded`, else merged when `merged`, else a conflict when `conflictFiles` names any (the first 20 are kept), else nothing to merge when `skipped`, else not merged | Working |
| `ui_prompt_start` | `QuestionAsked` | Needs input |
| `ui_prompt_end` | `PromptSubmitted`, or `SessionStarted` when `idle` (a dialog a command opened at pi's prompt) | Working, or Idle |
| `agent_settled` | `TurnEnded`, including `aborted: true` (Escape). With `aborted: false` and `stopReason: "error"`, `Failed { kind }` instead, matched from `errorMessage`: status 429 or rate limit → RateLimited, status 401 or 403 or auth → Authentication, another 5xx status or overloaded → Server, context or length → MaxOutputTokens, otherwise `Other(errorMessage)`. A status is a 3-digit number that starts the message (pi's providers write `429 {…}`) or follows `status`, `code`, `error` or `HTTP` | Idle, or Errored |
| `session_info_changed` | `TitleChanged { name }`; an empty name clears it | — |

Starting lasts from the launch until the first `session_start`. `agent_end` isn't used, because it can fire several times per prompt. pi retries some errors silently, so a retried 429 stays Working.

**System prompt.** When the extension has an orch Session (the same gating as forwarding: `--orch-session` was set and a `session_start` has opened the chain), its `before_agent_start` handler returns `{ systemPrompt }` with `UNDER_ORCH` (`prompt.ts`) appended to pi's current `event.systemPrompt`, so the user's own `SYSTEM.md` stays orch-agnostic and nothing is written to `~/.pi`. Without a Session it returns nothing and the prompt is untouched. The section tells the Agent that orch owns the Worktree, Branch, notifications and Landing, to leave other Sessions' worktrees alone, and summarizes the Sandbox and the Broker as the README describes them; when either changes, `prompt.ts` must change with it. pi re-renders the base prompt every turn, so the section is appended once per turn.

**Usage.** After the `agent_settled` hook, and after a `session_start` whose `reason` is `startup` (a launch, or orch's resume, which reopens the Conversation with `--session-id`), `resume` or `fork`, the extension taps on the same chain, so hooks and taps stay in order. `reload` keeps the Conversation and `new` opens an empty one, so neither taps. The payload is `sessionId`, `model` (`id`, `name`), `context` (`ctx.getContextUsage()`, left out when pi has none), `lastResponse` (`input`, `output`, `cacheRead`, `cacheWrite` of the latest assistant message that has tokens, all 0 before the first) and `cost`, the sum of `cost.total` over the Conversation's assistant messages. A fork (`/fork`, `/clone`, `--fork`) copies its parent's entries with their ids and names the parent file in its header's `parentSession`, so entries whose id is in that file are left out of `cost`, and a fork's cost starts at zero. If the parent file can't be read, every entry counts. `map_tap` (`crates/orch-agent/src/pi/usage.rs`) makes one `UsageSample` for `sessionId`:

- the model's `name`, or its `id`;
- the context gauge from `context.percent` and `context.contextWindow`; `percent` is null after a compaction until the next response, which leaves the gauge empty;
- input tokens as `lastResponse`'s `input + cacheRead + cacheWrite`, and output tokens as its `output`, in Claude's units (below);
- pi's list-price cost as is: on a subscription it is an API-equivalent figure, and a local model costs 0;
- no rate-limit windows. `RateLimits::after` keeps the badge's last values when a sample has none, so pi Sessions never change or clear the 5h/7d badge.

**Token units.** Claude's statusline `context_window.total_input_tokens` and `total_output_tokens` are not session totals: they are "token counts currently in the context window, from the most recent API response", input being `input_tokens + cache_creation_input_tokens + cache_read_input_tokens`, and output "the output tokens from the most recent response"; only `cost.total_cost_usd` accumulates over the session, and it resets on `/clear` ([Claude Code statusline docs](https://code.claude.com/docs/en/statusline), "Available data" and "Context window fields"). `subscriber.json` agrees: its 84211 input tokens are its `current_usage` 12 + 2240 + 81959. pi's samples use the same units: tokens from the last response, cost for the Conversation.

The store treats every sample of a Conversation as cumulative: `record_usage` keeps one `usage` row per Session and Conversation and adds only the row's growth into the Repo's `usage_daily`; a value below the stored one starts a new segment and adds it whole. So the stored cost is the Conversation's spend, while the stored tokens follow the context's growth, for both Agents alike. The store needs nothing new for pi: `/new`, a fork and a resume of another Conversation start their own row, a repeated sample adds nothing, and `:usage` shows both Agents in the same rows.

**Subagents.** This is built to #201, but the payload shape (the `agent`, `taskName` and `task` parameters and `details.messages`) has not yet been checked against the user's own `subagent` extension: the fixtures come from a stand-in (`tests/fixtures/pi/subagent.ts`). The user's `subagent` extension is expected to run each call as a child `pi`, which loads only the profile's settings, not `-e`, so orch sees one nested Subagent row per `subagent` call and none of the child's own tool calls or nested subagents. A model-fallback retry happens inside the call and stays the same row. pi can't report a Subagent that needs input (the child's questions are relayed through the parent's UI without a `toolCallId`), nor a parent Subagent id for nested ones (a grandchild shows only in `details.partialResults`), so pi Subagents are only Working, Done or Errored, and never nested (#238). With `docs/patches/pi-subagent-orch-worktrees.patch` applied, the extension's `worktree: true` worktrees are Subagent worktrees: it asks `orch worktree-hook --agent pi` to create and remove them, still merges the work back itself, and keeps unmerged commits on orch's `worktree-<name>` branch until the Session is removed (ADR 0020). Without the patch they stay under the Session's `/tmp`, on `subagent/*` branches, and aren't orch's. A writing subagent was not observed in #196, so that it works inside the Sandbox (the Session's own `/tmp` and the repo's writable git common dir) is expected, not verified.

- **Writing.** On each `tool_execution_update` of a `subagent` call, `partialResult.details.messages` is the child's full message list so far, updated per finished child message. The extension writes it to `<profile>/subagents/<conversation>/<toolCallId>.jsonl`, one pi message per line, appending only the new ones; when the list shrinks (a retry starts over), or the extension doesn't know the call yet, it writes a new file and renames it into place. `tool_execution_end` writes the final `result.details.messages`. An id that is empty, longer than 200 bytes, starts with `.`, or holds a `/`, `\` or NUL writes nothing; orch applies the same rules before it makes a path. The files stay in the profile after the call, so a finished Subagent's transcript stays viewable.
- **Reading** (`crates/orch-agent/src/pi/subagents.rs`). `subagent_transcripts` finds the profile through the lookup, as `agent_profile` does. `follow` notes each `subagent` call's Conversation, and `locate` derives the path from it and the Subagent id. The file is written inside the Sandbox, so it is untrusted: only ids that pass the rules above make a path, and on top of the shared reader's checks (above), the opened file's real path must be under the profile's real `subagents/`. A line that isn't a message is skipped. A new file (another inode) or a shorter one reads as `reset`.
- **Entries.** A `user` message is a `Prompt` (the task), an `assistant` message's `text` blocks are `Text` and its `toolCall` blocks `ToolCall` with the key argument (above); a `toolResult` is a `ToolResult` with its text and `isError`. Thinking and other roles are dropped. `describe` adds nothing, because the row already has the task name.

**Titles.** pi's session name is the Session title: `/name`, `pi.setSessionName()` (such as the user's `conversation-name` extension) and `--name`, which only `session_start` reports. There is no `title_watch`. A title is kept across a new Conversation until it is renamed. Renames from pi's `/resume` selector emit nothing and are missed.

**Testing.** `crates/orch-agent/tests/fixtures/pi/hooks/` holds payloads recorded from real pi by `record.mjs` next to them; its README names the pi version and how to re-record. `taps/` holds its taps, which `pi_usage.rs` maps; `pi_hooks.rs` maps the hooks. `record.mjs` also loads `subagent.ts`, a stand-in for the user's `subagent` extension that returns a `SingleResult` `details`; its `tool_execution_end_subagent_failed` (a merge conflict, with the kept worktree branch) and `_refused` (no messages) fixtures cover the errored outcomes. It keeps the transcript it wrote in `transcripts/`, which `pi_subagent_transcripts.rs` reads with the append, reset and untrusted-file cases. The extension's `package.json` pins `@earendil-works/pi-coding-agent` for its types: `npx tsc --noEmit` and `npm test` (`node --test` against a fake ExtensionAPI) run in CI's `pi-extension` job. `ORCH_REAL_PI=1 cargo test -p orch --test daemon real_pi` launches the `pi` on PATH through the Daemon; it is skipped without either, and isn't run in CI.

## agy

agy (Google's Antigravity CLI, probed at 1.5.26 in `docs/research/agy-probe.md`) is registered as `agy`. Its capabilities are `hooks`, `resume` and `titles`: it has no Guards or Preset modes yet (it launches with `inherit`), reports no usage or Subagents, and drafts nothing. orch never writes `~/.gemini`; everything is passed per launch (ADR 0023). The later slices of #255 add Guards, usage, Subagents and Drafts.

- **Launch.** `agy --settings <json> --add-dir <Worktree>/.orch-agy [-i <prompt>]`, in the Worktree. agy picks the Conversation id itself (an unknown `--conversation` id silently starts another), so `launch_conversation` names none.
- **`--settings`.** `statusLine: {type: "command", command: "<orch> tap --agent agy --session <id>"}`, `trustedWorkspaces: [<Worktree>]` (skips agy's trust screen for that run and persists nothing), `notifications: false`, and the user's own `permissions` from `~/.gemini/antigravity-cli/settings.json`, since `--settings` replaces a top-level key rather than merging it. agy aborts on an unknown key, so only keys `-p /config` lists may be sent. The settings file is read at every launch, through the `HOME` the registry gives the adapter; when it is missing or isn't JSON, `permissions` is left out.
- **Hooks dir.** `--settings` takes no hooks, so `render_profile` writes `<Worktree>/.orch-agy/.agents/hooks.json` before every launch, resume and restart: `SessionStart`, `PreInvocation`, `PostInvocation` and `Stop` run `<orch> hook --agent agy --session <id>`, and `PreToolUse`/`PostToolUse` run it through a `"*"` matcher. It adds `/.orch-agy/` once to the Repo's `.git/info/exclude`, so the dir never shows in `git status` or a Landing, and the Sandbox binds it read-only (`worktree_carve_outs`), so the Agent can't rewrite its own hooks. agy sorts its workspaces and runs in the first; a subdirectory of the Worktree sorts after it.
- **Resume.** `agy --settings <json> --add-dir <Worktree>/.orch-agy --conversation <id>`, without the prompt.
- **`map_hook`** (`crates/orch-agent/src/agy/hooks.rs`). Only hooks of the root Conversation (`conversationId == rootConversationId`) report anything; a Subagent's hooks report nothing yet.

  | Hook | Events |
  |---|---|
  | `SessionStart` (the first prompt of a new Conversation; not on resume) | `ConversationChanged` |
  | `PreInvocation` with `invocationNum == 0` (the first model call of a turn) | `PromptSubmitted` |
  | `PreToolUse` of `ask_question` | `QuestionAsked` |
  | other `PreToolUse` / `PostToolUse` | `ToolStarted` / `ToolFinished` with `toolCall.name` |
  | `Stop` with `terminationReason: "ERROR"` | `Failed`, its kind read from `error` as pi's is |
  | `Stop` with `fullyIdle` | `TurnEnded` |
  | a `Stop` waiting on a Subagent (`fullyIdle: false`), later `PreInvocation`s, `PostInvocation` | nothing |

  **The cwd check.** Every root hook carries `workspacePaths`. When its first entry isn't the Worktree (the parent of the `.orch-agy` entry), agy runs somewhere else, e.g. because a workspace in `[agents.agy] args` sorts first; the hook then reports only `Failed { OutsideWorktree { cwd, worktree } }`, which keeps the Session Errored, and the Daemon shows where agy runs as the Session's error until the next launch. Every hook is checked, not just `SessionStart`, since a resume fires none.
- **`map_tap`** (`crates/orch-agent/src/agy/tap.rs`). agy runs the statusline at start, on every state change and about every 0.3 s while working, never while idle or while a prompt waits. Permission prompts and Esc interrupts fire no hook, so the tap carries state:

  | Statusline | Events |
  |---|---|
  | `conversation_id` set | `ConversationChanged`; it also follows `/fork`, `/resume` and `/clear`, where no hook fires |
  | `tool_confirmation_pending: true` | `PermissionRequested` |
  | `agent_state: "working"` | `PromptSubmitted` (only ends a permission prompt; see `map_tap` above) |
  | `agent_state: "idle"`, no Subagent `running` | `TurnEnded`; the only signal after an Esc interrupt, and "ready" at launch |
  | `agent_state: "tool_use"` without a pending confirmation (a question) | nothing; `PreToolUse` of `ask_question` reported it |
  | `conversation_title` | `TitleChanged`: agy names a Conversation after its first turn, and `/rename` changes it with no hook |

  **Agent states.** Working comes from `PreInvocation` and tool hooks; Needs input from the tap (permission) or `ask_question` (question); Idle from `Stop`, or the tap after an Esc; Errored from a `Stop` with `ERROR` or the cwd check. A launch that fails before its first turn (e.g. no network) fires no hook and leaves the tap `idle`, so it shows Idle, not Errored.
- **`prepare_sandbox`.** The Sandbox has no D-Bus, so agy can't reach its keyring and reads its file token instead. Without `~/.gemini/antigravity-cli/antigravity-oauth-token` a sandboxed launch is refused with how to create it: sign in once with `AGY_CLI_FORCE_FILE_TOKEN_STORAGE=1 agy`.
- **`sandbox_needs`** (paths under `$HOME`):
  - `writable`: `.gemini/antigravity-cli`, agy's Conversations, logs, caches and the file token. agy writes there with temp-file-plus-rename, so the whole dir is writable.
  - `carve_outs`: `.gemini/antigravity-cli/settings.json`, only when it exists, so orch never creates it; "Persist to settings.json" at a prompt then fails harmlessly. Without one, agy can create it in the Sandbox (from such a prompt); it is then the user's own file and read-only from the next launch on. Masking a missing file would need a mount point, which bwrap creates on the host.
  - `worktree_carve_outs`: `.orch-agy`, the hooks dir.
  - `read_only`: `.gemini/config`, `.gemini/skills`, `.gemini/plugins`, `.agents` (user skills) and `.local/bin` (the `agy` binary; its self-update write test fails).
  - No D-Bus and no env beyond orch's kept variables. `.config/antigravity` and the desktop app's `.gemini/antigravity` stay out.

**Testing.** `crates/orch-agent/tests/fixtures/agy/` holds statusline (`taps/`) and hook (`hooks/`) payloads recorded from agy 1.5.26 by the probe, plus a few derived ones; its README says which is which, and `record.sh` there re-records the common ones from a signed-in agy, outside orch, with the shipped hooks dir and statusline pointing at `capture.sh`. `agy_launch.rs` covers argv, `--settings`, the user statusline, `sandbox_needs` and the token check; `agy_hooks.rs` covers `map_hook`, `map_tap`, the cwd check, the hooks file and the git exclude. `crates/orch-core/tests/taps.rs` pins what a tap may change. The Daemon tests (`crates/orch/tests/daemon/agy.rs`) run `orch fake-agent` as agy and report the fixtures through `orch hook`/`orch tap`: a launch writes the hooks dir and leaves `git status` clean; a permission prompt seen only through the tap is Needs input until a hook reports work, a stale `working` tap after `Stop` leaves the Session Idle, and agy's title becomes the Session title; a hook from outside the Worktree leaves it Errored with where agy runs; a tap sets the Conversation, a second tap after a `/fork` replaces it and a resume continues that one; the launch creates no `settings.json`; and a sandboxed launch without the token is refused. `ORCH_REAL_AGY=1 cargo test -p orch --test daemon real_agy` launches the `agy` on PATH in the real Sandbox with a throwaway `HOME` seeded from the user's token, `cache/onboarding.json` and `settings.json`; it is skipped without either, and isn't run in CI.

## Capabilities and graceful degrade

`Capabilities { hooks, resume, usage, modes, guards, subagents, titles, transcripts }` declares what the Agent can do. Sessions of an Agent that lacks a capability still work, with less information:

| Missing | Behaviour |
|---|---|
| `hooks` | The Session uses the unobserved status machine, so its Agent state is **Unknown** ("activity unknown"). Exited and Errored still come from the process exit. There are no Guards, because Guards arrive as hooks. |
| `resume` | `resume` returns `None`, so resume, reboot recovery and `:preset` start a fresh Conversation. |
| `usage` | The adapter emits no `UsageSample`, so there is no context gauge, token totals or rate-limit badge. |
| `modes` | The Daemon launches and resumes the Agent with the `inherit` Preset whatever was chosen (`Capabilities::effective_preset`, applied in `agent_command`), and no `ModeChanged` is reported. |
| `guards` | The Daemon lets every blocking hook proceed without evaluating it (`Capabilities::guards_available`, which needs both hooks and guards, gates the Guard path). |
| `subagents` | No `SubagentStarted`/`SubagentFinished`, so no nested Subagent rows. |
| `titles` | `title_watch` returns `None` and no `TitleChanged` is reported, so the Session keeps the title it was created with (typed or random). |
| `transcripts` | `subagent_transcripts` returns `None`, so subscribing to a Subagent is refused and there is no Subagent transcript (ADR 0004). |

## Normalized event vocabulary

The events come from `orch_core::AgentEvent`:

- `SessionStarted`, `PromptSubmitted`, `TurnEnded`
- `ToolStarted { tool, subagent }`, `ToolFinished { tool, subagent }`
- `PermissionRequested`, `PermissionDenied`, `QuestionAsked`
- `Failed { kind }`
- `ModeChanged { mode }`, `ConversationChanged { id }`
- `TitleChanged { title }`, the Session title the user gave through the Agent; it replaces the title the Session was created with, and an empty title clears it and brings the slug back
- `UsageSample { … }`
- `SubagentStarted { id, agent_type, description }`, `SubagentFinished { id, outcome }`. `outcome` is a `SubagentOutcome { errored, summary, failure, model, usage, worktree }`: whether the Subagent ended in error (its state then is Errored, else Done), its final text, why it failed, its model, its `SubagentUsage { input_tokens, output_tokens, cost_usd, turns }` and its `SubagentWorktree { path, branch, merge, message, preserved_branch }`, where `merge` is a `SubagentMerge`: `Merged`, `NothingToMerge`, `NotMerged`, `Conflict { files }` (merging back conflicted on `files`, at most 20) or `Abandoned` (the run failed and its work was discarded, or kept on a branch, without a merge attempt). Every field but `errored` is optional; an adapter fills what its Agent reports and never guesses. The Daemon measures a Subagent's duration from `SubagentStarted` to `SubagentFinished` (ADR 0019).
- `GuardCheck { tool, input_json, cwd }`, which the Daemon answers with allow, deny or ask

A Subagent transcript is a list of `orch_core::TranscriptEntry`, which the Daemon streams to subscribed Clients as is:

- `Prompt { text }`, what the Subagent was asked
- `Text { text }`, what it said
- `ToolCall { id, tool, argument }`, a tool it called and that call's key argument, if any
- `ToolResult { id, text, error }`, the full result of the call with the same `id`, and whether it failed

The mapping from these events to Agent states (Starting, Working, Needs input, Idle, Errored, Exited) is fixed in `orch-core` and is the same for every Agent.

## Checklist: adding an Agent (e.g. Codex CLI)

1. **Research the Agent.** Find out how it starts with a given id and initial prompt, how it resumes, which modes it has, whether it offers hooks or a statusline-like side channel, and whether it supports a non-interactive one-shot for drafting.
2. **Record fixtures.** Capture real hook and side-channel payloads into `crates/orch-agent/tests/fixtures/<agent>/`, and note the Agent version you recorded them with.
3. **Implement `AgentAdapter`** in `crates/orch-agent/src/<agent>/`:
   - declare `Capabilities` honestly, since a missing capability is fine and degrades as described above;
   - write `launch`, and `resume` / `draft` if the Agent supports them;
   - write `map_hook` / `map_tap` into the vocabulary above, and map anything that doesn't fit to nothing rather than inventing events;
   - if the Agent lets the user name a Conversation, implement `title_watch`; keep file reads there, so `map_hook` / `map_tap` stay pure;
   - if the Agent writes its Subagents' transcripts to files, implement `subagent_transcripts` into the entries above;
   - for Guards, implement `is_guard_payload` and `guard_answer` for the Agent's blocking-hook protocol, and `agent_dirs` for the Agent's own state;
   - if the Agent can isolate Subagents in worktrees through a hook, route that hook to `orch worktree-hook` and implement `worktree_request`.
   - implement `sandbox_needs` with the paths the Agent writes and reads in `$HOME`, the config inside them it must not change, and any env it needs in the Sandbox.
4. **Never write to the user's own Agent config.** Inject everything per launch through flags or env, as the Claude adapter does with `--settings`, or build an Agent profile in `prepare` that only reads the user's config, as pi does.
5. **Test the mapping as pure functions** (Seam 3): fixture → events, and launch/resume argv for each Preset and capability combination. Test a `TitleWatch` through `follow` / `poll` and `SubagentTranscripts` through `follow` / `locate` / `read` against temporary transcript files. See `crates/orch-agent/tests/claude_*.rs`.
6. **Register the adapter** in `adapter_named` (`crates/orch-agent/src/registry.rs`) under its config name. That one lookup serves the Daemon and `orch hook`, `orch tap` and `orch worktree-hook`, so `[defaults.agent] name = "<agent>"` (or a Repo's `[agent] name`) selects it for new Sessions and `[agents.<agent>]` sets its binary. Have its hook and statusline commands pass `--agent <agent>`.
7. **Run it end to end** with the scriptable fake Agent (`orch fake-agent`) through the Daemon tests, if the new adapter changes launch or event routing.
8. **Update this document** and `CONTEXT.md` if the Agent brings a concept the glossary lacks.
