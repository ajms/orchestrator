#!/bin/sh
# Stands in for `orch tap` / `orch hook --agent agy`: appends each payload, on one line, to $1 (default $ORCH_CAPTURE).
{ tr -d '\n'; echo; } >> "${1:-$ORCH_CAPTURE}"
