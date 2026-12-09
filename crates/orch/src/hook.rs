use std::io::Read;
use std::process::ExitCode;

use orch_agent::{GUARD_WAIT, GuardAnswer, adapter_named};
use orch_core::SessionId;
use orch_holder::{ToHolder, locate_socket, report, request_guard};

pub fn run(session: &str, agent: &str) -> ExitCode {
    let mut payload = String::new();
    let read = std::io::stdin().read_to_string(&mut payload).is_ok();
    if !read {
        payload.clear();
    }
    let adapter = adapter_named(agent, None);
    let socket = SessionId::parse(session)
        .ok()
        .map(|session| locate_socket(&session));
    if let Some(adapter) = adapter.filter(|adapter| adapter.is_guard_payload(&payload)) {
        let answer = match adapter.guard_refusal(&payload) {
            Some(reason) => GuardAnswer::Deny { reason },
            None => socket.map_or(GuardAnswer::Ask, |socket| {
                request_guard(&socket, agent, &payload, GUARD_WAIT)
            }),
        };
        if let Some(output) = adapter.guard_answer(&answer) {
            println!("{output}");
        }
    } else if read && let Some(socket) = socket {
        let hook = ToHolder::Hook {
            payload,
            agent: agent.into(),
        };
        let _ = report(&socket, &hook);
    }
    ExitCode::SUCCESS
}
