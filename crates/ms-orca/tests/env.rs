//! The child never sees ORCA_ENVIRONMENT or ORCA_PAIRING_CODE, so it always talks to this
//! PC's Orca. Its own test binary, because it sets variables in this process.

use std::time::Duration;

use ms_orca::{OrcaConfig, Runner};

#[test]
fn pairing_variables_do_not_reach_orca() {
    // SAFETY: the only test in this binary; no other thread reads the environment.
    unsafe {
        std::env::set_var("ORCA_ENVIRONMENT", "some-remote-host");
        std::env::set_var("ORCA_PAIRING_CODE", "orca://pair?code=not-a-real-code");
    }
    let dir = std::env::temp_dir().join(format!("ms-orca-env-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::copy(env!("CARGO_BIN_EXE_ms-orca-fake"), dir.join("orca.exe")).unwrap();
    std::fs::write(
        dir.join("fake-orca.json"),
        r#"{"rules":[{"args_prefix":["status"],"stdout":"{\"ok\":true,\"result\":{\"runtime\":{\"reachable\":true}}}","exit":0}]}"#,
    )
    .unwrap();
    let r = Runner::new(OrcaConfig { exe: dir.join("orca.exe"), timeout: Duration::from_secs(5), ..Default::default() });
    assert!(r.reachable());
    let log = std::fs::read_to_string(dir.join("calls.jsonl")).unwrap();
    let call: serde_json::Value = serde_json::from_str(log.lines().next().unwrap()).unwrap();
    assert_eq!(call["leaked_env"], serde_json::json!([]), "{log}");
    let _ = std::fs::remove_dir_all(&dir);
}
