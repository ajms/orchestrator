# Drafts fork the Conversation when the Agent can

Landing drafts a commit message or PR text with a headless one-shot of the Session's Agent. The Daemon runs it in the Worktree, outside the Sandbox, and it must never add turns to the Session's live Conversation. So a Draft forks the Conversation when the Agent can: the fork sees the whole history and the live Conversation is only read.

- **Claude** forks with `claude -p --resume <conversation> --fork-session`. It can run `git diff` itself, so it gets only the Draft instruction on stdin.
- **pi** forks with `pi -p -ne -ns -np --tools read,grep,find,ls --fork <copy> --session-dir <scratch>/sessions`, in its Agent profile (ADR 0014). pi rejects `--fork` with `--no-session`, so the fork is written to a scratch dir that the Daemon creates for each Draft and removes afterwards, whether the Draft succeeds, fails or times out. The Daemon copies the latest Conversation's session file into that dir and forks the copy. The live file is opened once, without following a link out of the profile, because the Sandbox can write the profile. The model is the one the Conversation last used. `-ne -ns -np` loads no extensions, skills or prompt templates, so the fork sends no hooks and isn't titled.
- pi runs a tool without asking, and outside the Sandbox `bash`, `edit` or `write` could do anything, so the Draft gets only read-only tools. These can't run `git`, so the Daemon puts `git status` and the diff against the Base branch (uncommitted and untracked files included) after the instruction on stdin. The adapter says so with `DraftRun::pipe_base_diff`.
- **agy can't fork** a Conversation headlessly: `/fork` exists only in its TUI, `-p --conversation <id>` appends to the live Conversation, and a copied Conversation database doesn't resume (`docs/research/agy-probe.md` §8). So an agy Draft is a fresh one-shot, `agy -p "" --input-format stream-json --output-format stream-json --mode plan --print-timeout <t> --settings <json>`, that sees only the Draft instruction and the Base diff, sent as one stdin line `{"event":"user","message":{"content":…}}`. It runs without orch's hooks dir, so it never reaches the Session's state. Its Draft is the last `result` event's `response`; an `ERROR` status, a print timeout, exit code 3 or a blank response is an error. The adapter's `read_draft` says so, and names a `cleanup` argv, `agy conversations clean --yes <id>`, which the Daemon runs after the Draft whether it succeeded or not, because the one-shot leaves a Conversation in the user's agy state. `<t>` is nine tenths of the Daemon's Draft limit, so agy stops first and still reports the Conversation to clean.
- An Agent that can neither fork nor draft from the diff alone gets no Draft from it. Landing then offers the default Draft: the Session's first prompt, or its slug.

## Considered options

- **Resuming the live Conversation headlessly.** This pollutes the Session's history and races the live TUI.
- **A fresh headless run with only the Base diff.** It works for any Agent, but the Draft loses the Conversation's intent. orch did this for Antigravity, which had no fork, until Antigravity was removed, and does it again for agy, which still has none. A Draft without the Conversation's intent is better than appending to the live Conversation or none at all.
- **agy with `-p --conversation <id>`.** It would see the Conversation, but it appends the Draft's turn to the live Conversation, which the Session then resumes.
- **pi with all its tools in the Sandbox.** The Draft could run `git diff` itself, but it would need a second Sandbox set up per Draft for a one-shot that only reads.
- **Passing pi the live session file.** The file's path is checked before pi opens it, and the Agent could swap it in between. A copy is read once.

## Consequences

- A pi Draft's `read` can read any file the user can, because it runs outside the Sandbox. Its model only has the Session's own Conversation and the diff as context.
- A pi Draft without its Conversation's session file, or with one that is a link, falls back to the default Draft.
- An agy Draft writes the diff to agy's servers like any agy turn, and leaves the one-shot's `brain/<id>` dir under `~/.gemini/antigravity-cli`, which `agy conversations clean` doesn't remove. A Draft killed at the Daemon's limit, rather than by its print timeout, prints no Conversation id, so its Conversation stays.
- The Draft subprocess has no `ORCH_SESSION`, so nothing that keys on it, such as the user's pi extensions, acts on it.
