#!/bin/bash
# Records agy's statusline taps into taps/. Runs real, signed-in agy in a tmux pane, outside orch.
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
export ORCH_CAPTURE="$scratch/taps.jsonl"
: > "$ORCH_CAPTURE"

settings=$(jq -cn --arg tap "$here/capture.sh" --arg ws "$ws" \
  '{statusLine: {type: "command", command: $tap}, trustedWorkspaces: [$ws], notifications: false}')
tmux new-session -d -s orch-agy-record -x 120 -y 40 -c "$ws" \
  "ORCH_CAPTURE=$ORCH_CAPTURE agy --settings '$settings' -i 'Reply with the word ok'"

conversation=
for _ in $(seq 120); do
  sleep 1
  conversation=$(jq -r 'select(.agent_state == "idle" and .conversation_id != "") | .conversation_id' \
    "$ORCH_CAPTURE" 2>/dev/null | head -n1)
  [ -n "$conversation" ] && break
done
[ -n "$conversation" ] || { echo "agy never went idle in a Conversation" >&2; exit 1; }

scrub() {
  sed -E "s/[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[a-z]{2,}/<email>/g; s#$scratch#<probe>#g; s#$HOME#~#g; s/$USER/<user>/g"
}
jq -c 'select(.conversation_id == "")' "$ORCH_CAPTURE" | head -n1 | scrub > "$here/taps/authenticating.json"
jq -c 'select(.agent_state == "working" and .conversation_id != "")' "$ORCH_CAPTURE" | head -n1 |
  scrub > "$here/taps/working.json"
agy conversations clean --yes "$conversation" >/dev/null || echo "remove Conversation $conversation yourself" >&2
echo "recorded with $(agy --version): $(wc -l < "$ORCH_CAPTURE") taps from Conversation $conversation"
