use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use orch_agent::{AgentAdapter, Agy, SubagentTranscripts, TranscriptReader};
use orch_core::{SubagentId, TranscriptEntry};
use serde_json::Value;

const CHILD: &str = "1d1ad019-d431-4d3c-9480-f0f69995ee39";
const PARENT: &str = "d5510a79-bb8d-4e04-b508-2c4aeb339d4c";

struct Home {
    dir: tempfile::TempDir,
    transcripts: Box<dyn SubagentTranscripts>,
}

impl Home {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().to_path_buf();
        Self::at(dir, home)
    }

    fn behind_a_symlink() -> Self {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("real")).unwrap();
        std::os::unix::fs::symlink("real", dir.path().join("linked")).unwrap();
        let home = dir.path().join("linked");
        Self::at(dir, home)
    }

    fn at(dir: tempfile::TempDir, home: PathBuf) -> Self {
        let agy = Agy {
            home: Some(home),
            ..Agy::default()
        };
        let transcripts = agy.subagent_transcripts(&|_| None).unwrap();
        Self { dir, transcripts }
    }

    fn home(&self) -> PathBuf {
        std::fs::canonicalize(self.dir.path()).unwrap()
    }

    fn brain(&self) -> PathBuf {
        self.home().join(".gemini/antigravity-cli/brain")
    }

    fn transcript_of(&self, conversation: &str) -> PathBuf {
        self.brain()
            .join(conversation)
            .join(".system_generated/logs/transcript_full.jsonl")
    }

    fn follow_run(&mut self) {
        for payload in fixture("hooks/subagent-run.jsonl").lines() {
            self.follow(payload);
        }
    }

    fn follow(&mut self, payload: &str) {
        let home = self.home().to_string_lossy().into_owned();
        self.transcripts
            .follow(&payload.replace("~/", &format!("{home}/")));
    }

    fn follow_transcript_at(&mut self, path: &Path) {
        let mut hook: Value =
            serde_json::from_str(&fixture("hooks/subagent-session-start.json")).unwrap();
        hook["transcriptPath"] = path.to_string_lossy().into();
        self.follow(&hook.to_string());
    }

    fn located(&self) -> PathBuf {
        self.transcripts
            .locate(&SubagentId(CHILD.into()))
            .expect("the Subagent's transcript")
    }
}

fn fixture(name: &str) -> String {
    std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("tests/fixtures/agy/{name}")),
    )
    .unwrap()
}

fn place(path: &Path, content: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, content).unwrap();
}

fn read(reader: &mut Box<dyn TranscriptReader>, path: &Path) -> Vec<TranscriptEntry> {
    reader.read(path).entries
}

fn call(id: &str, tool: &str, argument: &str) -> TranscriptEntry {
    TranscriptEntry::ToolCall {
        id: id.into(),
        tool: tool.into(),
        argument: Some(argument.into()),
    }
}

fn result(id: &str, text: &str, error: bool) -> TranscriptEntry {
    TranscriptEntry::ToolResult {
        id: id.into(),
        text: text.into(),
        error,
    }
}

fn text(text: &str) -> TranscriptEntry {
    TranscriptEntry::Text { text: text.into() }
}

#[test]
fn a_subagents_transcript_is_the_one_its_own_hooks_name() {
    let mut home = Home::new();
    home.follow_run();
    assert_eq!(home.located(), home.transcript_of(CHILD));
    assert_eq!(home.transcripts.locate(&SubagentId(PARENT.into())), None);
}

#[test]
fn a_subagent_is_named_by_the_role_and_type_its_parent_invoked_it_with() {
    let mut home = Home::new();
    home.follow_run();
    let child = SubagentId(CHILD.into());
    assert_eq!(
        home.transcripts.describe(&child).as_deref(),
        Some("File Creator")
    );
    assert_eq!(home.transcripts.agent_type(&child).as_deref(), Some("self"));
}

#[test]
fn a_transcript_outside_its_subagents_brain_dir_is_not_followed() {
    let mut home = Home::new();
    let elsewhere = home.dir.path().join("elsewhere/transcript_full.jsonl");
    let in_another_conversation = home
        .brain()
        .join(CHILD)
        .join("..")
        .join(PARENT)
        .join(".system_generated/logs/transcript_full.jsonl");
    for path in [&elsewhere, &in_another_conversation] {
        home.follow_transcript_at(path);
        assert_eq!(
            home.transcripts.locate(&SubagentId(CHILD.into())),
            None,
            "{path:?}"
        );
    }

    let escape = home.brain().join("../../elsewhere/transcript_full.jsonl");
    place(&elsewhere, &fixture("transcripts/subagent.jsonl"));
    std::fs::create_dir_all(home.brain()).unwrap();
    let mut reader = home.transcripts.reader();
    assert_eq!(read(&mut reader, &escape), []);
}

#[test]
fn a_transcript_reached_through_a_symlinked_dir_is_never_opened() {
    let mut home = Home::new();
    home.follow_run();
    let outside = home.dir.path().join("outside");
    std::fs::create_dir(&outside).unwrap();
    let fifo = outside.join("transcript_full.jsonl");
    nix::unistd::mkfifo(&fifo, nix::sys::stat::Mode::S_IRWXU).unwrap();
    let logs = home.located().parent().unwrap().to_path_buf();
    std::fs::create_dir_all(logs.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(&outside, &logs).unwrap();
    let writer = {
        let fifo = fifo.clone();
        std::thread::spawn(move || std::fs::File::options().write(true).open(fifo))
    };
    let blocked_on_its_reader = std::time::Duration::from_millis(200);
    std::thread::sleep(blocked_on_its_reader);

    let mut reader = home.transcripts.reader();
    assert_eq!(read(&mut reader, &home.located()), []);
    std::thread::sleep(blocked_on_its_reader);
    let opened = writer.is_finished();

    let _release = std::fs::File::options()
        .read(true)
        .custom_flags(nix::fcntl::OFlag::O_NONBLOCK.bits())
        .open(&fifo)
        .unwrap();
    writer.join().unwrap().unwrap();
    assert!(!opened, "orch opened the FIFO the symlinked dir leads to");
}

#[test]
fn a_transcript_under_a_symlinked_home_is_followed_where_agy_reports_it() {
    let mut home = Home::behind_a_symlink();
    let path = home
        .dir
        .path()
        .join("real/.gemini/antigravity-cli/brain")
        .join(CHILD)
        .join(".system_generated/logs/transcript_full.jsonl");
    place(&path, &fixture("transcripts/subagent.jsonl"));
    home.follow_transcript_at(&path);
    assert_eq!(home.located(), path);

    let mut reader = home.transcripts.reader();
    assert_eq!(read(&mut reader, &path).len(), 7);
}

#[test]
fn a_subagents_steps_become_its_prompt_replies_and_tool_calls() {
    let mut home = Home::new();
    home.follow_run();
    let path = home.located();
    place(&path, &fixture("transcripts/subagent.jsonl"));
    let mut reader = home.transcripts.reader();
    assert_eq!(
        read(&mut reader, &path),
        [
            TranscriptEntry::Prompt {
                text: "Create the file sub.txt containing \"pong\", then reply \"pong\".".into()
            },
            call("1.0", "write_file", "<probe>/ws1/sub.txt"),
            result("1.0", "Created file.", false),
            text("Done. Reporting back."),
            call("3.0", "send_message", "pong"),
            result("3.0", &format!("Message sent to \"{PARENT}\"."), false),
            text("pong"),
        ]
    );
}

#[test]
fn recorded_steps_pair_each_result_with_its_call_and_keep_errors() {
    let mut home = Home::new();
    home.follow_run();
    let path = home.located();
    let sample = fixture("transcripts/sample.jsonl");
    let (first, rest) = sample.split_at(sample.find("\"step_index\": 4").unwrap() - 1);
    place(&path, first);
    let mut reader = home.transcripts.reader();
    assert_eq!(
        read(&mut reader, &path),
        [
            TranscriptEntry::Prompt {
                text: "Reply with the single word ok. Use no tools.".into()
            },
            text("ok"),
            call("3.0", "write_file", "<probe>/ws1/a.txt"),
            call("3.1", "run_command", "touch b.txt"),
        ]
    );

    std::fs::File::options()
        .append(true)
        .open(&path)
        .unwrap()
        .write_all(rest.as_bytes())
        .unwrap();
    let later = read(&mut reader, &path);
    assert_eq!(later[0], result("3.0", "Created file.", false));
    assert_eq!(
        later[1],
        result(
            "3.1",
            "Encountered error in step execution: permission check failed for command \
             \"rm b.txt\": Permission denied for command(rm b.txt). Matches user-configured \
             deny rule.",
            true
        )
    );
    assert!(
        matches!(&later[2..], [TranscriptEntry::Text { text }] if text.starts_with("1\n2\n3")),
        "a cancelled reply still shows, agy's system notices don't: {later:?}"
    );
}
