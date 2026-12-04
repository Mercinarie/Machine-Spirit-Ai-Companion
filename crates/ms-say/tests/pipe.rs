//! The pipe server and client, and the `machine-spirit-say` exe, end to end.

use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use ms_protocol::Mood;
use ms_say::{ClientError, PipeServer, SAY_PIPE_NAME, SayAnswer, SayRequest, SayState, say_exit, send_to};

fn unique(tag: &str) -> String {
    format!(r"\\.\pipe\ms-say-test-{tag}-{}", std::process::id())
}

fn req(text: &str) -> SayRequest {
    SayRequest { v: 1, mood: Mood::Done, text: text.into(), item: Some(12), dispatch: Some("ctx_000000000001".into()), detail: None }
}

#[test]
fn a_line_goes_through_and_the_answer_comes_back() {
    let name = unique("roundtrip");
    let seen = Arc::new(Mutex::new(Vec::new()));
    let s2 = seen.clone();
    let server = PipeServer::start_named(&name, Arc::new(move |r: SayRequest| {
        s2.lock().unwrap().push(r);
        SayAnswer::accepted(SayState::QueuedBusy)
    }))
    .unwrap();
    let answer = send_to(&name, &req("The rite is complete.")).unwrap();
    assert_eq!(answer, SayAnswer::accepted(SayState::QueuedBusy));
    assert_eq!(seen.lock().unwrap().as_slice(), &[req("The rite is complete.")]);
    // A bad request is answered with ok:false, not passed on.
    let answer = send_to(&name, &SayRequest { v: 1, mood: Mood::Info, text: "a\u{7}b".into(), item: None, dispatch: None, detail: None }).unwrap();
    assert!(!answer.ok);
    assert_eq!(seen.lock().unwrap().len(), 1);
    server.stop();
    assert!(matches!(send_to(&name, &req("Hi.")), Err(ClientError::NotRunning)));
}

#[test]
fn many_clients_at_once_all_get_answers() {
    let name = unique("many");
    let n = Arc::new(AtomicUsize::new(0));
    let n2 = n.clone();
    let server = PipeServer::start_named(&name, Arc::new(move |_r: SayRequest| {
        n2.fetch_add(1, Ordering::SeqCst);
        SayAnswer::accepted(SayState::Shown)
    }))
    .unwrap();
    let threads: Vec<_> = (0..16)
        .map(|i| {
            let name = name.clone();
            std::thread::spawn(move || send_to(&name, &req(&format!("Line {i}."))).unwrap())
        })
        .collect();
    for t in threads {
        assert!(t.join().unwrap().ok);
    }
    assert_eq!(n.load(Ordering::SeqCst), 16);
    server.stop();
}

#[test]
fn a_second_server_on_the_same_name_is_refused() {
    let name = unique("twice");
    let a = PipeServer::start_named(&name, Arc::new(|_r: SayRequest| SayAnswer::accepted(SayState::Shown))).unwrap();
    assert!(PipeServer::start_named(&name, Arc::new(|_r: SayRequest| SayAnswer::accepted(SayState::Muted))).is_err());
    // The first one still answers.
    assert_eq!(send_to(&name, &req("Hi.")).unwrap(), SayAnswer::accepted(SayState::Shown));
    a.stop();
}

#[test]
fn no_server_is_not_running_exit_3() {
    let e = send_to(&unique("nobody"), &req("Hi.")).unwrap_err();
    assert!(matches!(e, ClientError::NotRunning));
    assert_eq!(e.exit_code(), say_exit::NOT_RUNNING);
}

/// The real exe against the real pipe name (only this test uses it).
#[test]
fn the_cli_exit_codes() {
    let exe = env!("CARGO_BIN_EXE_machine-spirit-say");
    let run = |args: &[&str]| {
        let o = Command::new(exe).args(args).output().unwrap();
        (o.status.code().unwrap(), String::from_utf8_lossy(&o.stdout).trim().to_owned())
    };

    let server = PipeServer::start_named(SAY_PIPE_NAME, Arc::new(|r: SayRequest| {
        if r.text.contains("refuse") { SayAnswer::rejected("muted by test") } else { SayAnswer::accepted(SayState::Shown) }
    }))
    .expect("the real say pipe is free (is the companion running?)");
    assert_eq!(run(&["--mood", "done", "Test line"]), (0, r#"{"ok":true,"state":"shown"}"#.to_owned()));
    assert_eq!(run(&["please refuse this"]), (4, r#"{"ok":false,"error":"muted by test"}"#.to_owned()));
    assert_eq!(run(&["--mood", "loud", "Test line"]).0, 2);
    assert_eq!(run(&[]).0, 2);
    server.stop();

    assert_eq!(run(&["--mood", "done", "Test line"]).0, 3);
}
