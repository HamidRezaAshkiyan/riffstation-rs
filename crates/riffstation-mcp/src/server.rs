//! Transport-agnostic MCP server core (JSON-RPC 2.0) and the stdio loop.
//!
//! `McpServer::handle` maps one JSON-RPC message to at most one reply, so the
//! same core can sit behind stdio now and HTTP later. Protocol handling is
//! dual-era: the legacy `initialize` handshake (2025-11-25 and earlier) and the
//! stateless 2026-07-28 revision (`server/discover`, per-request `_meta`).
//! Stdout carries only JSON-RPC replies; all logging goes to stderr.

use riffstation_core::service::Service;
use riffstation_core::workspace::Workspace;
use serde_json::{json, Map, Value};
use std::io::{BufRead, Write};
use std::panic::{catch_unwind, AssertUnwindSafe};

pub const SERVER_NAME: &str = "riffstation-mcp";
/// Newest revision, served statelessly (no handshake).
pub const MODERN_VERSION: &str = "2026-07-28";
/// Newest handshake-based revision; the fallback answer to `initialize`.
pub const LEGACY_LATEST: &str = "2025-11-25";
const LEGACY_VERSIONS: [&str; 4] = ["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];
const VERSION_META_KEY: &str = "io.modelcontextprotocol/protocolVersion";
const SERVER_INFO_META_KEY: &str = "io.modelcontextprotocol/serverInfo";

const PARSE_ERROR: i64 = -32700;
const INVALID_REQUEST: i64 = -32600;
const METHOD_NOT_FOUND: i64 = -32601;
const INVALID_PARAMS: i64 = -32602;
const UNSUPPORTED_VERSION: i64 = -32022;

/// A tool failure. Reported to the agent as a tool result with `isError: true`
/// and this plain-English message, never as a JSON-RPC protocol error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolError {
    pub message: String,
}

impl ToolError {
    pub fn new(message: impl Into<String>) -> Self {
        Self { message: message.into() }
    }
}

impl From<String> for ToolError {
    fn from(message: String) -> Self {
        Self { message }
    }
}

impl From<&str> for ToolError {
    fn from(message: &str) -> Self {
        Self { message: message.to_string() }
    }
}

pub type ToolHandler = fn(&McpServer, Value) -> Result<Value, ToolError>;

pub struct ToolDef {
    pub name: &'static str,
    pub description: &'static str,
    /// JSON Schema (an object schema) for the tool arguments.
    pub input_schema: Value,
    pub handler: ToolHandler,
}

pub struct McpServer {
    pub service: Service,
    pub workspace: Workspace,
    tools: Vec<ToolDef>,
}

impl McpServer {
    pub fn new(service: Service, workspace: Workspace) -> Self {
        Self { service, workspace, tools: Vec::new() }
    }

    /// Adds a tool. Registry order is the `tools/list` order. Registering a name
    /// twice replaces the earlier definition in place.
    pub fn register(&mut self, tool: ToolDef) {
        match self.tools.iter_mut().find(|t| t.name == tool.name) {
            Some(slot) => *slot = tool,
            None => self.tools.push(tool),
        }
    }

    /// Handles one JSON-RPC message. `None` means no reply (notifications).
    pub fn handle(&self, request: Value) -> Option<Value> {
        let Some(obj) = request.as_object() else {
            return Some(error(Value::Null, INVALID_REQUEST, "Invalid request: expected a JSON object", None));
        };
        let id = obj.get("id").cloned();
        let Some(method) = obj.get("method").and_then(Value::as_str) else {
            return Some(error(
                id.unwrap_or(Value::Null),
                INVALID_REQUEST,
                "Invalid request: missing method",
                None,
            ));
        };
        // A message without an id is a notification: never answered, even when unknown.
        let id = id?;
        let params = obj.get("params").cloned().unwrap_or(Value::Null);

        let requested = params
            .get("_meta")
            .and_then(|m| m.get(VERSION_META_KEY))
            .and_then(Value::as_str);
        if let Some(v) = requested {
            if v != MODERN_VERSION && !LEGACY_VERSIONS.contains(&v) {
                return Some(error(
                    id,
                    UNSUPPORTED_VERSION,
                    "Unsupported protocol version",
                    Some(json!({ "supported": supported_versions(), "requested": v })),
                ));
            }
        }
        let modern = requested == Some(MODERN_VERSION);

        Some(match method {
            "initialize" => ok(id, self.initialize(&params)),
            "server/discover" => ok(id, self.discover()),
            "ping" => ok(id, json!({})),
            "tools/list" => ok(id, self.tools_list(modern)),
            "tools/call" => match self.tools_call(&params, modern) {
                Ok(result) => ok(id, result),
                Err(message) => error(id, INVALID_PARAMS, &message, None),
            },
            other => error(id, METHOD_NOT_FOUND, &format!("Method not found: {other}"), None),
        })
    }

    fn server_info() -> Value {
        json!({ "name": SERVER_NAME, "version": env!("CARGO_PKG_VERSION") })
    }

    fn initialize(&self, params: &Value) -> Value {
        let asked = params.get("protocolVersion").and_then(Value::as_str).unwrap_or("");
        let version = if LEGACY_VERSIONS.contains(&asked) { asked } else { LEGACY_LATEST };
        json!({
            "protocolVersion": version,
            "capabilities": { "tools": {} },
            "serverInfo": Self::server_info(),
        })
    }

    fn discover(&self) -> Value {
        json!({
            "resultType": "complete",
            "supportedVersions": supported_versions(),
            "capabilities": { "tools": {} },
            "_meta": { SERVER_INFO_META_KEY: Self::server_info() },
        })
    }

    fn tools_list(&self, modern: bool) -> Value {
        let tools: Vec<Value> = self
            .tools
            .iter()
            .map(|t| json!({ "name": t.name, "description": t.description, "inputSchema": t.input_schema }))
            .collect();
        let mut result = json!({ "tools": tools });
        if modern {
            result["resultType"] = json!("complete");
        }
        result
    }

    /// `Err` carries a protocol-level message (bad params, unknown tool).
    fn tools_call(&self, params: &Value, modern: bool) -> Result<Value, String> {
        let name = params
            .get("name")
            .and_then(Value::as_str)
            .ok_or_else(|| "Invalid params: tools/call needs a string 'name'".to_string())?;
        let args = match params.get("arguments") {
            None | Some(Value::Null) => Value::Object(Map::new()),
            Some(a @ Value::Object(_)) => a.clone(),
            Some(_) => return Err("Invalid params: 'arguments' must be an object".to_string()),
        };
        let tool = self
            .tools
            .iter()
            .find(|t| t.name == name)
            .ok_or_else(|| format!("Unknown tool: {name}"))?;

        let outcome = catch_unwind(AssertUnwindSafe(|| (tool.handler)(self, args)))
            .unwrap_or_else(|_| {
                eprintln!("riffstation-mcp: tool '{name}' panicked");
                Err(ToolError::new(format!("The {name} tool hit an internal error. Check the state with get_state before retrying.")))
            });

        let mut result = match outcome {
            Ok(value) => {
                let text = match &value {
                    Value::String(s) => s.clone(),
                    other => other.to_string(),
                };
                let mut r = json!({ "content": [{ "type": "text", "text": text }], "isError": false });
                if value.is_object() {
                    r["structuredContent"] = value;
                }
                r
            }
            Err(e) => json!({ "content": [{ "type": "text", "text": e.message }], "isError": true }),
        };
        if modern {
            result["resultType"] = json!("complete");
        }
        Ok(result)
    }
}

fn supported_versions() -> Vec<&'static str> {
    let mut v = vec![MODERN_VERSION];
    v.extend(LEGACY_VERSIONS);
    v
}

fn ok(id: Value, result: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

fn error(id: Value, code: i64, message: &str, data: Option<Value>) -> Value {
    let mut e = json!({ "code": code, "message": message });
    if let Some(d) = data {
        e["data"] = d;
    }
    json!({ "jsonrpc": "2.0", "id": id, "error": e })
}

/// Handles one line of input: `None` for blank lines and notifications, a
/// serialised reply otherwise. Unparseable JSON yields a parse-error reply.
pub fn handle_line(server: &McpServer, line: &str) -> Option<String> {
    let line = line.trim();
    if line.is_empty() {
        return None;
    }
    let reply = match serde_json::from_str::<Value>(line) {
        Ok(request) => server.handle(request)?,
        Err(e) => error(Value::Null, PARSE_ERROR, &format!("Parse error: {e}"), None),
    };
    Some(reply.to_string())
}

/// Serves newline-delimited JSON-RPC from `input` to `output` until EOF.
pub fn run_lines<R: BufRead, W: Write>(server: &McpServer, mut input: R, mut output: W) -> std::io::Result<()> {
    let mut buf = Vec::new();
    loop {
        buf.clear();
        if input.read_until(b'\n', &mut buf)? == 0 {
            return Ok(());
        }
        let line = String::from_utf8_lossy(&buf);
        if let Some(reply) = handle_line(server, &line) {
            output.write_all(reply.as_bytes())?;
            output.write_all(b"\n")?;
            output.flush()?;
        }
    }
}

/// Runs the server on the process stdin and stdout until stdin closes.
pub fn run_stdio(server: McpServer) {
    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    if let Err(e) = run_lines(&server, stdin.lock(), stdout.lock()) {
        eprintln!("riffstation-mcp: stdio closed with error: {e}");
    }
}
