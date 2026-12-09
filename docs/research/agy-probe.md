# agy 1.5.26 hands-on probe

Observed on 2026-12-08/09 against `agy --version` = **1.5.26** (`~/.local/bin/agy`, a 320 MB stripped Go binary). The binary was not updated or changed.

Account: a signed-in Gemini Enterprise / GCP account (`plan_tier: gcp-ge-standard-tier`). Several permission results below depend on that account's admin policy, and they are marked where that matters.

## Method

- **How agy ran.** In tmux PTYs (120×40) with `pipe-pane` capturing raw output, inside throwaway git repos under the scratch dir (`ws1`, `ws2`, `ws3`).
- **Hooks.** Wired either from a workspace `.agents/hooks.json` or from an `--add-dir` directory, every event pointing at [`hook.sh`](agy-probe/hook.sh). The script logs stdin, cwd and env, and replies from a file so each reply can be varied.
- **Statusline.** Wired through `--settings` to [`status.sh`](agy-probe/status.sh), which logs its stdin.
- **Model.** `gemini-3.8-flash-low`, one-line prompts.
- **Sandbox runs.** [`bw.sh`](agy-probe/bw.sh) mirrors `crates/orch-agent/src/sandbox.rs`: read-only `/`, tmpfs `HOME` and `XDG_RUNTIME_DIR`, `--clearenv`.
- **Helpers.** [`view.py`](agy-probe/view.py) merges hooks and statusline on one timeline. [`pty.py`](agy-probe/pty.py) counts escape sequences. Scrubbed raw payloads are in [`agy-probe/payloads/`](agy-probe/payloads/).

**Labels.** Every statement below is **seen** unless it is tagged *(docs)*. *(docs)* means it comes only from `agy changelog` or the bundled docs (`~/.gemini/antigravity-cli/builtin/skills/agy-customizations/docs/hooks.md`). Facts from the 1.2.17 probe on `research/agy-probe` were re-checked and are not relied on.

The earlier part of this session ran inside orch's Sandbox by mistake. There, agy could not see its config or credentials and every command, even `-p "/hooks"`, asked for sign-in. The probe was then restarted unsandboxed.

---

## 1. Config injection

### `--settings`

- **What it accepts.** `--settings '<json>'` or `--settings <file>` accepts **exactly the keys that `-p /config` lists**:
  - `agentMode`, `allowNonWorkspaceAccess`, `altScreenMode`, `artifactReviewPolicy`, `clearScrollbackOnResize`
  - `colorScheme`, `contextWindow`, `copyOnSelect`, `customModelsConfig`, `darkColorScheme`, `disableSlashCommands`
  - `editor`, `editorMode`, `enableTerminalSandbox`, `gcp`, `hideActiveItems`, `historySize`, `lightColorScheme`
  - `model`, `modelProvider`, `notifications`, `orchestrator`, `permissions`, `pickerGrouping`, `queuedMessages`
  - `runningLightSpeed`, `sandboxProxy`, `seasonalThemesOff`, `seasonalThemesOptIn`, `showFeedbackSurvey`, `showThinking`, `showTips`
  - **`statusLine`**, **`title`**, `toolPermission`, **`trustedWorkspaces`**, `useG1Credits`, `useTerminalCursor`, `verbosity`, `vimInsertFirst`
- **Validation is strict.** An unknown key aborts the run: `Error: --settings: unknown setting "bogusKey"`, exit 1. A bad value also aborts, e.g. `invalid value for setting "toolPermission"`. `hooks`, `hooksPath`, `mcpServers`, `plugins`, `env`, `configDir`, `sandbox` and `windowTitle` are all rejected as unknown. **Hooks cannot be injected through `--settings`.**
- **Valid enum values.**
  - `toolPermission`: `request-review | always-proceed | proceed-in-sandbox | strict`.
  - `agentMode`: `auto | accept-edits | plan`.
  - The `--mode` flag accepts `accept-edits | auto | plan`; anything else gets a warning that lists those three.
- **It replaces top-level keys; it does not merge them.** With `--settings` carrying `permissions` and `trustedWorkspaces`, `/config` and `/permissions` showed only the injected lists. The user's own allow list and trusted workspaces were gone for that run.
- **It applies to that run only.**
  - The user's `settings.json` stayed byte-identical after every `--settings` run.
  - In a throwaway HOME, choosing "always allow … (Persist to settings.json)" at a prompt wrote **only the new rule**, merged into the file's existing contents. The `--settings` overrides did not leak into the file.
- **`statusLine`** `{type:"command", command}` and **`title`** `{type:"command", command}` both work through `--settings`. `title`'s stdout became the OSC 2 window title.

### Where hooks are read from

strace of a turn, plus live runs:

| Location | Read? |
|---|---|
| `~/.gemini/config/hooks.json` (user) | opened (ENOENT here); *(docs)* user scope |
| `<workspace>/.agents/hooks.json` | **seen**, once the workspace is trusted |
| `<--add-dir dir>/.agents/hooks.json` | **seen**, even when that dir is not trusted (below) |
| `<plugin>/hooks.json` | *(docs)* |

- Hook commands run with **cwd = the directory that holds `hooks.json`**, i.e. `…/.agents`.
- `cli.log` logs `loaded N named hooks from M hooks.json file(s)` each time hooks reload.

### `--add-dir` as a per-launch hook carrier

- **It works.** `agy --add-dir <dir>` loaded `<dir>/.agents/hooks.json`, and all events fired. Nothing was written to the Worktree or to the user's config.
- **No trust prompt.** An `--add-dir` that is not in `trustedWorkspaces` raised no trust prompt, and its hooks still loaded. Trust is only checked for the launch cwd.
- **Gotcha: the workspace list is ordered, and the first entry becomes the agent's cwd.**
  - With `--add-dir <probe>/hookdir` launched from `<probe>/ws2`: `workspacePaths = [hookdir, ws2]`, and `pwd` run by the agent printed `<probe>/hookdir`.
  - With `--add-dir <probe>/zzhooks`: `workspacePaths = [ws2, zzhooks]`, and `pwd` printed `ws2`.
  - Both runs fit a lexical sort; only these two cases were seen.
- **The added dir is a full workspace.** The model can read and write there.

### Env vars and flags that might move config

- **Nothing moves the config or state dir except `HOME`.**
  - Tried, each set to an empty dir, while `-p /config` still showed the user's trusted workspaces and nothing was created in the dir: `ANTIGRAVITY_GEMINI_DIR`, `GEMINI_HOME`, `ANTIGRAVITY_APP_DATA_DIR`, `JETSKI_APP_DATA_DIR`, `ANTIGRAVITY_EXECUTABLE_DATA_DIR`, `ANTIGRAVITY_SIDECAR_APP_DATA_DIR`, `XDG_CONFIG_HOME`, `GEMINI_CLI_HOME`, `GEMINI_DIR`.
  - `ANTIGRAVITY_CONFIG_REL_DIR=.probecfg` also had no effect.
- **Env vars that matter** (from `strings`, effect seen unless tagged):
  - `AGY_CLI_OSC7501=on`: state reporting in the PTY (§5).
  - `AGY_CLI_FORCE_FILE_TOKEN_STORAGE`: file token storage (sign-in worked with it and without it, §2).
  - `AGY_CLI_GRAPHICS`, `AGY_CLI_HIDE_LOGO`, `AGY_CLI_AUTO_COMPACT_OVERRIDE`, `ANTIGRAVITY_DISABLE_EMBEDDED_RIPGREP` *(docs)*.
  - `AGY_CLI_DISABLE_AUTO_UPDATE` (string only, untested).
  - `GEMINI_API_KEY` together with `modelProvider` *(docs)*.

### Workspace trust

- **The screen still appears.** A fresh `git init` repo with no `trustedWorkspaces` entry gets a full-screen "Do you trust the contents of this project?" on the **alt screen** (`?1049h`).
- **It does not block the initial prompt, but that turn runs without hooks.** With `-i "say ok"`, the model answered *behind* the trust screen: the statusline showed a conversation id and growing token counts. `cli.log` said `loaded 0 named hooks`, and **no hook fired for that turn** (no SessionStart, no Stop). While the screen is open the statusline sits at `agent_state: "initializing"`. After the user accepts, hooks reload (`loaded 1 named hooks`).
- **Accepting writes the user's config.** The cwd was appended to `trustedWorkspaces` in `~/.gemini/antigravity-cli/settings.json`, even though `--settings` was in use without a `trustedWorkspaces` key. The probe removed that entry by restoring the file from a backup.
- **`--settings '{"trustedWorkspaces":["<worktree>"]}'` skips the screen** for that run only, with no write.

### Local plugin dir per launch

- No flag for it. *(docs)* Plugins come from `plugins/` in a customization root or from `plugins.json` (user or workspace). Not tested via `--add-dir`.

---

## 2. Sandbox

### What agy touches in `$HOME`

From `strace -f -e trace=openat,connect,mkdir,rename,unlink,execve` of one headless `-p` turn:

- **Reads:**
  - `~/.gemini/antigravity-cli/{settings.json, installation_id, jetski_state.pbtxt, builtin/**, implicit/*.pb, cache/*, conversations, brain/<id>}`
  - `~/.gemini/config/{config.json, mcp_config.json, projects/*.json, plugins/, skills*, plugins.json…}`, plus `hooks.json`, `rules`, `agents`, `global_workflows` (ENOENT here)
  - `~/.gemini/{skills,plugins}`, `~/.agents/skills/**` (user skills), `~/.gitconfig`, `~/.config/antigravity/credential-user-scope`
- **Writes:**
  - `~/.gemini/antigravity-cli/`: `brain/<id>/…`, `conversations/<id>.db*`, `conversation_summaries.db*`, `jetbox_summaries_proto.pb`, `cache/{last_conversations,onboarding}.json`, `cli.log`, `log/cli-*.log`, `presence/<id>.lock`, `crashes/`, `history.jsonl` (prompt history), `annotations/`, `implicit/`
  - Worktrees for `branch` subagents: `worktrees/<root-id>/…` (§7)
  - `~/.config/antigravity/credential-user-scope` (mtime changes on every run)
  - **`~/.local/bin/.update_test*`**: a self-update write test, created and unlinked
- **Programs run:** `git`.
- **Sockets:** DNS through `/run/systemd/resolve/io.systemd.Resolve`, TCP 443, and **the D-Bus session bus**.

### Credentials

- **Normally the Secret Service keyring.** agy connects to D-Bus (`org.freedesktop.secrets`) and did **not** open the token file.
- **The keyring is independent of `HOME`.** With `HOME=<empty dir>` and D-Bus available, agy was signed in. Without D-Bus it was not.
- **File fallback: `~/.gemini/antigravity-cli/antigravity-oauth-token`** (0600).
  - With D-Bus removed and only that file present, agy was signed in, with or without `AGY_CLI_FORCE_FILE_TOKEN_STORAGE=1`.
  - agy **rewrote** the real token file during the no-D-Bus runs (its mtime changed). Sign-in still worked afterwards.

### Under bwrap

- **A full turn works under the bwrap layout that mirrors orch's.** Variant `strict` in `bw.sh`: tmpfs `HOME` and `XDG_RUNTIME_DIR`, `--clearenv`, no D-Bus.
  - **Binds:**
    - `~/.gemini/antigravity-cli` read-write
    - `~/.gemini/config` read-only
    - `antigravity-cli/settings.json` and `antigravity-cli/builtin` read-only again
    - `~/.agents`, `~/.gitconfig` and `~/.local/bin` read-only
  - **Env:** `PATH HOME USER LANG TERM COLORTERM XDG_RUNTIME_DIR TMPDIR`.
  - **Result:** signed in (`agy usage --json` succeeded), a TUI turn with a write and a shell command completed, hooks via `--add-dir` and the statusline fired, and no onboarding appeared.
- **Nothing in `$HOME` mounted:** "Please sign in". **Whole `~/.gemini` read-write:** works.
- **Read-only `settings.json`.** Choosing "Persist to settings.json" fails cleanly: `failed to persist CLI permissions: atomic rename … settings.json` in `cli.log`. The command still ran, and the file was untouched.
- **No network** (`--unshare-net`): the launch failed with `failed to construct executor: plan model not specified` (§4 "failed turn").

### Redirected config dir and onboarding

- **A fresh `~/.gemini` triggers first-run onboarding** (theme picker, then more pages). This happened with a fresh `HOME` holding only the token file, no D-Bus. The `-i` prompt still ran behind it, and hooks fired.
- **Onboarding state** is `antigravity-cli/cache/onboarding.json` `{consumerOnboardingComplete, enterpriseOnboardingComplete, onboardingComplete, previousAuthMethod}`.
- **Pre-seeding skips it.** Copying the token file and `cache/onboarding.json` into a fresh `~/.gemini/antigravity-cli/` gave no onboarding and a signed-in session.

---

## 3. Launch and resume

### Choosing or learning the Conversation id

- **orch cannot choose the id.**
  - `--conversation <unused uuid>` in **print mode**: `Error: conversation "<id>" not found`, a JSON result with `status:"ERROR"`, exit 1.
  - **Interactively** it silently started a new Conversation with a **different** id. No warning was visible on screen.
- **Where to learn the id, and how early:**
  - **Statusline** `conversation_id`/`session_id`:
    - empty in the first call
    - set about **0.3–0.6 s** after a launch with `-i`, or immediately on a resume
    - on a fresh launch *without* a prompt, empty until the first prompt
  - **SessionStart hook** `conversationId`, plus env `ANTIGRAVITY_CONVERSATION_ID` on every hook. It fires when the first prompt of a new Conversation is submitted, not at process start.
  - **Exit text:** `Resume with -c (or command below): agy --conversation=<id>`.
  - **Headless JSON** `conversation_id`.
- **The id can change inside one process.** `/fork` switched the TUI to a new id: the statusline reported it right away, and no hook fired. *(docs)* `/resume <id>` and `/clear` also switch.

### Launch and resume flags

- **Initial prompt.** `-i/--prompt-interactive "<prompt>"` starts the TUI with the prompt already submitted.
- **Resume.** `--conversation <id>` (aliases `-r`, `--resume`) works together with `--mode plan`.
  - The statusline showed `cycle_mode:"plan"` and the stored `conversation_title`.
  - No hook fired on resume until the next prompt.
  - `-c/--continue` resumes the most recent Conversation *(help)*.

### Modes

- **`--mode` values:** `accept-edits`, `plan`, `auto`. Omitting the flag gives the default mode.
- **Auto is account-dependent.** `--mode auto` printed `warning: --mode auto is not available for this account; continuing in the default mode.` *(docs)* Auto needs the terminal sandbox, and Enterprise accounts follow admin policy.
- **In-session changes.** Shift+Tab cycles default → accept-edits → plan → default. The statusline field `cycle_mode` is `"accept-edits"` or `"plan"` and **absent in default**. No hook fires on a mode change.
- **Prompt line text:** "Accept-edits mode: file edits auto-approved", "Plan mode: research & plan only".
- **`--dangerously-skip-permissions` did not suppress command prompts** on this account: `date` and `touch` still prompted. File writes inside the workspace were auto-approved, as in every mode. User deny rules still applied.

### Permission rules on this account

- Every shell command prompted in default mode. That held:
  - with the user's own `command(ls)` allow rule,
  - with an injected `command(echo probe-allow)` rule,
  - with `toolPermission: "always-proceed"` (shown as active in `/config`).
- `config.json` has `permissionPreset: AGENT_PERMISSION_PRESET_REQUEST_REVIEW` and `autoExecutionPolicy: CASCADE_COMMANDS_AUTO_EXECUTION_OFF`.
- **Deny and ask rules did work.** `rm` hit "Matches user-configured deny rule", and `touch` was asked. Allow rules never visibly took effect here.

---

## 4. Hooks

Config format, from the docs and confirmed: `{"<name>": {"PreToolUse": [{"matcher": "*", "hooks": [{"type": "command", "command": "...", "timeout": 30}]}], "Stop": [{"type": "command", "command": "..."}], ...}}`. The default timeout is 30 s *(docs)*.

### Events

| Event | Fired when (seen) |
|---|---|
| `SessionStart` | When the **first prompt** of a new Conversation is submitted, before the first `PreInvocation`. Also for each subagent, and again in a forked or new Conversation. **Not** on process start, **not** on resume. |
| `PreInvocation` / `PostInvocation` | Around every model call (`invocationNum`, `initialNumSteps`). The first `PreInvocation` of a turn is the only "prompt submitted" signal. |
| `PreToolUse` | Before each tool call, **including `ask_question`** (a question to the user) and calls a permission rule later denies. |
| `PostToolUse` | After a tool ran, with `result` (and `error`). **Not** sent for calls denied by a rule or a hook. For a prompted call it arrives only after the user answers. |
| `Stop` | Once per turn, on normal completion (`terminationReason:"NO_TOOL_CALL"`, `fullyIdle`, `executionNum`, `continuationActive`, `error`). |
| *nothing* | On **Esc interrupt** (no Stop, no PostInvocation; only the statusline goes `idle`), on `/exit`, while a permission prompt or question is open, on a mode change, on `/rename`, on `/fork`. `UserPromptSubmit`, `SessionEnd`, `Notification` and `SubagentStop` keys were accepted in `hooks.json` but never fired. |

### Payloads

One scrubbed payload per event and variant is in [`payloads/hooks-one-per-event.jsonl`](agy-probe/payloads/hooks-one-per-event.jsonl).

- **Common fields:** `conversationId`, `rootConversationId`, `workspacePaths`, `transcriptPath` (`~/.gemini/antigravity-cli/brain/<id>/.system_generated/logs/transcript_full.jsonl`), `artifactDirectoryPath`, `modelName`, `lastUserInput`, `hookEventName`, `cwd`.
  - `cwd` is the **agent's** working directory, not the hook's.
- **Tool events add** `stepIdx` and `toolCall {id, name, args}`. `toolCall.id` links each `PreToolUse` to its `PostToolUse`.
- **Hook process env:** agy's own environment, inherited unchanged, plus `ANTIGRAVITY_CONVERSATION_ID`. `PWD` is the `.agents` dir. See [`payloads/hook-env.txt`](agy-probe/payloads/hook-env.txt).
- **Failed turn.**
  - A launch with no network showed `⚠ failed to construct executor…` and fired **no hook at all**. The statusline stayed `idle`. Only OSC 7501 said `state=error` (§5).
  - *(docs)* For a model error mid-turn, `Stop` carries `terminationReason:"ERROR"` and `error`. Not reproduced.

### PreToolUse reply protocol

Each reply was tested on the same command, `echo probe-allow` or `date`. On this account the normal policy prompts for every command.

| Hook stdout / exit | Result |
|---|---|
| `{"decision":"deny","reason":"r"}` | Blocked. The tool result reads `tool call denied by pre-tool hook: r`. No PostToolUse. |
| **`{}`** (valid JSON, no decision) | **Blocked** (`tool call denied by pre-tool hook: `), including under `--dangerously-skip-permissions`. *Not* neutral. |
| `{"decision":"ask"}` | Normal prompt. |
| `{"decision":"force_ask","reason":"r"}` | Prompt with a `Reason: r` line. |
| `{"decision":"allow"}` | **Still prompted** here, even for an allow-ruled command and under `--dangerously-skip-permissions`. *(docs)* 1.5.7 says a hook's approval cannot bypass admin-enforced review. Whether `allow` auto-approves on a non-Enterprise account was **not** observed. |
| `{"decision":"allow","overwrite":{"CommandLine":"echo REWRITTEN"}}` | The rewritten command ran, prompted first. The tool result is prefixed "A pre-tool hook changed the arguments…". |
| empty stdout, exit 0 | Fails open to agy's own policy (here: prompt). |
| exit 2 (even with deny JSON), invalid JSON, unknown decision, timeout | Fails open (prompt). `cli.log` logs `pre-tool hook … failed: … exit status 2`, `not json`, `returned unrecognized decision "block"`, or `command timed out after 5s`. |

- **Timeouts.** A hook with `"timeout": 5` that slept 12 s held the agent for **5.3 s**, then agy fell back to its policy. The process group is killed *(docs 1.5.14)*.
- **Consequence for orch:** a Guard hook must always print an explicit `decision`. "Let agy decide" is `{"decision":"ask"}`. An empty or failing reply also falls back to agy's policy, but `{}` denies.

### Tool names and argument shapes seen in hooks

| Tool | Args |
|---|---|
| `write_file` | `{Path, Content}` |
| `read_file` | `{Path}` |
| `edit_file` | `{Path, Target, Replacement}` |
| `run_command` | `{CommandLine, WaitMsBeforeAsync, toolSummary}` |
| `ask_question` | `{questions:[{question, options[], is_multi_select}]}`; PostToolUse `result` is `"Duration: 19s\nA1: <answer>"` |
| `invoke_subagent` | `{Prompt, Role, TypeName, Workspace}` (`Workspace`: `inherit` \| `share` \| `branch`) |
| `send_message` | `{Recipient, Message}` |

- **The headless `init` event advertises 60 tools.** The names differ from the ones the hooks reported for this model:
  - `ask_custom_permission ask_permission ask_question browser_click_element browser_drag_pixel_to_pixel browser_get_dom browser_get_network_request browser_input browser_list_network_requests browser_mouse_down browser_mouse_up browser_move_mouse browser_press_key browser_refresh_page browser_resize_window browser_scroll browser_scroll_dom browser_select_option browser_subagent call_mcp_tool capture_browser_console_logs capture_browser_screenshot click_browser_pixel command_status define_subagent delete_knowledge execute_browser_javascript find_by_name finish generate_image grep_search invoke_subagent list_browser_pages list_dir list_permissions list_plugin_accounts list_resources manage_inbox manage_subagents manage_task multi_replace_file_content notebook_edit notebook_execution open_browser_url read_browser_page read_resource read_url_content replace_file_content run_command run_workflow schedule search_marketplace search_web sed_file send_command_input send_message view_file wait wait_5_seconds write_to_file`
  - A write guard must therefore match `write_file|write_to_file|edit_file|replace_file_content|multi_replace_file_content|sed_file|notebook_edit`.
  - MCP calls go through `call_mcp_tool`, and browser tools are `browser_*`. Neither was exercised.

---

## 5. Statusline and needs-input signals

Configured as `statusLine:{type:"command",command}`. Samples are in [`payloads/statusline-samples.jsonl`](agy-probe/payloads/statusline-samples.jsonl).

### Payload

- **All keys seen:** `cwd`, `session_id`, `conversation_id`, `conversation_title`, `transcript_path`, `model{id,display_name,effort}`, `workspace{current_dir,project_dir}`, `version`, `context_window{…}`, `exceeds_200k_tokens`, `product:"antigravity"`, `quota{…}`, `agent_state`, `tool_confirmation_pending`, `cycle_mode`, `subagents[]`, `pending_input_count` (a queued message), `vcs{type}`, `sandbox{enabled}`, `plan_tier`, `email`, `terminal_width`.
- **`transcript_path` is wrong.** It points at `~/.gemini/antigravity/brain/…`, which does not exist. The real path is `~/.gemini/antigravity-cli/brain/…`, as in the hook payloads. Same as in 1.2.17.

### When the command runs

- Once at start (`agent_state:"authenticating"`).
- About every **0.3 s while working** (median gap 0.30 s).
- On every state change.
- **Not** while idle or while a prompt waits: the gaps there were 8–39 s, until the next change.

### Fields per state

| State | Fields |
|---|---|
| starting | `agent_state:"authenticating"` → `"initializing"` (also held while the trust screen is open) → `"idle"` or `"working"` |
| Working | `agent_state:"working"` |
| waiting on a **permission prompt** | `agent_state:"tool_use"` + **`tool_confirmation_pending:true`**. The field disappears when answered. **No hook fires.** |
| waiting on a **question** | `agent_state:"tool_use"` without `tool_confirmation_pending`. The hook side has `PreToolUse` with `toolCall.name == "ask_question"`. |
| Idle | `agent_state:"idle"`. Also after an Esc interrupt, where it is the **only** signal. |
| errored | **No field.** A failed launch left `idle`. |
| mode | `cycle_mode` (absent means default) |

### Other needs-input signals in the PTY

- **OSC 7501** with `AGY_CLI_OSC7501=on`. Without it, agy only sends the `ESC]7501;?` query and gets no answer under tmux. Each state change emits `ESC]7501;state=<s>[:kind=<k>]:app=antigravity[:msg=<base64>]`:
  - `state=working`, `state=idle`
  - `state=done:msg=<last reply>`
  - `state=blocked:kind=permission:msg="Approve Bash: uname -s"`
  - `state=blocked:kind=question:msg="Tea or coffee?"`
  - `state=blocked:kind=auth:msg="Sign in required"`
  - `state=error:msg="failed to construct executor…"`
  - See [`payloads/osc7501.txt`](agy-probe/payloads/osc7501.txt).
- **OSC 9 + BEL** with `"notifications": true` (injectable via `--settings`):
  - `ESC]9;Antigravity CLI needs tool confirmation` (also sent for questions)
  - `ESC]9;Antigravity CLI is ready for input`
  - plus a bare BEL
- **Without those, there is no BEL, no OSC 9 and no hook while a prompt is open.**

---

## 6. Usage

### Statusline

- **`context_window`:** `{total_input_tokens, total_output_tokens, context_window_size (1048576 for 3.8 Flash), used_percentage, remaining_percentage, current_usage{input_tokens, output_tokens, cache_creation_input_tokens, cache_read_input_tokens}}`, plus `exceeds_200k_tokens`.
- **`quota`:** keyed by **model id** (`gemini-3.8-flash-low`, `claude-opus-5-5-high`, … 32 entries), each `{remaining_fraction, reset_time, reset_in_seconds}`. On this account every entry was `1` with `reset_time:"1970-01-01T00:00:00Z"`, so no windows showed.
- **No `cost` field was seen**, though *(docs 1.1.21)* says one exists.

### `agy usage --json`

- Exists (1.5.22+): `command.data.groups[{name:"All Models", description, buckets[{id, name, remaining_fraction, reset_time}]}]`. See [`payloads/usage.json`](agy-probe/payloads/usage.json).
- The group description says: "Gemini Pro, Gemini Flash, and Claude/GPT models have separate quota pools, each with a per-week and per-5-hour cap; this shows the one closest to being reached." The pool names and windows are not machine-readable.

### Headless results

`usage{input_tokens, output_tokens, thinking_tokens, cache_read_tokens, total_tokens}`.

---

## 7. Subagents

Scrubbed records are in [`payloads/hooks-one-per-event.jsonl`](agy-probe/payloads/hooks-one-per-event.jsonl) and [`payloads/subagent-record.json`](agy-probe/payloads/subagent-record.json).

### In hooks

- **Spawn.** The parent's `PreToolUse`/`PostToolUse` for `invoke_subagent`. The PostToolUse `result` names the child: `{"conversationId", "logAbsoluteUri": "file://…/brain/<child>/.system_generated/logs/transcript.jsonl", "workspaceUris"}`.
- **The child's own hooks.** It gets its own `SessionStart`, tool events and `Stop`, all carrying `conversationId = <child>` and **`rootConversationId = <parent>`**. Env `ANTIGRAVITY_CONVERSATION_ID` is the child's id.
- **Reporting back.** The child calls `send_message {Recipient: <parent id>, Message}`.
- **Idle means `fullyIdle:true` on the root.** The parent's own `Stop` came first with `fullyIdle:false` while the child ran, and the statusline already said `idle`. The child's `Stop` had `fullyIdle:true`, followed by the parent's second `Stop` with `fullyIdle:true` once it had read the reply.
- **Not observed:** a subagent's failure.

### In the statusline

- `subagents:[{name:"self", role:"<prompt>", model, status:"running"|"completed"}]`, with no conversation id.

### On disk

- **Transcripts:** `brain/<id>/.system_generated/logs/{transcript.jsonl, transcript_full.jsonl}` (plus `chunks/`). Format, as in [`payloads/transcript_full-sample.jsonl`](agy-probe/payloads/transcript_full-sample.jsonl):
  - Each line is `{step_index, source: USER_EXPLICIT|MODEL|SYSTEM, type: USER_INPUT|PLANNER_RESPONSE|GENERIC|SYSTEM_MESSAGE, status: DONE|ERROR|CANCELED, created_at, content, model, input_tokens, cache_read_tokens, output_tokens, tool_calls[{name,args}], error}`.
  - Tool results are `GENERIC` steps.
  - `transcript.jsonl` JSON-encodes argument values as strings; `transcript_full.jsonl` keeps them typed.
- **Parent records:**
  - `brain/<parent>/.system_generated/subagents/<child>.json`: `{conversationId, subagentDescriptor{typeName, role}, state: "SUBAGENT_STATE_ALIVE", spawnStepIndex, workspaceUris}`
  - `messages/` holds the delivered messages.

### Worktree isolation

- **`Workspace:"branch"` gives the child its own git worktree,** created by agy:
  - at `~/.gemini/antigravity-cli/worktrees/<root-id>/subagent-<Role>-<type>-<hash>`
  - on branch `subagent-<Role>-<type>-<hash>`
  - registered in the repo's `git worktree list`, so agy writes into the repo's `.git`
- **The child's view.** Its `cwd` is that worktree, and its `workspacePaths` are `[worktree, parent workspace]`.
- **Hooks fire twice in that child,** because the worktree carries its own copy of the (untracked) `.agents/hooks.json`. *(docs 1.5.5)* Uncommitted and untracked files are copied.
- **No hook asks orch to create or remove the worktree.** No `WorktreeCreate` equivalent was seen.
- **`agy conversations clean` leaves it behind.** It deleted the Conversation databases but left the worktree, its branch, and the `brain/` dirs.

---

## 8. Drafts

### Print mode

- `-p/--print "<prompt>"` (aliases `--prompt`). The prompt must be the flag's value. `-p --output-format json` fails: `-p took "--output-format" as its prompt`.
- **Piped stdin is ignored with text input.** `echo "secret is zebra" | agy -p "what is the secret?"`: the model never saw it.
- **Stdin works with `--input-format stream-json`:**
  - one NDJSON line per turn, `{"event":"user","message":{"content":"…"}}`
  - needs `--output-format stream-json` and `-p ""`
  - other shapes are rejected: `missing the "event" field`, `ignoring unsupported stream input message event`
- **`--output-format json` result:** `{conversation_id, status: SUCCESS|ERROR, response, error?, duration_seconds, num_turns, usage{…}, finished_reason?, denied_actions?[{action, display_name}]}`.
- **`stream-json` events:**
  - `init{cwd, tools[], model, permission_mode}`
  - `step_update{conversation_id, step_index, state: ACTIVE|DONE, step_type: user_input|system_message|agent_response|tool, text_delta?, tool_name?, tool_info?, usage?}`
  - `result{…}` as in json
  - See [`payloads/print-stream-json.jsonl`](agy-probe/payloads/print-stream-json.jsonl) and [`print-stream-json-input.jsonl`](agy-probe/payloads/print-stream-json-input.jsonl).
- **Headless cannot prompt.** A command that needed approval was **auto-denied**, with a stderr hint and `denied_actions:[{"action":"command","display_name":"Bash"}]`, while the run still reported `status:"SUCCESS"`. See [`payloads/print-json-denied.json`](agy-probe/payloads/print-json-denied.json).
- **Workspace hooks fire in `-p` runs.** *(docs 1.4.7)* The statusline and title commands do not run in print mode.
- **Timeouts.** *(docs)* `--print-timeout` defaults to 0 (wait forever). When it expires, the exit code is 3 and the output is partial with `finished_reason:"print_timeout"`. A model error gives exit 3 and an `AGY_ERROR:` JSON line on stderr.
- **Read-only.** There is no read-only tool flag. `--mode plan` is the closest. In a plan-mode `-p` it wrote an `implementation_plan.md` into the Conversation's own `brain/` dir, not the workspace.

### Forking or reading without appending

- `-p --conversation <id>` **appends to the live Conversation**: the transcript grew from 21 to 26 lines.
- Copying `conversations/<id>.db` to a new uuid and resuming it fails: `trajectory not found`.
- `/fork` exists only in the TUI (`-p /help` does not list it) and switches the TUI to the fork.
- **So there is no headless fork.** A Draft that must not touch the live Conversation has to be a fresh `-p` Conversation, which still leaves that new Conversation on disk.

---

## 9. Titles

- **agy names Conversations itself.** After the first turn, the statusline gained `conversation_title:"Reply With Ok"`.
- **`/rename <title>`** updated `conversation_title` in the next statusline call, about 1 s later, with no hook.
- **The title persists.** After resume, the statusline reported it at once.
- **Storage:** sqlite `~/.gemini/antigravity-cli/conversation_summaries.db`, table `conversation_summaries(conversation_id, title, preview, step_count, …, parent_conversation_id, not_fully_idle, killed, …)`, and `jetbox_summaries_proto.pb`. It is not in the transcript.
- *(docs 1.1.27)* The `title` (window title) command gets the same payload, including `conversation_title`.

---

## 10. Terminal

The same set appeared in every session ([`pty.py`](agy-probe/pty.py) counts):

- **At startup:**
  - queries `OSC 7501 ?` and `OSC 11 ?` (background colour), and `CSI 6n` (cursor position)
  - `CSI >4m` / `CSI >4;2m` (modifyOtherKeys)
  - kitty keyboard protocol: `CSI >5u`, `CSI ?u` query, `CSI <1u` on exit
  - `?1h`/`?1l` (DECCKM)
- **Alt screen** (`?1049h`) is briefly entered and left once at startup, and used for the trust screen. The main TUI is inline on the normal screen.
- **Heavy use of** `?2026h/l` (synchronized output), `?2004h/l` (bracketed paste), `?25h/l` (cursor) and `?2027h/l` (grapheme clusters).
- **No mouse tracking** (`?1000/1002/1003/1006`). No OSC 8, no OSC 52.
- **OSC 2 window title** from the `title` command (`PROBE-TITLE`), cleared on exit.
- **Notifications** as in §5 (OSC 7501 / OSC 9 / BEL) only when enabled.

---

## Side effects on the user's agy state, and cleanup

| Effect | Cleanup |
|---|---|
| 30 Conversations created (`conversations/*.db`, `brain/<id>`, `annotations/<id>.pbtxt`) | `agy conversations clean --yes <ids>` removed the databases. The leftover `brain/` and `annotations/` entries, all newer than the probe's start, were deleted. |
| One trusted-workspace entry appended to `settings.json` by accepting the trust prompt | The file was restored byte-for-byte from a backup taken before the probe, and verified identical at the end. |
| 73 prompt lines appended to `history.jsonl` | Lines whose `workspace` was the probe's scratch dir were removed. A backup was kept in the scratch dir. |
| A `branch`-subagent git worktree in `~/.gemini/antigravity-cli/worktrees/` | Removed with `git worktree remove`; it lived in a throwaway repo. |
| `antigravity-oauth-token` rewritten during no-D-Bus runs; `~/.config/antigravity/credential-user-scope` re-touched | Left as is. Sign-in still works. |
| `cli.log`, `log/cli-*.log`, `implicit/*.pb`, `conversation_summaries.db`, `jetbox_summaries_proto.pb`, `cache/*` updated | Left as is; agy's own bookkeeping. |
| `~/.gemini/antigravity/annotations/05d3…pbtxt` (the desktop app's dir), dated during the probe | Left as is; its origin is unclear. |

---

## Implications for the adapter

### (a) How to inject hooks and statusline without writing the user's config

Recommended: **`--settings` JSON plus an orch-owned `--add-dir` hooks directory, with every launch, resume and restart.**

**1. `--settings`.**
- It carries:
  - `statusLine: {type:"command", command:"<orch> tap --session <id>"}`
  - `trustedWorkspaces: [<worktree>]`, which skips the trust screen, so the initial prompt's turn is observed and nothing is persisted
  - `notifications: false`
  - Preset-derived `permissions`
- `--settings` **replaces** top-level keys. orch must therefore **merge** the user's own `permissions` (from `~/.gemini/antigravity-cli/settings.json`) with the Preset's allow/deny before injecting them. Otherwise the user's rules vanish for the run.
- Validation is strict, so orch must only send keys from the list in §1. An unknown key kills the launch.
- `user_statusline_command` can read the user's `statusLine` from the same file.

**2. Hooks via `--add-dir <orch dir>`** holding `.agents/hooks.json`:
- `PreToolUse`, `PostToolUse`, `SessionStart`, `PreInvocation`, `Stop` and `PostInvocation` → `orch hook --session <id>`.
- The directory is written per Session by orch (e.g. in `prepare`/`render_profile`). In the Sandbox it is mounted read-only.
- Why:
  - Nothing goes into the Worktree. A workspace `.agents/hooks.json` would show up in `git status`, be copied into `branch` subagent worktrees, and fire twice there.
  - Nothing goes into `~/.gemini/config/hooks.json`.
  - It works sandboxed and unsandboxed alike.
- **Constraint:** the dir must sort *after* the Worktree path, or agy runs commands in it (§1).
  - Example: `/home/u/.local/state/...` sorts *before* `/home/u/repos/...`, so that would break.
  - Verify the ordering rule before relying on it, and assert at launch that `workspacePaths[0]` in `SessionStart` equals the Worktree.
- **Fallback (sandboxed Sessions only), if the ordering proves fragile:** project an orch-built `~/.gemini/config` (with `hooks.json`) into the Sandbox, as the Claude and pi Agent profiles do.

**3. Not via HOME redirection.** No env var moves the config dir. A changed `HOME` leaks into every child process, and a fresh `~/.gemini` needs pre-seeding (token file, `cache/onboarding.json`).

### (b) `sandbox_needs`

Paths below are relative to `$HOME`.

- **writable:** `.gemini/antigravity-cli`.
  - It holds Conversations, `brain`, sqlite, logs, presence locks, `history.jsonl`, the subagent `worktrees/`, and the **file token `antigravity-oauth-token`**.
  - agy rewrites files there with temp-file-plus-rename, so the directory itself must be writable.
- **carve_outs** (read-only inside the writable dir): `.gemini/antigravity-cli/settings.json`.
  - This is protected config. agy's "persist to settings.json" then fails harmlessly.
  - Consider `bin/` too.
  - Do **not** carve out `builtin/`: agy re-extracts it on update.
- **read_only:**
  - `.gemini/config`: `config.json`, `mcp_config.json`, `projects/`, `plugins/`, `sidecars/`, `node_modules/`, a user `hooks.json` if any. This is protected config.
  - `.gemini/skills` and `.gemini/plugins` (if present), `.agents` (user skills), `.local/bin/agy`, the orch hooks dir.
  - agy's self-update test write into `.local/bin` then fails. No visible error was seen.
- **hidden / not needed:**
  - `.config/antigravity/credential-user-scope`: not needed with the file token.
  - **D-Bus:** leave it out. It exposes the whole Secret Service, and the file token suffices.
  - `.gemini/antigravity` (the desktop app's state): not needed.
- **env:** nothing beyond orch's `KEPT_ENV`. `TERM` must reach the TUI. Optional extras:
  - `AGY_CLI_OSC7501=on`, if the Holder parses it (see (c))
  - `AGY_CLI_DISABLE_AUTO_UPDATE` (untested), to stop update probes
- **network:** HTTPS (443) and DNS (`/run/systemd/resolve` or `/etc/resolv.conf`).
- **Sign-in risk.** If the file token is stale or missing, agy shows a sign-in screen (`agent_state:"authenticating"`, OSC 7501 `blocked:kind=auth`). The user cannot complete OAuth from inside a sandboxed Session without the paste-code flow. `prepare` should check that the file exists.

### (c) Capabilities agy can honestly declare

| Capability | Verdict |
|---|---|
| `hooks` | **yes.** |
| `resume` | **yes.** `--conversation <id> [--mode …]`. `launch_conversation` must return `None`: the id is learned from `SessionStart` or the statusline, and the Daemon should also follow the id in each tap payload, because `/fork`, `/resume` and `/clear` change it without a hook. |
| `usage` | **yes.** `context_window` from the statusline, and per-model `quota` remaining fractions. No cost, and no named quota windows (reset times were epoch 0 on this account). |
| `modes` | **partial.** `--mode accept-edits\|plan\|auto` on launch and resume, with omit meaning default. The current mode is only in the statusline (`cycle_mode`), with no hook. `auto` may be unavailable per account. There is no bypass mode: `--dangerously-skip-permissions` did not stop prompts here. Declare it only if `map_tap` can report mode changes. |
| `guards` | **yes, with caveats.** `PreToolUse` can deny (exit 0, `{"decision":"deny"}`), defer to agy (`ask`) or force a prompt (`force_ask`). `allow` did not auto-approve on this Enterprise account. The answer must always be explicit: `{}` means deny, and a timeout, crash or bad JSON falls back to agy's policy. |
| `subagents` | **yes.** `SessionStart`/`Stop` with `conversationId != rootConversationId`; the parent's `invoke_subagent` PostToolUse gives the child id and transcript. No `WorktreeCreate`-style hook: agy makes its own `branch` worktrees under `~/.gemini/antigravity-cli/worktrees/`, outside orch's Subagent-worktree dir, so `worktree_request` → `None`. |
| `titles` | **yes.** From `conversation_title` in tap payloads (TitleWatch `follow`). |
| `transcripts` | **yes.** `brain/<id>/.system_generated/logs/transcript_full.jsonl`, JSONL steps. Use the hook's `transcriptPath`, not the statusline's, which is wrong. |
| Drafts | **only as a fresh Conversation.** For example `agy -p "" --input-format stream-json --output-format stream-json --mode plan --print-timeout <t>` with instruction plus diff on stdin as one `{"event":"user","message":{"content":…}}` line, without the orch hooks dir. It does not see the live Conversation, and it leaves a new Conversation on disk to clean up. |

### Agent-state mapping

| State | Signal |
|---|---|
| Working | the first `PreInvocation` of a turn (`invocationNum==0`), or statusline `working` |
| Needs input, permission | **statusline only** (`tool_confirmation_pending:true`) |
| Needs input, question | `PreToolUse` with `ask_question` |
| Idle | `Stop` with `fullyIdle:true` for the root, or statusline `idle` (the only signal after an Esc interrupt) |
| Errored | not reported by hooks or the statusline at launch |

This means **`map_tap` has to emit state events, not only `UsageSample`s**, or the Holder has to read OSC 7501 from the PTY. OSC 7501 is the richest single signal: it covers working, idle, done, error, and blocked for permission, question or auth.

### Open risks

1. **Ordering of `--add-dir`.** The ordering rule (lexical?) was inferred from two cases. Getting it wrong silently moves the agent's cwd out of the Worktree.
2. **Permission semantics on non-Enterprise accounts are unverified.** Whether `allow` auto-approves, whether allow rules suppress prompts, and what `--dangerously-skip-permissions` and `auto` do. This account forced review for every command.
3. **Permission prompts and interrupts are invisible to hooks.** Status correctness then rests on the statusline cadence (about 0.3 s while working, nothing while idle) or on OSC 7501.
4. **Trust.** If a launch ever omits the Worktree from `trustedWorkspaces`, the first turn runs unobserved behind the trust screen, and accepting it writes the user's `settings.json`.
5. **The token-file fallback in the Sandbox.** If the user only ever signs in through the keyring, the file may be absent or stale.
6. **agy's own `branch` subagent worktrees** touch the repo's `.git` (a new worktree and branch). They live under `~/.gemini`, outside orch's Guards and Review, and outlive `agy conversations clean`.
7. **Disk growth.** Every Conversation, including Draft one-shots, leaves sqlite plus `brain/` behind. `agy conversations clean` does not remove `brain/` dirs or worktrees.
8. **Fast-moving changelog.** 1.2 → 1.5 changed tool names (`write_to_file` → `write_file`/`edit_file` for this model), hook fields, and fail-open behaviour. Guards should match tool-name sets and tolerate unknown fields.
9. **Not reproduced:** a mid-turn model error, a subagent failure, MCP and browser tool arguments, and the statusline `cost` field.
