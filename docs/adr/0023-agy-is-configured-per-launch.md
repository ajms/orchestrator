# agy is configured per launch through `--settings` and a hooks dir in the Worktree

Settled in #255, from the hands-on probe of agy 1.5.26 (`docs/research/agy-probe.md`, §n below). Slice 1 (#256) shipped the `--settings` half and the file token, slice 2 (#257) the hooks dir.

agy keeps its config and state under `~/.gemini`, and nothing but `HOME` moves that dir (§1). orch must still give each agy Session its own statusline, trust its Worktree, and later its own hooks, without writing the user's config.

## Decisions

- **orch never writes `~/.gemini`.** Everything is passed again with every launch, resume and restart.
- **`--settings <json>` carries the per-launch settings** (§1): `statusLine` → `orch tap --agent agy --session <id>`, `trustedWorkspaces: [<Worktree>]`, `notifications: false`, and `permissions`.
  - `trustedWorkspaces` skips agy's trust screen for that run and persists nothing. Without it the first turn runs unobserved behind the screen, and accepting it appends the Worktree to the user's `settings.json`.
  - `--settings` replaces whole top-level keys, so `permissions` is the user's own, read from `~/.gemini/antigravity-cli/settings.json`; otherwise their rules would vanish for the run. Presets merge into it from slice 3.
  - agy aborts on an unknown key, so orch only sends keys from the list `-p /config` prints.
  - The user's own `statusLine.command` from the same file keeps rendering: `orch tap` runs it on each payload.
- **Hooks ride in a per-Session `--add-dir` inside the Worktree**: `<Worktree>/.orch-agy/.agents/hooks.json`, since `--settings` takes no hooks. agy sorts its workspace paths and makes the first its cwd; a subdirectory of the Worktree sorts after it, so the Worktree stays the cwd. orch rewrites the file before every launch, adds `/.orch-agy/` once to the Repo's `.git/info/exclude`, and binds the dir read-only in the Sandbox. Every root hook checks that `workspacePaths[0]` is the Worktree (the parent of the `.orch-agy` entry), not only the first `SessionStart`, because a resumed Conversation fires no `SessionStart`.
- **The Sandbox uses agy's file token.** agy normally keeps its token in the Secret Service keyring over D-Bus, which the Sandbox leaves out, as it exposes the whole keyring. Without D-Bus agy reads `~/.gemini/antigravity-cli/antigravity-oauth-token` (§2). `~/.gemini/antigravity-cli` is writable, its `settings.json` a read-only carve-out when it exists (a missing one would need a mount point bwrap creates on the host); `~/.gemini/config`, `~/.gemini/{skills,plugins}`, `~/.agents` and `~/.local/bin` are read-only. A sandboxed launch without the token file is refused with how to create it (`AGY_CLI_FORCE_FILE_TOKEN_STORAGE=1`, sign in once), because the user can't finish an OAuth sign-in from inside the Sandbox.

## Considered options

- **Write orch's statusline and hooks into `~/.gemini`** (`config/hooks.json`, `antigravity-cli/settings.json`). It changes the user's own setup, fires orch's hooks in the user's own agy runs, and must be undone. Rejected: orch never writes an Agent's user config.
- **A redirected `HOME` holding an orch-built `~/.gemini`,** as the Claude and pi Agent profiles do with their config dirs. agy has no config-dir variable, so only `HOME` moves it. A changed `HOME` leaks into every process the Agent runs (git, shells, tools), and a fresh `~/.gemini` shows agy's onboarding unless orch seeds the token and `cache/onboarding.json`, a copy that goes stale on refresh. Rejected.
- **A workspace `.agents/hooks.json` in the Worktree root.** It shows in `git status` and could be Landed, agy copies it into its own `branch` subagent worktrees so hooks fire twice there, and the Agent could rewrite its own hooks. Rejected for the excluded, read-only `.orch-agy` dir.
- **An orch-owned hooks dir outside the Worktree** (e.g. in orch's state dir). It sorts before the Worktree when its path does (`~/.local/state` < `~/repos`), which would make it agy's cwd. Rejected for a subdirectory of the Worktree, which always sorts after it.
- **D-Bus in the Sandbox.** Rejected: it hands the Agent the whole keyring.

## Consequences

- The ordering rule (sorted, first is cwd) was inferred from two cases; the `workspacePaths[0]` check turns a wrong guess into an Errored Session.
- agy can't be told which Conversation id to use (§3), so a launch names none; the id comes from `SessionStart` and from each statusline tap, which also follows `/fork`, `/resume` and `/clear`.
- A user who only ever signed in through the keyring must sign in once more to get the file token. agy rewrites that file during sandboxed runs, which keeps it fresh.
- "Persist to settings.json" at an agy permission prompt fails harmlessly in the Sandbox, because `settings.json` is read-only there. A user without a `settings.json` gets one from such a prompt: agy writes it, not orch, and it is read-only from the next launch on.
