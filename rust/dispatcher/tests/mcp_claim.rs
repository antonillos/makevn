use serde_json::json;
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

fn wait_for(path: &Path) {
    let deadline = Instant::now() + Duration::from_secs(12);
    while !path.exists() {
        assert!(Instant::now() < deadline, "waiting for {}", path.display());
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn claimed_cancellation_holds_slot_until_descendants_exit() {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let fixture = std::env::temp_dir().join(format!("makevn-claim-{}-{stamp}", std::process::id()));
    std::fs::create_dir(&fixture).unwrap();
    let repo = fixture.as_path();
    let adapter = repo.join("adapter");
    let source = repo.join("fixture.rs");
    std::fs::write(&source, include_str!("fixtures/claim_process.rs")).unwrap();
    assert!(Command::new("rustc")
        .arg(&source)
        .arg("-o")
        .arg(&adapter)
        .status()
        .unwrap()
        .success());
    std::fs::copy(&adapter, repo.join("makevn")).unwrap();
    let mcp = repo.join("makevn-mcp");
    std::fs::copy(env!("CARGO_BIN_EXE_makevn-mcp"), &mcp).unwrap();
    let mut server = Command::new(mcp)
        .env("XDG_STATE_HOME", repo.join("state"))
        .env("MAKEVN_MCP_CLAIM_ADAPTER", &adapter)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = server.stdin.take().unwrap();
    let mut send = |message| writeln!(input, "{message}").unwrap();
    send(
        json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-11-25"}}),
    );
    let mut output = BufReader::new(server.stdout.take().unwrap());
    assert!(output.read_line(&mut String::new()).unwrap() > 0);
    send(json!({"jsonrpc":"2.0","method":"notifications/initialized"}));
    send(json!({"jsonrpc":"2.0","id":2,"method":"tools/call",
        "params":{"name":"verify","arguments":{"repo":repo}}}));
    wait_for(&repo.join("child-ready"));
    assert!(repo.join("slot-held").exists());
    send(json!({"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":2}}));
    wait_for(&repo.join("parent-stopping"));
    assert!(repo.join("slot-held").exists());
    assert!(!repo.join("slot-released").exists());
    std::fs::write(repo.join("child-may-exit"), "").unwrap();
    wait_for(&repo.join("slot-released"));
    assert_eq!(
        std::fs::read_to_string(repo.join("slot-released")).unwrap(),
        "false"
    );
    let queued = repo.join("queued");
    std::fs::create_dir(&queued).unwrap();
    std::fs::write(queued.join("wait-for-slot"), "").unwrap();
    send(json!({"jsonrpc":"2.0","id":3,"method":"tools/call",
        "params":{"name":"verify","arguments":{"repo":queued}}}));
    wait_for(&queued.join("adapter-waiting"));
    send(json!({"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":3}}));
    send(json!({"jsonrpc":"2.0","id":4,"method":"tools/list","params":{}}));
    let mut reply = String::new();
    assert!(output.read_line(&mut reply).unwrap() > 0);
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&reply).unwrap()["id"],
        4
    );
    let lifetime = std::fs::OpenOptions::new()
        .write(true)
        .open(queued.join("adapter-lifetime"))
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(12);
    while lifetime.try_lock().is_err() {
        assert!(
            Instant::now() < deadline,
            "queued adapter survived cancellation"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(!queued.join("child-ready").exists());
    drop(input);
    assert!(server.wait().unwrap().success());
    std::fs::remove_dir_all(fixture).unwrap();
}
