use std::path::Path;

use orch_agent::{AgentAdapter, Agy};
use orch_core::{AgentEvent, ConversationId, UsageSample};
use serde_json::{Value, json};

const ROOT: &str = "607966c7-e574-4c6a-8c08-47602ba08868";

fn fixture(name: &str) -> String {
    std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("tests/fixtures/agy/taps/{name}.json")),
    )
    .unwrap()
}

fn samples(payload: &str) -> Vec<UsageSample> {
    Agy::default()
        .map_tap(payload)
        .unwrap()
        .into_iter()
        .filter_map(|event| match event {
            AgentEvent::UsageSample(sample) => Some(sample),
            _ => None,
        })
        .collect()
}

fn sample(payload: &str) -> UsageSample {
    match samples(payload).as_slice() {
        [sample] => sample.clone(),
        other => panic!("one usage sample expected, got {other:?}"),
    }
}

fn idle_with(change: impl FnOnce(&mut Value)) -> String {
    let mut tap: Value = serde_json::from_str(&fixture("idle")).unwrap();
    change(&mut tap);
    tap.to_string()
}

#[test]
fn a_tap_yields_the_context_gauge_the_conversations_context_and_output_tokens_and_no_cost() {
    assert_eq!(
        sample(&fixture("idle")),
        UsageSample {
            conversation: Some(ConversationId(ROOT.into())),
            model: Some("Gemini 3.8 Flash (Low)".into()),
            context_used_percent: Some(1.2604713439941406),
            context_window_tokens: Some(1_048_576),
            input_tokens: Some(13_217),
            output_tokens: Some(1),
            cost_usd: None,
            five_hour: None,
            seven_day: None,
        }
    );
}

#[test]
fn the_model_is_its_display_name_or_else_its_id() {
    let renamed = idle_with(|tap| tap["model"]["display_name"] = json!("Flash"));
    let unnamed = idle_with(|tap| tap["model"]["display_name"] = Value::Null);
    assert_eq!(sample(&renamed).model.as_deref(), Some("Flash"));
    assert_eq!(
        sample(&unnamed).model.as_deref(),
        Some("Gemini 3.8 Flash (Low)")
    );
}

#[test]
fn a_tap_whose_usage_does_not_fit_still_reports_its_other_events() {
    let events = |payload: &str| -> Vec<AgentEvent> {
        Agy::default()
            .map_tap(payload)
            .unwrap()
            .into_iter()
            .filter(|event| !matches!(event, AgentEvent::UsageSample(_)))
            .collect()
    };
    let expected = events(&fixture("idle"));
    let misfits = [
        idle_with(|tap| tap["model"] = json!({})),
        idle_with(|tap| tap["model"] = json!("Gemini")),
        idle_with(|tap| tap["context_window"]["context_window_size"] = Value::Null),
        idle_with(|tap| tap["context_window"] = json!([])),
    ];
    for misfit in misfits {
        assert_eq!(events(&misfit), expected, "{misfit}");
        assert_eq!(samples(&misfit), [], "{misfit}");
    }
}

#[test]
fn a_tap_without_a_model_or_context_window_reports_no_usage() {
    for name in ["authenticating", "ready", "plan-mode"] {
        assert_eq!(samples(&fixture(name)), [], "{name}");
    }
    let without_model = idle_with(|tap| tap["model"] = Value::Null);
    let empty_window = idle_with(|tap| tap["context_window"]["context_window_size"] = json!(0));
    assert_eq!(samples(&without_model), []);
    assert_eq!(samples(&empty_window), []);
}
