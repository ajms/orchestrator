use std::os::unix::net::UnixListener;
use std::time::{Duration, Instant};

use orch_agent::GuardAnswer;
use orch_holder::request_guard;

#[test]
fn a_holder_that_never_answers_a_guard_leaves_it_unanswered_once_the_wait_is_over() {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("holder.sock");
    let listener = UnixListener::bind(&socket).unwrap();
    let silent = std::thread::spawn(move || listener.accept().map(|(stream, _)| stream));

    let started = Instant::now();
    let answer = request_guard(&socket, "agy", "{}", Duration::from_millis(200));

    assert_eq!(answer, GuardAnswer::Ask);
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "{:?}",
        started.elapsed()
    );
    drop(silent.join());
}
