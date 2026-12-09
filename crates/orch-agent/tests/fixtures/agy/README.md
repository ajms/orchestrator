Recorded with agy 1.5.26, from the hands-on probe's scrubbed payloads (`docs/research/agy-probe/payloads/`), unless marked derived or re-recorded. The files `record.sh` writes were re-recorded with agy 1.5.27, their shapes unchanged. `record.sh` maps its Conversation ids to the probe's (`607966c7-…` for the root, `ab45db98-…` for the Draft) and names its workspace `ws1`, so they stay one Conversation with the hand-taken fixtures.

## `taps/`

What agy's statusline sends to `orch tap --agent agy`. Copied verbatim from `statusline-samples.jsonl` (line numbers in brackets), except the three `record.sh` re-recorded from 1.5.27:

- `authenticating.json` (1.5.27): the first call, before agy has a Conversation (`conversation_id` empty).
- `working.json` (1.5.27): the first call of a turn started with `-i`, once agy has named its Conversation.
- `idle.json` (1.5.27): the turn has ended. In 1.5.27 a `quota` entry has only `remaining_fraction`; 1.5.26 also sent a `reset_time` and `reset_in_seconds`.
- `permission.json` [4]: a permission prompt is open (`agent_state: "tool_use"`, `tool_confirmation_pending: true`).
- `question.json` [5]: an `ask_question` is open (`tool_use` without `tool_confirmation_pending`).
- `subagent-working.json` [6] and `subagent-idle.json` [7]: the parent Conversation while its Subagent is `running`; agy shows the parent `idle` while it waits.
- `titled.json` [9]: idle, after agy named the Conversation `Reply With Ok`.
- `plan-mode.json` [8] and `accept-edits-mode.json` [10]: idle after Shift+Tab into plan and accept-edits mode (`cycle_mode`). `plan-mode.json` also has `model: null` and a 0 `context_window_size`, as agy reports right after a resume. In default mode the field is absent, as in every other tap here.

Derived, not recorded:

- `forked.json`: `working.json` with another Conversation id, as after a `/fork`. A fork's tap differs only in the id.
- `ready.json`: `authenticating.json` with `agent_state: "idle"`: agy launched without a prompt, ready and still without a Conversation. The probe always launched with a prompt.
- `quota-used.json`: `idle.json` with one `quota` entry used to 0.25 and a real reset time. On the probe's account every entry stayed `1`, reset at the epoch.

## `hooks/`

What agy sends to `orch hook --agent agy`: the `payload` of lines in `hooks-one-per-event.jsonl` (line numbers in brackets). The probe loaded its hooks from a workspace `.agents/hooks.json`, so `workspacePaths` holds only the workspace. The Daemon tests (`crates/orch/tests/daemon/agy.rs`) replace `<probe>/ws1` with the Session's Worktree, except where they report a hook from elsewhere.

- `session-start.json` [1]: the first hook of a turn without tools.
- `session-start-in-worktree.json`, `pre-invocation.json`, `post-invocation.json`, `stop.json` (1.5.27): the same turn, recorded by `record.sh` with orch's hooks dir loaded through `--add-dir`, so `workspacePaths` is the Worktree then `<Worktree>/.orch-agy`, and `cwd` the Worktree.
- `pre-tool-use.json` [5], `post-tool-use.json` [6]: `write_file`.
- `ask-question.json` [13]: `PreToolUse` of `ask_question`.
- `subagent-session-start.json` [17], `subagent-pre-tool-use.json` [20], `subagent-stop.json` [25]: a Subagent's own hooks (`conversationId != rootConversationId`). Its `Stop` has `fullyIdle: true` while the parent still waits.
- `subagent-run.jsonl` [15–25]: one line per hook, in the order the probe captured them: the parent's `invoke_subagent` `PreToolUse` and `PostToolUse` (whose `result` names the child), the child's `SessionStart` and `PreInvocation`, the parent's `Stop` waiting on it, the child's `write_file` and `send_message` calls with a `PostInvocation` between, and the child's `Stop`.
- `stop-waiting-on-subagent.json` [19]: the parent's `Stop` with `fullyIdle: false` while its Subagent runs.
- `run-command.json` [7], `read-file.json` [9], `edit-file.json` [11], `invoke-subagent.json` [15]: `PreToolUse` of `run_command` (`CommandLine`), `read_file`, `edit_file` (`Path`) and an `invoke_subagent` with `Workspace: "inherit"`.

Derived, for cases the probe didn't capture:

- `pre-invocation-continued.json`: `pre-invocation.json` with `invocationNum: 1`, a later model call of the same turn.
- `stop-error.json`: `stop.json` with `terminationReason: "ERROR"` and an `error`. agy's docs describe it; the probe couldn't provoke one.
- `session-start-outside-worktree.json`, `pre-tool-use-outside-worktree.json`: an extra workspace sorts first, so agy runs there instead of the Worktree.
- `stop-after-subagent.json`: `stop-waiting-on-subagent.json` with `fullyIdle: true`, the parent's second `Stop` once it read its Subagent's reply. The probe saw it but didn't keep it.
- `subagent-stop-error.json`: `subagent-stop.json` with `terminationReason: "ERROR"` and an `error`. The probe saw no Subagent fail.
- `invoke-subagent-branch.json`: `invoke-subagent.json` with `Workspace: "branch"`, which orch refuses. The probe ran one, but its payload wasn't kept.

## `transcripts/`

What agy writes to `~/.gemini/antigravity-cli/brain/<id>/.system_generated/logs/transcript_full.jsonl`, one step per line.

- `sample.jsonl`: recorded, `docs/research/agy-probe/payloads/transcript_full-sample.jsonl` verbatim. One line per step kind and status the probe saw, picked from a root Conversation, so its `step_index`es skip and its results don't belong to its calls.
- `subagent.jsonl`: derived, not recorded: the transcript of the Subagent in `hooks/subagent-run.jsonl` (write `sub.txt`, `send_message` pong, reply pong), built from the shapes of `sample.jsonl`. The probe kept no Subagent's transcript; whether a Subagent's first step is a `USER_INPUT` with `<USER_REQUEST>` is unconfirmed.

`agy_guards.rs` also renames the tool of `edit-file.json` to each other file-writing tool agy 1.5.26 advertises (`write_to_file`, `replace_file_content`, `multi_replace_file_content`, `sed_file`, `notebook_edit`). Only `write_file` and `edit_file` were seen in hooks, both with `Path`. orch reads a write's file from any of `Path`, `TargetFile`, `AbsolutePath`, `File`, `FilePath`, `TargetPath`, `NotebookPath`, and denies a write with none of them. `send_command_input` wasn't seen either; orch assumes its typed text is `Input` and denies it otherwise. Check both when a model that uses them is recorded.

## `print/`

What a headless `agy -p "" --input-format stream-json --output-format stream-json` prints, one event per line, as orch's Draft reads it.

- `draft.jsonl`: recorded by `record.sh` (1.5.27): a Draft as orch runs it, one stdin line answered `Add a.txt`.
- `denied.jsonl`: recorded (1.5.27): a Draft's argv prompted to run `touch x`. `strict` refused the `run_command`; the `result` is `SUCCESS` with an empty `response` and `denied_actions`.
- `plan-mode.jsonl`: recorded, `payloads/print-stream-json.jsonl` verbatim: a `--mode plan` print run that wrote its `implementation_plan.md` into its own `brain/` dir. The probe cut its `init` line short while scrubbing it, so that line isn't JSON; orch skips such lines.

Derived, for cases the probe didn't capture:

- `error.jsonl`: `draft.jsonl` ending in a `result` with `status: "ERROR"` and an `error` string. agy's docs describe a model error as exit 3 with an `AGY_ERROR:` line on stderr. A model error wasn't provoked; a 1.5.27 print timeout's `result` has the same shape (`error` a string).
- `timeout.jsonl`: `draft.jsonl` cut off after a first `text_delta`, its `result` carrying the partial `response`. Its `status: "ERROR"`, `error` and `finished_reason: "print_timeout"` follow a real 1.5.27 run with `--print-timeout 1ms`, which exited 3 with `AGY_ERROR: {"short_error":…,"status":"DEADLINE_EXCEEDED","reason":"print_timeout"}` on stderr.

## Permission rules

What the probe confirmed of agy 1.5.26's rule syntax in `permissions.allow`/`deny`/`ask`, rechecked on 1.5.27:

- **Commands: `command(<prefix>)`.** A deny `command(rm)` refused `rm b.txt` ("Matches user-configured deny rule", `docs/research/agy-probe/payloads/transcript_full-sample.jsonl`). On 1.5.27 a deny `command(date)` in `--settings` refused a `-p` run's `date` the same way. agy's headless hint names the same form (`command(<target>)`), and `write_file(<target>)` for writes. orch translates `Bash(<prefix>:*)` to it.
- **Allow rules** never visibly took effect on the probe's Enterprise account, where every command asks. On 1.5.27 an allow `command(date)` still left `date` unapproved in `-p` (in `denied_actions`, as with no rule); whether `command(...)` allows auto-approve elsewhere is unconfirmed.
- **Paths: not confirmed.** No path rule was tried, so orch translates none (`Read(...)`, `Edit(...)`, `Write(...)` are left out).

To confirm or extend this after an agy update, outside orch, put a rule into `--settings` and run one headless turn; a refused or unapproved command shows up in `denied_actions` of the JSON result, e.g.:

```sh
agy -p "run the shell command: git status" --output-format json \
  --settings '{"permissions":{"deny":["command(git status)"]}}'
```

## Re-recording

Checklist after an agy update (each needs a real, signed-in agy, so none runs here). Last checked on 1.5.27, result after each:

- agy still accepts the `PreToolUse` hook's `timeout` orch writes (`GUARD_HOOK_TIMEOUT`, 604860 s) and holds a hook that long: `cli.log` shows no parse error for `.orch-agy/.agents/hooks.json`, and a Guard prompt left open for a few minutes still gets its answer through. *1.5.27: a `-p` run with a `"*"` `PreToolUse` hook of `timeout: 604860` that slept 40 s, then printed `deny`, held `run_command` 40.1 s and refused it with the hook's reason; `cli.log` logged no hook error. Without `timeout` the same hook was cut off at 30.1 s (`command timed out after 30s`) and agy fell back to its policy. The same hook sleeping 650 s held `run_command` 650.1 s and still refused it with the hook's reason, so agy has no cap at 60, 300 or 600 s.*
- The argument names of `write_to_file`, `replace_file_content`, `multi_replace_file_content`, `sed_file`, `notebook_edit` and `send_command_input`, and the default `Workspace` of `invoke_subagent` (above). *1.5.27: still unseen. `init` advertises the same 60 tools as 1.5.26, `write_to_file` but not `write_file`, yet `gemini-3.8-flash-low` writes with `write_file` (`Path`) every time.*
- `agy -p /config`'s key list (below). *1.5.27 adds `vimInsertFirst`.*
- `--print-timeout` still takes a Go duration (`agy --help`: `default 0s`), a timed-out print run still exits 3 with `finished_reason: "print_timeout"`, and what an `ERROR` `result`'s `error` looks like (`print/`). *1.5.27: yes, exit 3; `error` is a string (`timeout.jsonl`).*
- A Draft's `--settings` (`toolPermission: "strict"`, `permissions` with no allow rules) refuses a write and a command in `-p`: prompt the Draft as `record.sh` does to `touch x` and to run `date`, and check both land in the `result`'s `denied_actions` and nothing was written. *1.5.27: refused `touch x`, `date` and a `write_file` of `x.txt` in the Worktree, each in `denied_actions` (`Bash`, `Bash`, `Edit`) with exit 0, an empty `response` and nothing written (`denied.jsonl`). It refuses read-only commands such as `ls -la` too. With `--mode plan` the model often wrote a plan into its `brain/` dir or listed the Worktree first, so two of four Drafts came back blank; orch's Draft now runs in the default mode.*
- Whether a `quota` entry in the statusline now names its window (5-hour or weekly); until it does, orch maps none (`quota-used.json`). *1.5.27: no; an entry is only `remaining_fraction`.*
- The workspace order with orch's hooks dir: `workspacePaths` is the Worktree, then `<Worktree>/.orch-agy`, and `cwd` the Worktree (`session-start-in-worktree.json`). *1.5.27: yes.*

`SETTINGS_KEYS` in `agy_launch.rs` is the key list agy 1.5.27 prints for `agy -p /config`; agy aborts on any other `--settings` key. After an agy update, run `agy -p /config` and replace the list with its top-level keys.

Re-record after an agy update, outside orch (agy must be signed in, and `tmux` and `jq` on PATH; `AGY_MODEL` picks the model, `gemini-3.8-flash-low` by default):

```sh
ORCH_REAL_AGY=1 crates/orch-agent/tests/fixtures/agy/record.sh
```

`record.sh` runs agy in a detached tmux pane, in a throwaway git repo, with `--settings` pointing the statusline at `capture.sh` and trusting that repo, and `--add-dir` loading the hooks dir orch ships (every event → `capture.sh`, tool events through a `"*"` matcher). It prompts agy with `-i`, waits until agy is idle in a Conversation and `Stop` has fired, writes `taps/{authenticating,working,idle}.json` and `hooks/{session-start-in-worktree,pre-invocation,post-invocation,stop}.json` scrubbed of emails, the user, `$HOME` and the scratch dir, and removes the Conversation with `agy conversations clean`. It then runs a Draft as orch does (no hooks dir, strict tool permission with no allow rules, one stream-json stdin line), checks that it fired no hook, writes `print/draft.jsonl` and cleans that Conversation too. The other fixtures need a permission prompt, a question or a Subagent answered by hand; re-take those from a probe. For Subagents, prompt agy to start one with `Workspace: "inherit"` and wait for its answer; keep every hook from the parent's `invoke_subagent` to its last `Stop` as `subagent-run.jsonl`, and the child's `transcript_full.jsonl` as `transcripts/subagent.jsonl`. It maps the recorded Conversation ids to the probe's, so the ids the tests expect stay; the model's words and token counts change, and the tests that quote them need updating. It uses the user's own `~/.gemini` (agy can't be pointed elsewhere), but `--settings` writes nothing there.

`ORCH_REAL_AGY=1 cargo test -p orch --test daemon real_agy` launches the `agy` on PATH through the Daemon in the real Sandbox, with a throwaway `HOME` seeded from the user's `antigravity-oauth-token`, `cache/onboarding.json` and `settings.json`. It is skipped without either, and isn't run in CI.
