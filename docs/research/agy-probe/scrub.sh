#!/bin/bash
# Scrub emails, the probe dir, home paths and the user name from saved output. PROBE_DIR is the probe's scratch dir.
sed -E "s/[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[a-z]{2,}/<email>/g; s#${PROBE_DIR:-/nonexistent}#<probe>#g; s#$HOME#~#g; s#/tmp/claude-[0-9]+/[^/\" ]*/[^/\" ]*#<tmp>#g; s/$USER/<user>/g"
