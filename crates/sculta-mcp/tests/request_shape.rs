//! A message that is JSON but not a JSON-RPC 2.0 request gets error -32600, and the session
//! goes on. Each used to get no reply, or to be served as if it were valid.

use serde_json::Value;
use std::io::Write;
use std::process::{Command, Stdio};

#[test]
fn a_malformed_request_is_answered_and_the_session_goes_on() {
    let mut child = Command::new(env!("CARGO_BIN_EXE_sculta-mcp"))
        .env_remove("SCULTA_MCP_ROOT")
        .env_remove("SCULTA_MCP_LOG")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn sculta-mcp");
    let input = [
        "null",
        "[]",
        "{}",
        r#"{"jsonrpc":"2.0","id":{},"method":"ping"}"#,
        r#"{"jsonrpc":"1.0","id":1,"method":"ping"}"#,
        r#"{"jsonrpc":"2.0","id":"two"}"#,
        r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
        r#"{"jsonrpc":"2.0","id":"after","method":"ping"}"#,
    ]
    .join("\n");
    // Dropping the pipe ends the session.
    writeln!(child.stdin.take().unwrap(), "{input}").unwrap();
    let out = child.wait_with_output().unwrap();
    let replies: Vec<Value> = String::from_utf8(out.stdout)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    let ids: Vec<Value> = replies.iter().map(|r| r["id"].clone()).collect();
    let null = Value::Null;
    assert_eq!(
        ids,
        [null.clone(), null.clone(), null.clone(), null, 1.into(), "two".into(), "after".into()]
    );
    for bad in &replies[..6] {
        assert_eq!(bad["error"]["code"], -32600, "{bad}");
    }
    assert!(replies[6]["result"].is_object(), "{}", replies[6]);
}
