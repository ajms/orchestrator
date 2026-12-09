#!/bin/bash
# usage: turn.sh <tmux> <wait> <prompt>
cd <probe>; n=$(python3 view.py log 2>/dev/null | wc -l)
tmux send-keys -t $1 "$3" Enter; sleep $2
python3 view.py log $n | ./scrub.sh | grep -v 'STATUS {}$' | grep -v -E 'HOOK (PreInvocation|PostInvocation)' | cut -c1-${W:-520}
echo "--- screen"; tmux capture-pane -t $1 -p | ./scrub.sh | grep -v '^$' | tail -${T:-9}
