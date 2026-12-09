#!/bin/bash
L=${PROBE_LOG:-<probe>/log}
in=$(cat)
printf '{"ts":%s,"payload":%s}\n' "$(date +%s.%N)" "$in" >> $L/status.jsonl
echo "PROBE-STATUS"
