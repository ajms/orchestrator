use std::time::Duration;

use serde_json::{Value, json};

use crate::{Argv, DraftResult, DraftSpec, RunOutput};

const TIMED_OUT: &str = "print_timeout";

pub(super) fn argv(program: &str, spec: &DraftSpec, user: Option<&Value>) -> Argv {
    let deny = user
        .map(|user| user["permissions"]["deny"].clone())
        .filter(Value::is_array)
        .unwrap_or_else(|| json!([]));
    let settings = json!({
        "trustedWorkspaces": [spec.worktree.to_string_lossy()],
        "notifications": false,
        "toolPermission": "strict",
        "permissions": { "allow": [], "deny": deny },
    });
    Argv {
        program: program.into(),
        args: [
            "-p",
            "",
            "--input-format",
            "stream-json",
            "--output-format",
            "stream-json",
            "--mode",
            "plan",
            "--print-timeout",
            &format!("{}ms", print_timeout(spec.timeout).as_millis()),
            "--settings",
            &settings.to_string(),
        ]
        .map(String::from)
        .into(),
    }
}

fn print_timeout(daemon_limit: Duration) -> Duration {
    (daemon_limit * 9 / 10).max(Duration::from_millis(1))
}

pub(super) fn input(text: &str) -> String {
    format!(
        "{}\n",
        json!({"event": "user", "message": {"content": text}})
    )
}

pub(super) fn read(program: &str, output: &RunOutput) -> DraftResult {
    let events: Vec<Value> = output
        .stdout
        .lines()
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect();
    let conversation = events.iter().rev().find_map(conversation_id);
    let result = events
        .iter()
        .rev()
        .find_map(|event| match event["event"] == "result" {
            true => Some(&event["result"]),
            false => None,
        });
    DraftResult {
        text: response_or_failure(result, output),
        cleanup: conversation.map(|id| cleanup(program, id)),
    }
}

fn cleanup(program: &str, id: &str) -> Result<Argv, String> {
    if !uuid_shaped(id) {
        return Err(format!(
            "agy's draft Conversation {id:?} is left uncleaned: its id is not a UUID"
        ));
    }
    Ok(Argv {
        program: program.into(),
        args: ["conversations", "clean", "--yes", id]
            .map(String::from)
            .into(),
    })
}

fn uuid_shaped(id: &str) -> bool {
    id.len() == 36
        && id.char_indices().all(|(at, c)| match at {
            8 | 13 | 18 | 23 => c == '-',
            _ => c.is_ascii_hexdigit(),
        })
}

fn conversation_id(event: &Value) -> Option<&str> {
    [
        &event["conversation_id"],
        &event["result"]["conversation_id"],
        &event["step_update"]["conversation_id"],
    ]
    .into_iter()
    .find_map(Value::as_str)
    .filter(|id| !id.is_empty())
}

fn response_or_failure(result: Option<&Value>, output: &RunOutput) -> Result<String, String> {
    let stderr = output.stderr.trim();
    let Some(result) = result else {
        return Err(format!("agy's draft ended without a result: {stderr}"));
    };
    if result["finished_reason"] == TIMED_OUT {
        return Err("agy's draft timed out before it finished".into());
    }
    if result["status"] == "ERROR" {
        let error = match &result["error"] {
            Value::String(error) => error.clone(),
            Value::Null => stderr.into(),
            error => error.to_string(),
        };
        return Err(format!("agy's draft failed: {error}"));
    }
    if output.status != Some(0) {
        return Err(format!("agy's draft failed: {stderr}"));
    }
    let response = result["response"].as_str().unwrap_or_default();
    if response.trim().is_empty() {
        return Err(format!("agy drafted nothing{}", denied_suffix(result)));
    }
    Ok(response.into())
}

fn denied_suffix(result: &Value) -> String {
    let names: Vec<&str> = result["denied_actions"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|action| action["display_name"].as_str())
        .collect();
    match names.is_empty() {
        true => String::new(),
        false => format!(
            "; it was refused tools it can't ask for in a Draft: {}",
            names.join(", ")
        ),
    }
}
