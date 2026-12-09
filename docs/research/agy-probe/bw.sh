#!/bin/bash
# usage: bw.sh <variant> <cwd> cmd...   mirrors crates/orch-agent/src/sandbox.rs: ro /, tmpfs HOME + XDG_RUNTIME_DIR, clearenv
v=$1; cwd=$2; shift 2
H=$HOME; G=$H/.gemini
a=(--ro-bind / / --dev /dev --proc /proc --bind <tmp>/scratchpad/sbtmp /tmp --tmpfs $H --tmpfs /run/user/$(id -u)
   --ro-bind-try $H/.gitconfig $H/.gitconfig --ro-bind $H/.local/bin $H/.local/bin --bind <probe> <probe>)
case $v in
 whole)  a+=(--bind $G $G --ro-bind-try $H/.config/antigravity $H/.config/antigravity);;
 strict) a+=(--ro-bind $G/config $G/config --bind $G/antigravity-cli $G/antigravity-cli
             --ro-bind $G/antigravity-cli/settings.json $G/antigravity-cli/settings.json
             --ro-bind $G/antigravity-cli/builtin $G/antigravity-cli/builtin
             --ro-bind-try $H/.agents $H/.agents);;
 empty)  ;;
esac
a+=(--clearenv --setenv PATH "$PATH" --setenv HOME $H --setenv USER $USER --setenv LANG "${LANG:-C.UTF-8}" --setenv TERM "$TERM" --setenv COLORTERM truecolor
    --setenv XDG_RUNTIME_DIR /run/user/$(id -u) --setenv TMPDIR /tmp --setenv PROBE_LOG "${PROBE_LOG:-<probe>/log}" --chdir $cwd)
exec bwrap "${a[@]}" "$@"
