#!/bin/bash
ev=$1; in=$(cat); L=${PROBE_LOG:-<probe>/log}
env > $L/env.$ev.txt
python3 - "$ev" "$PWD" "$in" >> $L/hooks.jsonl <<'PY'
import sys,json,time,os
ev,cwd,raw=sys.argv[1:4]
try: p=json.loads(raw) if raw else None
except Exception: p={"_raw":raw}
keys=sorted(k for k in os.environ if any(s in k.upper() for s in("AGY","ANTIGRAV","GEMINI","PROBE","PLUGIN","ORCH_")))
print(json.dumps({"ts":time.time(),"event":ev,"cwd":cwd,"env":{k:os.environ[k] for k in keys},"payload":p}))
PY
f=$L/reply.$ev
[ -f $L/sleep.$ev ] && sleep $(cat $L/sleep.$ev)
[ -f $L/exit.$ev ] && exit $(cat $L/exit.$ev)
if [ -f $f ]; then cat $f; fi
exit 0
