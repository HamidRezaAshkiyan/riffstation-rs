use riffstation_core::audio::engine::OutputMode;
use riffstation_core::service::Service;
use riffstation_core::workspace::Workspace;
use riffstation_mcp::server::{handle_line, McpServer, ToolDef, ToolError};
use serde_json::{json, Value};
use std::io::Write;
use std::process::{Command, Stdio};

fn server_in(dir: &tempfile::TempDir) -> McpServer {
    let ws = Workspace::new(dir.path().to_path_buf(), vec![]).unwrap();
    let service = Service::new(dir.path().join(".riffstation-data"), OutputMode::Offline, false);
    McpServer::new(service, ws)
}

fn echo_tool(_: &McpServer, args: Value) -> Result<Value, ToolError> {
    Ok(json!({ "echo": args }))
}

fn failing_tool(_: &McpServer, _: Value) -> Result<Value, ToolError> {
    Err(ToolError::new("No active track loaded"))
}

fn with_dummies(dir: &tempfile::TempDir) -> McpServer {
    let mut s = server_in(dir);
    s.register(ToolDef {
        name: "echo",
        description: "Echoes its arguments",
        input_schema: json!({"type": "object", "properties": {"x": {"type": "number"}}}),
        handler: echo_tool,
    });
    s.register(ToolDef {
        name: "fail",
        description: "Always fails",
        input_schema: json!({"type": "object", "properties": {}}),
        handler: failing_tool,
    });
    s
}

#[test]
fn initialize_returns_server_info_and_tools_capability() {
    let dir = tempfile::tempdir().unwrap();
    let s = server_in(&dir);
    let r = s
        .handle(json!({"jsonrpc":"2.0","id":1,"method":"initialize",
            "params":{"protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"t","version":"1"}}}))
        .unwrap();
    assert_eq!(r["id"], 1);
    assert_eq!(r["result"]["protocolVersion"], "2025-11-25");
    assert_eq!(r["result"]["serverInfo"]["name"], "riffstation-mcp");
    assert!(r["result"]["serverInfo"]["version"].is_string());
    assert!(r["result"]["capabilities"]["tools"].is_object());
}

#[test]
fn initialize_with_unknown_version_answers_with_a_supported_one() {
    let dir = tempfile::tempdir().unwrap();
    let s = server_in(&dir);
    let r = s
        .handle(json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"1999-01-01"}}))
        .unwrap();
    assert_eq!(r["result"]["protocolVersion"], "2025-11-25");
}

#[test]
fn server_discover_lists_supported_versions() {
    let dir = tempfile::tempdir().unwrap();
    let s = server_in(&dir);
    let r = s.handle(json!({"jsonrpc":"2.0","id":"d","method":"server/discover","params":{}})).unwrap();
    let v: Vec<&str> = r["result"]["supportedVersions"].as_array().unwrap().iter().map(|x| x.as_str().unwrap()).collect();
    assert!(v.contains(&"2026-07-28") && v.contains(&"2025-11-25"));
    assert!(r["result"]["capabilities"]["tools"].is_object());
    assert_eq!(r["result"]["_meta"]["io.modelcontextprotocol/serverInfo"]["name"], "riffstation-mcp");
}

#[test]
fn modern_request_with_unsupported_version_gets_error_32022() {
    let dir = tempfile::tempdir().unwrap();
    let s = server_in(&dir);
    let r = s
        .handle(json!({"jsonrpc":"2.0","id":3,"method":"tools/list",
            "params":{"_meta":{"io.modelcontextprotocol/protocolVersion":"1900-01-01"}}}))
        .unwrap();
    assert_eq!(r["error"]["code"], -32022);
    assert!(r["error"]["data"]["supported"].is_array());
    assert_eq!(r["error"]["data"]["requested"], "1900-01-01");
}

#[test]
fn modern_tools_call_result_is_marked_complete() {
    let dir = tempfile::tempdir().unwrap();
    let s = with_dummies(&dir);
    let r = s
        .handle(json!({"jsonrpc":"2.0","id":4,"method":"tools/call",
            "params":{"name":"echo","arguments":{},"_meta":{"io.modelcontextprotocol/protocolVersion":"2026-07-28"}}}))
        .unwrap();
    assert_eq!(r["result"]["resultType"], "complete");
    assert_eq!(r["result"]["isError"], false);
}

#[test]
fn initialized_notification_returns_none() {
    let dir = tempfile::tempdir().unwrap();
    let s = server_in(&dir);
    assert!(s.handle(json!({"jsonrpc":"2.0","method":"notifications/initialized"})).is_none());
}

#[test]
fn ping_returns_empty_result() {
    let dir = tempfile::tempdir().unwrap();
    let s = server_in(&dir);
    let r = s.handle(json!({"jsonrpc":"2.0","id":9,"method":"ping"})).unwrap();
    assert_eq!(r["result"], json!({}));
}

#[test]
fn tools_list_returns_registered_tools() {
    let dir = tempfile::tempdir().unwrap();
    let s = with_dummies(&dir);
    let r = s.handle(json!({"jsonrpc":"2.0","id":2,"method":"tools/list"})).unwrap();
    let tools = r["result"]["tools"].as_array().unwrap();
    let names: Vec<&str> = tools.iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["echo", "fail"], "registry order is preserved");
    assert_eq!(tools[0]["description"], "Echoes its arguments");
    assert_eq!(tools[0]["inputSchema"]["type"], "object");
}

#[test]
fn tools_list_is_empty_with_no_tools_registered() {
    let dir = tempfile::tempdir().unwrap();
    let s = server_in(&dir);
    let r = s.handle(json!({"jsonrpc":"2.0","id":2,"method":"tools/list"})).unwrap();
    assert_eq!(r["result"]["tools"], json!([]));
}

#[test]
fn unknown_method_returns_jsonrpc_error() {
    let dir = tempfile::tempdir().unwrap();
    let s = server_in(&dir);
    let r = s.handle(json!({"jsonrpc":"2.0","id":5,"method":"no/such/method"})).unwrap();
    assert_eq!(r["id"], 5);
    assert_eq!(r["error"]["code"], -32601);
    assert!(r.get("result").is_none());
}

#[test]
fn request_without_method_is_invalid_request() {
    let dir = tempfile::tempdir().unwrap();
    let s = server_in(&dir);
    let r = s.handle(json!({"jsonrpc":"2.0","id":6})).unwrap();
    assert_eq!(r["error"]["code"], -32600);
    assert_eq!(r["id"], 6);
    let r = s.handle(json!([1, 2])).unwrap();
    assert_eq!(r["error"]["code"], -32600);
    assert_eq!(r["id"], Value::Null);
}

#[test]
fn tools_call_unknown_tool_is_a_jsonrpc_error() {
    let dir = tempfile::tempdir().unwrap();
    let s = with_dummies(&dir);
    let r = s
        .handle(json!({"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"nope","arguments":{}}}))
        .unwrap();
    assert_eq!(r["error"]["code"], -32602);
    assert!(r["error"]["message"].as_str().unwrap().contains("nope"));
    assert!(r.get("result").is_none());
}

#[test]
fn tools_call_without_name_is_invalid_params() {
    let dir = tempfile::tempdir().unwrap();
    let s = with_dummies(&dir);
    let r = s.handle(json!({"jsonrpc":"2.0","id":7,"method":"tools/call","params":{}})).unwrap();
    assert_eq!(r["error"]["code"], -32602);
}

#[test]
fn tools_call_runs_registered_tool_and_wraps_result() {
    let dir = tempfile::tempdir().unwrap();
    let s = with_dummies(&dir);
    let r = s
        .handle(json!({"jsonrpc":"2.0","id":8,"method":"tools/call","params":{"name":"echo","arguments":{"x":3}}}))
        .unwrap();
    let res = &r["result"];
    assert_eq!(res["isError"], false);
    assert_eq!(res["structuredContent"]["echo"]["x"], 3);
    assert_eq!(res["content"][0]["type"], "text");
    let text: Value = serde_json::from_str(res["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(text["echo"]["x"], 3);
    assert!(res.get("resultType").is_none(), "legacy request gets no resultType");
}

#[test]
fn tools_call_missing_arguments_defaults_to_empty_object() {
    let dir = tempfile::tempdir().unwrap();
    let s = with_dummies(&dir);
    let r = s.handle(json!({"jsonrpc":"2.0","id":8,"method":"tools/call","params":{"name":"echo"}})).unwrap();
    assert_eq!(r["result"]["structuredContent"]["echo"], json!({}));
}

#[test]
fn tool_error_becomes_is_error_result_not_jsonrpc_error() {
    let dir = tempfile::tempdir().unwrap();
    let s = with_dummies(&dir);
    let r = s
        .handle(json!({"jsonrpc":"2.0","id":9,"method":"tools/call","params":{"name":"fail","arguments":{}}}))
        .unwrap();
    assert!(r.get("error").is_none());
    assert_eq!(r["result"]["isError"], true);
    assert_eq!(r["result"]["content"][0]["text"], "No active track loaded");
}

#[test]
fn panicking_tool_is_reported_as_tool_error_and_server_survives() {
    fn boom(_: &McpServer, _: Value) -> Result<Value, ToolError> {
        panic!("kaboom")
    }
    let dir = tempfile::tempdir().unwrap();
    let mut s = server_in(&dir);
    s.register(ToolDef { name: "boom", description: "", input_schema: json!({"type":"object"}), handler: boom });
    let r = s.handle(json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"boom"}})).unwrap();
    assert_eq!(r["result"]["isError"], true);
    assert!(s.handle(json!({"jsonrpc":"2.0","id":2,"method":"ping"})).is_some());
}

#[test]
fn malformed_json_line_does_not_crash_the_loop() {
    let dir = tempfile::tempdir().unwrap();
    let s = server_in(&dir);
    let bad: Value = serde_json::from_str(&handle_line(&s, "{not json").unwrap()).unwrap();
    assert_eq!(bad["error"]["code"], -32700);
    assert_eq!(bad["id"], Value::Null);
    // The next line is still served.
    let ok: Value =
        serde_json::from_str(&handle_line(&s, r#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#).unwrap()).unwrap();
    assert_eq!(ok["result"], json!({}));
    // Blank lines and notifications produce no output.
    assert!(handle_line(&s, "   ").is_none());
    assert!(handle_line(&s, r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#).is_none());
}

#[test]
fn real_binary_serves_three_replies_in_order_and_exits_on_eof() {
    let dir = tempfile::tempdir().unwrap();
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_riffstation-mcp"));
    cmd.env("RIFFSTATION_WORKSPACE", dir.path())
        .env_remove("RIFFSTATION_AUDIO")
        .env_remove("RIFFSTATION_ALLOW_DIRS")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd.spawn().unwrap();
    {
        let stdin = child.stdin.as_mut().unwrap();
        writeln!(stdin, r#"{{"jsonrpc":"2.0","id":1,"method":"initialize","params":{{"protocolVersion":"2025-11-25"}}}}"#).unwrap();
        writeln!(stdin, "this is not json").unwrap();
        writeln!(stdin, r#"{{"jsonrpc":"2.0","id":2,"method":"tools/list"}}"#).unwrap();
    }
    drop(child.stdin.take());
    let pid = child.id();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(child.wait_with_output());
    });
    let out = match rx.recv_timeout(std::time::Duration::from_secs(20)) {
        Ok(out) => out.unwrap(),
        Err(_) => {
            let _ = Command::new("kill").args(["-9", &pid.to_string()]).status();
            panic!("riffstation-mcp did not exit within 20 s of stdin closing");
        }
    };
    assert!(out.status.success(), "stderr: {}", String::from_utf8_lossy(&out.stderr));
    let stdout = String::from_utf8(out.stdout).unwrap();
    let lines: Vec<&str> = stdout.lines().collect();
    assert_eq!(lines.len(), 3, "stdout was: {stdout}");
    let replies: Vec<Value> =
        lines.iter().map(|l| serde_json::from_str(l).expect("each stdout line is JSON")).collect();
    assert_eq!(replies[0]["id"], 1);
    assert_eq!(replies[0]["result"]["serverInfo"]["name"], "riffstation-mcp");
    assert_eq!(replies[1]["error"]["code"], -32700);
    assert_eq!(replies[1]["id"], Value::Null);
    assert_eq!(replies[2]["id"], 2);
    assert!(replies[2]["result"]["tools"].is_array());
}
