#!/bin/bash
# Records agy's statusline taps into taps/, its hooks into hooks/ and a Draft's print output into print/. Runs real, signed-in agy in a tmux pane, outside orch.
# Usage: ORCH_REAL_AGY=1 crates/orch-agent/tests/fixtures/agy/record.sh
set -euo pipefail
[ "${ORCH_REAL_AGY:-}" = 1 ] || { echo "set ORCH_REAL_AGY=1 to run real agy" >&2; exit 0; }
command -v agy >/dev/null && command -v tmux >/dev/null && command -v jq >/dev/null ||
  { echo "needs agy, tmux and jq on PATH" >&2; exit 1; }

here=$(cd "$(dirname "$0")" && pwd)
scratch=$(mktemp -d)
trap 'tmux kill-session -t orch-agy-record 2>/dev/null || true; rm -rf "$scratch"' EXIT
ws="$scratch/ws"
git init -q "$ws"
echo /.orch-agy/ >> "$ws/.git/info/exclude"
export ORCH_CAPTURE="$scratch/taps.jsonl"
hooks="$scratch/hooks.jsonl"
: > "$ORCH_CAPTURE"
: > "$hooks"

# The hooks dir orch ships: every event runs one command, tool events through a "*" matcher.
mkdir -p "$ws/.orch-agy/.agents"
jq -n --arg hook "$here/capture.sh $hooks" '
  [{type: "command", command: $hook}] as $orch
  | {orch: ({SessionStart: $orch, PreInvocation: $orch, PostInvocation: $orch, Stop: $orch}
      + {PreToolUse: [{matcher: "*", hooks: $orch}], PostToolUse: [{matcher: "*", hooks: $orch}]})}' \
  > "$ws/.orch-agy/.agents/hooks.json"

settings=$(jq -cn --arg tap "$here/capture.sh" --arg ws "$ws" \
  '{statusLine: {type: "command", command: $tap}, trustedWorkspaces: [$ws], notifications: false}')
tmux new-session -d -s orch-agy-record -x 120 -y 40 -c "$ws" \
  "ORCH_CAPTURE=$ORCH_CAPTURE agy --settings '$settings' --add-dir '$ws/.orch-agy' -i 'Reply with the word ok'"

conversation=
for _ in $(seq 120); do
  sleep 1
  conversation=$(jq -r 'select(.agent_state == "idle" and .conversation_id != "") | .conversation_id' \
    "$ORCH_CAPTURE" 2>/dev/null | head -n1)
  [ -n "$conversation" ] && jq -e 'select(.hookEventName == "Stop")' "$hooks" >/dev/null 2>&1 && break
done
[ -n "$conversation" ] || { echo "agy never went idle in a Conversation" >&2; exit 1; }

scrub() {
  sed -E "s/[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[a-z]{2,}/<email>/g; s#$scratch#<probe>#g; s#$HOME#~#g; s/$USER/<user>/g"
}
tap() { jq -c "$1" "$ORCH_CAPTURE" | head -n1 | scrub > "$here/taps/$2.json"; }
tap 'select(.conversation_id == "")' authenticating
tap 'select(.agent_state == "working" and .conversation_id != "")' working
tap 'select(.agent_state == "idle" and .conversation_id != "")' idle
hook() { jq -c "select(.hookEventName == \"$1\")" "$hooks" | head -n1 | scrub > "$here/hooks/$2.json"; }
hook SessionStart session-start-in-worktree
hook PreInvocation pre-invocation
hook PostInvocation post-invocation
hook Stop stop
agy conversations clean --yes "$conversation" >/dev/null || echo "remove Conversation $conversation yourself" >&2

# A Draft as orch runs it: a fresh plan-mode print run without the hooks dir, its input one stream-json line.
hooked=$(wc -l < "$hooks")
draft_settings=$(jq -cn --arg ws "$ws" '{trustedWorkspaces: [$ws], notifications: false, toolPermission: "strict", permissions: {allow: [], deny: []}}')
jq -cn '{event: "user", message: {content: "Write a git commit message for adding a.txt. Reply with the commit message only.\n\nDiff:\n+a\n"}}' |
  (cd "$ws" && agy -p "" --input-format stream-json --output-format stream-json --mode plan \
    --print-timeout 120000ms --settings "$draft_settings") | scrub > "$here/print/draft.jsonl" ||
  echo "the Draft exited with $?" >&2
[ "$(wc -l < "$hooks")" = "$hooked" ] || echo "the Draft fired hooks" >&2
drafted=$(jq -r 'select(.event == "result") | .result.conversation_id' "$here/print/draft.jsonl" | tail -n1)
[ -z "$drafted" ] || agy conversations clean --yes "$drafted" >/dev/null || echo "remove Conversation $drafted yourself" >&2
echo "recorded with $(agy --version): $(wc -l < "$ORCH_CAPTURE") taps, $(wc -l < "$hooks") hooks from Conversation $conversation"
