#!/bin/bash
# usage: run.sh <name> <cwd> <agy args...>   -> tmux session "name", raw PTY in log/<name>.pty
n=$1; cwd=$2; shift 2
tmux kill-session -t $n 2>/dev/null
: > <probe>/log/$n.pty
tmux new-session -d -s $n -x 120 -y 40 -c $cwd
tmux pipe-pane -t $n -o "cat >> <probe>/log/$n.pty"
tmux send-keys -t $n "PROBE_LOG=${PROBE_LOG:-<probe>/log} $(printf '%q ' "$@")" Enter
