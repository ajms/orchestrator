Recorded with agy 1.5.26.

`taps/` holds what agy's statusline sends to `orch tap --agent agy`, as real agy emitted it. Both files are copied verbatim from the hands-on probe's scrubbed samples (`docs/research/agy-probe/payloads/statusline-samples.jsonl`, lines 1 and 2):

- `authenticating.json`: the first call, before agy has a Conversation (`conversation_id` empty).
- `working.json`: the first call of a turn started with `-i`, once agy has named its Conversation.

None is hand-built. Later slices add `hooks/` and more taps.

Re-record after an agy update, outside orch (agy must be signed in, and `tmux` and `jq` on PATH):

```sh
ORCH_REAL_AGY=1 crates/orch-agent/tests/fixtures/agy/record.sh
```

`record.sh` runs agy in a detached tmux pane, in a throwaway git repo, with `--settings` pointing the statusline at `capture.sh` and trusting that repo, and prompts it with `-i`. It waits until agy is idle in a Conversation, writes the two taps scrubbed of emails, the user and `$HOME`, and removes the Conversation with `agy conversations clean`. It uses the user's own `~/.gemini` (agy can't be pointed elsewhere), but `--settings` writes nothing there.

`ORCH_REAL_AGY=1 cargo test -p orch --test daemon real_agy` launches the `agy` on PATH through the Daemon in the real Sandbox, with a throwaway `HOME` seeded from the user's `antigravity-oauth-token`, `cache/onboarding.json` and `settings.json`. It is skipped without either, and isn't run in CI.
