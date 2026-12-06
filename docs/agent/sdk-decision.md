# MCP SDK decision (Task 7)

Date: 2026-12-06. Verdict: hand-write JSON-RPC over stdio; revisit `rmcp` for stage 4.

## Rule (design doc, section 8a item 4)

Use a Rust MCP SDK only if it is MIT or Apache-2.0, actively maintained and widely used; otherwise hand-write JSON-RPC over stdio. Keep the server core transport-agnostic so stage 4 can reuse it over HTTP.

## Evidence

Collected 2026-12-06 from the crates.io API (`https://crates.io/api/v1/crates/<name>`) and `gh repo view`.

| Candidate | SPDX (crates.io) | Latest release | Cadence | Downloads (total / recent 90d) | Repo | Runtime |
|---|---|---|---|---|---|---|
| `rmcp` 3.12.1 (github.com/modelcontextprotocol/rust-sdk, official) | Apache-2.0 | 2026-12-02 | 76 versions since 2025-03-16; 3.8.0 (10-26), 3.9.0 (11-05), 3.10.0 (11-12), 3.11.0 (11-17), 3.12.0 (11-26), 3.12.1 (12-02) | 59,836,727 / 35,227,317 | pushed 2026-12-03, 4,197 stars, not archived. GitHub licence detector says "Other" because LICENSE carries a transition notice (see below) | tokio required (`sync, macros, rt, time`), futures, tokio-util, tracing, jiff, sha2, schemars optional; MSRV 1.88; handlers are async, macro-driven |
| `rust-mcp-sdk` 2.1.0 (rust-mcp-stack/rust-mcp-sdk, third party) | MIT | 2026-11-29 (a 1.1.1 patch line was published 2026-12-05) | 48 versions since 2025-03-29 | 366,712 / 106,403 | pushed 2026-12-05, 204 stars, MIT, not archived | tokio required, async-trait, rust-mcp-schema, rust-mcp-transport |
| `mcp-sdk` 0.0.3 (AntigmaLabs) | Apache-2.0 | 2025-01-20 | 3 versions, abandoned | 13,755 / 954 | n/a | n/a |
| `mcp_rust_sdk` 0.1.1 (Derek-X-Wang) | MIT | 2024-12-01 | 2 versions, abandoned | 6,757 / 985 | n/a | n/a |

`rmcp` licence detail: the repo LICENSE says the project is moving from MIT to Apache-2.0; new code is Apache-2.0 and contributions whose authors have not yet consented to relicense stay MIT. Both are permitted by the rule. `rmcp` implements the 2026-07-28 revision and still speaks older ones (`ProtocolVersion::V_2026_07_28`, `V_2025_11_25` and earlier in `crates/rmcp/src/model.rs`).

## Verdict against the rule

- `rmcp`: passes all three tests (Apache-2.0, weekly releases, about 60M downloads, official). It is eligible.
- `rust-mcp-sdk`: passes licence and maintenance, but is third party with roughly 1/160 of the downloads; not preferred over the official crate.
- `mcp-sdk`, `mcp_rust_sdk`: abandoned; fail.

## Decision: hand-write, with `rmcp` as the stage 4 candidate

`rmcp` is eligible, so this is a fit judgment, not a rule failure. Reasons for hand-writing now:

1. `rmcp` owns the dispatch loop: you implement an async `ServerHandler` and it drives requests over a tokio transport. The mandated core, `McpServer::handle(Value) -> Option<Value>` plus a `ToolDef` registry of plain `fn(&McpServer, Value) -> Result<Value, ToolError>`, would be reduced to a thin adapter, or `rmcp` would be used for types only. Types-only use buys little, because every message here is built as `serde_json::Value`.
2. The engine and `Service` are synchronous and thread-based. `rmcp` forces tokio into the dependency tree of a crate that otherwise has none (core carries cpal, symphonia, tract and ureq already), plus macro-heavy tool handlers and MSRV 1.88, for a surface of about 25 tools with simple JSON schemas.
3. The whole protocol subset needed (initialize, server/discover, ping, tools/list, tools/call) is about 150 lines, covered by 19 tests, including a spawn-the-binary test.
4. Stage 4 needs a streamable HTTP transport with a per-launch token file. That is where `rmcp` earns its keep (session handling, SSE, auth helpers). The core stays transport-agnostic, so adopting `rmcp`'s HTTP server at stage 4 and routing its calls into `McpServer::handle` remains open. Re-check licence, maintenance and the then-current protocol revision before doing so.

Risk accepted: hand-written protocol code must track spec revisions. Mitigation: the surface is tiny, and the test file pins behaviour for both eras.

## Protocol revision

Verified on the spec site on 2026-12-06 (modelcontextprotocol.io/specification/versioning, `/2026-07-28/basic/versioning`, `/2026-07-28/server/discover`, `/2026-07-28/basic/transports/stdio`, `/2026-07-28/server/tools`): the current revision is **2026-07-28**. It has no `initialize` handshake. Every request carries `_meta["io.modelcontextprotocol/protocolVersion"]`; servers MUST implement `server/discover`; an unsupported version gets error code -32022 with `data: {supported, requested}`; results carry `resultType: "complete"`. The previous revision, 2025-11-25, uses the `initialize` handshake. The spec describes a dual-era server that serves both on the same process, and the task requires `initialize`, so the server is dual-era:

- `initialize`: echoes the requested version if it is 2025-11-25, 2025-06-18, 2025-03-26 or 2024-11-05, else answers 2025-11-25.
- `server/discover`: `supportedVersions` is `["2026-07-28","2025-11-25","2025-06-18","2025-03-26","2024-11-05"]`, capabilities `{tools: {}}`, server info under `_meta["io.modelcontextprotocol/serverInfo"]`.
- Requests whose `_meta` names 2026-07-28 are served statelessly and get `resultType: "complete"` on `tools/list` and `tools/call` results; a `_meta` version outside the supported list gets -32022. Requests with no `_meta` version are served as legacy.

Not verified against a real client: neither revision was exercised with Claude Code or another real MCP client in this task, only with hand-written requests.

Review: the controller reviewed and accepted the hand-written decision, with `rmcp` named as the candidate for the stage 4 HTTP transport.
