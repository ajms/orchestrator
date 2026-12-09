#!/bin/bash
# usage: mkhooks.sh <dir-to-hold-hooks.json> [timeout]
d=$1; t=${2:-30}; mkdir -p $d
python3 - "$d" "$t" <<'PY'
import json,sys
d,t=sys.argv[1],int(sys.argv[2])
H="<probe>/hook.sh"
h=lambda e:{"type":"command","command":f"{H} {e}","timeout":t}
spec={e:[h(e)] for e in("SessionStart","PreInvocation","PostInvocation","Stop","UserPromptSubmit","SessionEnd","Notification","SubagentStop")}
for e in("PreToolUse","PostToolUse"): spec[e]=[{"matcher":"*","hooks":[h(e)]}]
json.dump({"probe":spec},open(d+"/hooks.json","w"),indent=1)
PY
