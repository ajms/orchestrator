# agy is configured per launch through `--settings` and a hooks dir in the Worktree

Settled in #255, from the hands-on probe of agy 1.5.26 (`docs/research/agy-probe.md`, §n below). Slice 1 (#256) shipped the `--settings` half and the file token, slice 2 (#257) the hooks dir, slice 3 (#258) Guards and Presets.

agy keeps its config and state under `~/.gemini`, and nothing but `HOME` moves that dir (§1). orch must still give each agy Session its own statusline, trust its Worktree, and later its own hooks, without writing the user's config.

## Decisions

- **orch never writes `~/.gemini`.** Everything is passed again with every launch, resume and restart.
- **`--settings <json>` carries the per-launch settings** (§1): `statusLine` → `orch tap --agent agy --session <id>`, `trustedWorkspaces: [<Worktree>]`, `notifications: false`, and `permissions`.
  - `trustedWorkspaces` skips agy's trust screen for that run and persists nothing. Without it the first turn runs unobserved behind the screen, and accepting it appends the Worktree to the user's `settings.json`.
  - `--settings` replaces whole top-level keys, so `permissions` is the user's own, read from `~/.gemini/antigravity-cli/settings.json`; otherwise their rules would vanish for the run. Presets merge into it from slice 3.
  - agy aborts on an unknown key, so orch only sends keys from the list `-p /config` prints.
  - The user's own `statusLine.command` from the same file keeps rendering: `orch tap` runs it on each payload.
- **Hooks ride in a per-Session `--add-dir` inside the Worktree**: `<Worktree>/.orch-agy/.agents/hooks.json`, since `--settings` takes no hooks. agy sorts its workspace paths and makes the first its cwd; a subdirectory of the Worktree sorts after it, so the Worktree stays the cwd. orch rewrites the file before every launch, adds `/.orch-agy` once to the Repo's `.git/info/exclude`, and binds the dir read-only in the Sandbox. The Daemon checks every root hook's `workspacePaths[0]` against the Session's Worktree, not only the first `SessionStart`, because a resumed Conversation fires no `SessionStart`.
- **The Sandbox uses agy's file token.** agy normally keeps its token in the Secret Service keyring over D-Bus, which the Sandbox leaves out, as it exposes the whole keyring. Without D-Bus agy reads `~/.gemini/antigravity-cli/antigravity-oauth-token` (§2). `~/.gemini/antigravity-cli` is writable, its `settings.json` a read-only carve-out when it exists (a missing one would need a mount point bwrap creates on the host); `~/.gemini/config`, `~/.gemini/{skills,plugins}`, `~/.agents` and `~/.local/bin` are read-only. A sandboxed launch without the token file is refused with how to create it (`AGY_CLI_FORCE_FILE_TOKEN_STORAGE=1`, sign in once), because the user can't finish an OAuth sign-in from inside the Sandbox.

### Guards and Presets (slice 3)

- **agy's Guards fail closed, stricter than Claude's.** agy denies on `{}` and falls back to its own policy on empty output, a crash or a timeout (§4), so `orch hook` always prints a decision for a Guard payload. `Proceed` → `ask` (agy's own permissions then apply), `Deny` → `deny`, and `Ask` (orch couldn't answer: no Daemon, no Holder, no answer in time) → `deny` with a reason. Claude falls back to its own prompt on `Ask`; for agy that prompt is the policy a Guard exists to tighten, so the user decided (2026-12-09) to deny instead. The `PreToolUse` hook's `timeout` is `GUARD_HOOK_TIMEOUT`, a minute above `GUARD_WAIT`, which is also how long `orch hook` waits for the Holder, so orch answers before agy gives up.
- **Guarded calls orch can't read are denied, not passed.** One classification (`tool_class`: Command, Write, Opaque, Other) decides what is guarded. A Command or Write tool without the argument orch reads (or a Write naming two different paths), and a `PreToolUse` or stdin orch can't parse, are denied with a reason naming the tool. Write tools are read from any of `Path`, `TargetFile`, `AbsolutePath`, `File`, `FilePath`, `TargetPath`, `NotebookPath`, since only `Path` was seen. `send_command_input` is checked as a shell command (`Input`), since the model could type into a running `bash`. Only agy failing to run `orch` at all still falls back to agy's policy.
- **agy's own `branch` subagents are refused.** They live in git worktrees under `~/.gemini`, write the Repo's `.git`, sit outside the Worktree, its Guards and Review, and are never cleaned up (§7). Any tool argument `Workspace: "branch"` is denied, in any subagent tool (`invoke_subagent`, `define_subagent`, `manage_subagents`) or elsewhere; the reason tells the model to use `share` or `inherit`. A subagent call that names no workspace is allowed: denying it would deny every plain subagent call if agy's default is `share`, and the user decided (2026-12-09) to refuse only `branch`.
- **Tools that run code orch can't see are refused:** `run_workflow`, `schedule` and `notebook_execution`. Their arguments name a workflow, a schedule or a notebook cell, not the commands they end up running, so no Guard could check them. MCP and browser tools stay out of scope (#255).
- **Preset modes map to the closest agy mode.** `acceptEdits` → `--mode accept-edits`, `plan` → `plan`, `auto` → `auto`, `bypassPermissions` → `--dangerously-skip-permissions`, `default` and `inherit` → no flag. `dontAsk` (Claude: never prompt, deny whatever isn't allowed) has no agy mode; no agy mode denies silently, so it maps to `accept-edits`, which prompts least without approving commands. A Shift+Tab mode survives resume, by the rule Claude uses (`Preset::resume_mode`).
- **Only `Bash(<prefix>:*)` Preset rules translate**, to `command(<prefix>)`, the only agy rule syntax the probe confirmed. Every other rule, and every rule when the user's own `permissions` (or its `allow`/`deny`) isn't the shape agy expects, is left out and named once per launch in the Daemon's log (`launch_warnings`).

## Considered options

- **Write orch's statusline and hooks into `~/.gemini`** (`config/hooks.json`, `antigravity-cli/settings.json`). It changes the user's own setup, fires orch's hooks in the user's own agy runs, and must be undone. Rejected: orch never writes an Agent's user config.
- **A redirected `HOME` holding an orch-built `~/.gemini`,** as the Claude and pi Agent profiles do with their config dirs. agy has no config-dir variable, so only `HOME` moves it. A changed `HOME` leaks into every process the Agent runs (git, shells, tools), and a fresh `~/.gemini` shows agy's onboarding unless orch seeds the token and `cache/onboarding.json`, a copy that goes stale on refresh. Rejected.
- **A workspace `.agents/hooks.json` in the Worktree root.** It shows in `git status` and could be Landed, agy copies it into its own `branch` subagent worktrees so hooks fire twice there, and the Agent could rewrite its own hooks. Rejected for the excluded, read-only `.orch-agy` dir.
- **An orch-owned hooks dir outside the Worktree** (e.g. in orch's state dir). It sorts before the Worktree when its path does (`~/.local/state` < `~/repos`), which would make it agy's cwd. Rejected for a subdirectory of the Worktree, which always sorts after it.
- **D-Bus in the Sandbox.** Rejected: it hands the Agent the whole keyring.
- **`Ask` → `ask` for agy, like Claude.** Rejected: with the Daemon down every guarded call would fall back to agy's policy, which on many accounts approves edits and allowed commands.
- **`dontAsk` → no flag.** Rejected: agy's default mode prompts for file edits as well as commands, further from `dontAsk`'s "don't prompt" than `accept-edits`, and no stricter about commands.
- **Guarding `run_workflow` and `schedule` by their arguments.** Rejected: the arguments don't show what runs.
- **Refusing an `invoke_subagent` that names no `share` or `inherit` workspace,** since agy's default is unknown. Rejected: if the default is `share`, every plain subagent call would be denied.

## Consequences

- If agy's default workspace turns out to be `branch`, a subagent call naming none runs on its own branch unguarded; a re-recorded probe should check it.
- The ordering rule (sorted, first is cwd) was inferred from two cases; the `workspacePaths[0]` check turns a wrong guess into an Errored Session.
- agy can't be told which Conversation id to use (§3), so a launch names none; the id comes from `SessionStart` and from each statusline tap, which also follows `/fork`, `/resume` and `/clear`.
- A user who only ever signed in through the keyring must sign in once more to get the file token. agy rewrites that file during sandboxed runs, which keeps it fresh.
- "Persist to settings.json" at an agy permission prompt fails harmlessly in the Sandbox, because `settings.json` is read-only there. A user without a `settings.json` gets one from such a prompt: agy writes it, not orch, and it is read-only from the next launch on.
