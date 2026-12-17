mod protocol;
mod tools;

use std::io::{self, BufRead, Write};
use trench_core::json::JsonValue;

fn main() {
    let stdin = io::stdin();
    let mut stdout = io::stdout();
    for line in stdin.lock().lines() {
        let Ok(raw) = line else { break };
        if raw.trim().is_empty() {
            continue;
        }
        let resp = match JsonValue::parse(&raw) {
            Ok(req) => {
                let id = req.get("id").cloned().unwrap_or(JsonValue::Null);
                let method = req.get("method").and_then(JsonValue::as_str).unwrap_or("");
                match method {
                    "tools/list" => Some(protocol::make_response(id, tools::list_tools_payload())),
                    _ => Some(protocol::make_error(id, -32601, "Method not implemented")),
                }
            }
            Err(e) => Some(protocol::make_error(JsonValue::Null, -32700, &e)),
        };
        if let Some(out) = resp {
            let _ = writeln!(stdout, "{out}");
            let _ = stdout.flush();
        }
    }
}
