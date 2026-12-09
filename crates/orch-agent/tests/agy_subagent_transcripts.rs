use std::io::Write;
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
        let agy = Agy {
            home: Some(dir.path().to_path_buf()),
            ..Agy::default()
        };
        let transcripts = agy.subagent_transcripts(&|_| None).unwrap();
        Self { dir, transcripts }
    }

    fn brain(&self) -> PathBuf {
        self.dir.path().join(".gemini/antigravity-cli/brain")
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
        let home = self.dir.path().to_string_lossy().into_owned();
        self.transcripts
            .follow(&payload.replace("~/", &format!("{home}/")));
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
fn a_transcript_outside_agys_brain_dir_is_not_followed() {
    let mut home = Home::new();
    let elsewhere = home.dir.path().join("elsewhere/transcript_full.jsonl");
    let mut hook: Value =
        serde_json::from_str(&fixture("hooks/subagent-session-start.json")).unwrap();
    hook["transcriptPath"] = elsewhere.to_string_lossy().into();
    home.follow(&hook.to_string());
    assert_eq!(home.transcripts.locate(&SubagentId(CHILD.into())), None);

    let escape = home.brain().join("../../elsewhere/transcript_full.jsonl");
    place(&elsewhere, &fixture("transcripts/subagent.jsonl"));
    std::fs::create_dir_all(home.brain()).unwrap();
    let mut reader = home.transcripts.reader();
    assert_eq!(read(&mut reader, &escape), []);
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
