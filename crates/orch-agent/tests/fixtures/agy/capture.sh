#!/bin/sh
# Stands in for `orch tap --agent agy`: appends each statusline payload, on one line, to $ORCH_CAPTURE.
{ tr -d '\n'; echo; } >> "$ORCH_CAPTURE"
