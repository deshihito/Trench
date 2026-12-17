use trench_core::json::JsonValue;

use crate::tools::{self, SessionStore};

pub const MCP_PROTOCOL_VERSION: &str = "2024-11-05";

pub const PARSE_ERROR_CODE: i64 = -32700;
pub const INVALID_REQUEST_CODE: i64 = -32600;
pub const METHOD_NOT_FOUND_CODE: i64 = -32601;

enum RpcOutcome {
    Ok {
        id: JsonValue,
        result: JsonValue,
    },
    Err {
        id: JsonValue,
        code: i64,
        message: String,
    },
}

impl RpcOutcome {
    fn into_json_value(self) -> JsonValue {
        match self {
            Self::Ok { id, result } => make_response_value(id, result),
            Self::Err { id, code, message } => make_error_value(id, code, &message),
        }
    }

    fn into_string(self) -> String {
        match self {
            Self::Ok { id, result } => make_response(id, result),
            Self::Err { id, code, message } => make_error(id, code, &message),
        }
    }
}

pub fn make_response(id: JsonValue, result: JsonValue) -> String {
    make_response_value(id, result).stringify()
}

pub fn make_error(id: JsonValue, code: i64, message: &str) -> String {
    make_error_value(id, code, message).stringify()
}

fn make_response_value(id: JsonValue, result: JsonValue) -> JsonValue {
    JsonValue::Object(vec![
        ("jsonrpc".into(), JsonValue::Str("2.0".into())),
        ("id".into(), id),
        ("result".into(), result),
    ])
}

fn make_error_value(id: JsonValue, code: i64, message: &str) -> JsonValue {
    JsonValue::Object(vec![
        ("jsonrpc".into(), JsonValue::Str("2.0".into())),
        ("id".into(), id),
        (
            "error".into(),
            JsonValue::Object(vec![
                ("code".into(), JsonValue::Number(code as f64)),
                ("message".into(), JsonValue::Str(message.to_string())),
            ]),
        ),
    ])
}

pub fn initialize_result() -> JsonValue {
    JsonValue::Object(vec![
        (
            "protocolVersion".into(),
            JsonValue::Str(MCP_PROTOCOL_VERSION.into()),
        ),
        (
            "capabilities".into(),
            JsonValue::Object(vec![("tools".into(), JsonValue::Object(Vec::new()))]),
        ),
        (
            "serverInfo".into(),
            JsonValue::Object(vec![
                ("name".into(), JsonValue::Str("trench-mcp".into())),
                (
                    "version".into(),
                    JsonValue::Str(env!("CARGO_PKG_VERSION").into()),
                ),
            ]),
        ),
    ])
}

pub fn handle_jsonrpc_line(raw: &str, store: &mut SessionStore) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }

    let parsed = match JsonValue::parse(trimmed) {
        Ok(v) => v,
        Err(e) => {
            return Some(make_error(
                JsonValue::Null,
                PARSE_ERROR_CODE,
                &format!("Parse error: {e}"),
            ));
        }
    };

    match parsed {
        JsonValue::Array(batch) => {
            if batch.is_empty() {
                return Some(make_error(
                    JsonValue::Null,
                    INVALID_REQUEST_CODE,
                    "Invalid Request: empty batch array",
                ));
            }
            let mut responses = Vec::new();
            for item in &batch {
                if let Some(outcome) = handle_request_object(item, store) {
                    responses.push(outcome.into_json_value());
                }
            }
            if responses.is_empty() {
                None
            } else {
                Some(JsonValue::Array(responses).stringify())
            }
        }
        obj @ JsonValue::Object(_) => {
            handle_request_object(&obj, store).map(RpcOutcome::into_string)
        }
        _ => Some(make_error(
            JsonValue::Null,
            INVALID_REQUEST_CODE,
            "Invalid Request: expected JSON-RPC object",
        )),
    }
}

fn handle_request_object(req: &JsonValue, store: &mut SessionStore) -> Option<RpcOutcome> {
    if req.as_object().is_none() {
        return Some(RpcOutcome::Err {
            id: JsonValue::Null,
            code: INVALID_REQUEST_CODE,
            message: "Invalid Request: expected JSON object".to_string(),
        });
    }

    let id_field = req.get("id").cloned();
    if let Some(ref id_val) = id_field {
        if !is_valid_jsonrpc_id(id_val) {
            return Some(RpcOutcome::Err {
                id: JsonValue::Null,
                code: INVALID_REQUEST_CODE,
                message: "Invalid Request: 'id' must be a string, number, or null".to_string(),
            });
        }
    }

    let version_ok = req.get("jsonrpc").and_then(JsonValue::as_str) == Some("2.0");
    if !version_ok {
        return Some(RpcOutcome::Err {
            id: id_field.unwrap_or(JsonValue::Null),
            code: INVALID_REQUEST_CODE,
            message: "Invalid Request: 'jsonrpc' must be '2.0'".to_string(),
        });
    }

    let Some(method) = req.get("method").and_then(JsonValue::as_str) else {
        return Some(RpcOutcome::Err {
            id: id_field.unwrap_or(JsonValue::Null),
            code: INVALID_REQUEST_CODE,
            message: "Invalid Request: missing string 'method'".to_string(),
        });
    };

    // id フィールドを持たないメッセージは JSON-RPC 2.0 Notification（notifications/initialized 等）であり応答を返さない
    let id = id_field?;

    match method {
        "initialize" => {
            if let Some(params) = req.get("params") {
                if !matches!(params, JsonValue::Object(_) | JsonValue::Null) {
                    return Some(RpcOutcome::Err {
                        id,
                        code: tools::INVALID_PARAMS_CODE,
                        message: "Invalid params: 'initialize' params must be an object"
                            .to_string(),
                    });
                }
            }
            Some(RpcOutcome::Ok {
                id,
                result: initialize_result(),
            })
        }
        "ping" => Some(RpcOutcome::Ok {
            id,
            result: JsonValue::Object(Vec::new()),
        }),
        "tools/list" => Some(RpcOutcome::Ok {
            id,
            result: tools::list_tools_payload(),
        }),
        "tools/call" => match tools::dispatch_tool_call(req.get("params"), store) {
            Ok(result) => Some(RpcOutcome::Ok { id, result }),
            Err((code, message)) => Some(RpcOutcome::Err { id, code, message }),
        },
        other if other.starts_with("notifications/") => None,
        other => Some(RpcOutcome::Err {
            id,
            code: METHOD_NOT_FOUND_CODE,
            message: format!("Method not found: '{other}'"),
        }),
    }
}

fn is_valid_jsonrpc_id(val: &JsonValue) -> bool {
    matches!(
        val,
        JsonValue::Null | JsonValue::Str(_) | JsonValue::Number(_)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn initialize_returns_protocol_2024_11_05_tools_capability_and_server_info() {
        let mut store = SessionStore::new();
        let req = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05","capabilities":{},"clientInfo":{"name":"test-client","version":"1.0"}}}"#;
        let resp_str = handle_jsonrpc_line(req, &mut store).expect("initialize response");
        let resp = JsonValue::parse(&resp_str).expect("valid json");

        assert_eq!(resp.get("jsonrpc").and_then(JsonValue::as_str), Some("2.0"));
        assert_eq!(resp.get("id").and_then(JsonValue::as_i64), Some(1));
        let result = resp.get("result").expect("result object");
        assert_eq!(
            result.get("protocolVersion").and_then(JsonValue::as_str),
            Some("2024-11-05")
        );
        assert!(result
            .get("capabilities")
            .and_then(|c| c.get("tools"))
            .and_then(JsonValue::as_object)
            .is_some());
        assert_eq!(
            result
                .get("serverInfo")
                .and_then(|s| s.get("name"))
                .and_then(JsonValue::as_str),
            Some("trench-mcp")
        );
    }

    #[test]
    fn notifications_without_id_produce_no_response() {
        let mut store = SessionStore::new();
        let initialized = r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#;
        let cancelled =
            r#"{"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":9}}"#;

        assert!(handle_jsonrpc_line(initialized, &mut store).is_none());
        assert!(handle_jsonrpc_line(cancelled, &mut store).is_none());
        assert!(handle_jsonrpc_line("   ", &mut store).is_none());
    }

    #[test]
    fn ping_returns_empty_object_and_preserves_string_or_number_id() {
        let mut store = SessionStore::new();
        let resp_str = handle_jsonrpc_line(
            r#"{"jsonrpc":"2.0","id":"ping-42","method":"ping"}"#,
            &mut store,
        )
        .expect("ping response");
        let resp = JsonValue::parse(&resp_str).expect("json");

        assert_eq!(resp.get("id").and_then(JsonValue::as_str), Some("ping-42"));
        assert_eq!(
            resp.get("result")
                .and_then(JsonValue::as_object)
                .map(|o| o.len()),
            Some(0)
        );
    }

    #[test]
    fn malformed_json_returns_standard_parse_error_32700() {
        let mut store = SessionStore::new();
        let resp_str = handle_jsonrpc_line("{broken json", &mut store).expect("error response");
        let resp = JsonValue::parse(&resp_str).expect("json");
        assert_eq!(
            resp.get("error")
                .and_then(|e| e.get("code"))
                .and_then(JsonValue::as_i64),
            Some(PARSE_ERROR_CODE)
        );
    }

    #[test]
    fn invalid_jsonrpc_envelope_returns_invalid_request_32600() {
        let mut store = SessionStore::new();
        let bad_ver =
            handle_jsonrpc_line(r#"{"jsonrpc":"1.0","id":2,"method":"ping"}"#, &mut store)
                .expect("error");
        let parsed = JsonValue::parse(&bad_ver).expect("json");
        assert_eq!(
            parsed
                .get("error")
                .and_then(|e| e.get("code"))
                .and_then(JsonValue::as_i64),
            Some(INVALID_REQUEST_CODE)
        );

        let missing_method =
            handle_jsonrpc_line(r#"{"jsonrpc":"2.0","id":3}"#, &mut store).expect("error");
        let parsed2 = JsonValue::parse(&missing_method).expect("json");
        assert_eq!(
            parsed2
                .get("error")
                .and_then(|e| e.get("code"))
                .and_then(JsonValue::as_i64),
            Some(INVALID_REQUEST_CODE)
        );
    }

    #[test]
    fn unknown_method_returns_method_not_found_32601() {
        let mut store = SessionStore::new();
        let resp_str = handle_jsonrpc_line(
            r#"{"jsonrpc":"2.0","id":7,"method":"resources/list"}"#,
            &mut store,
        )
        .expect("error");
        let resp = JsonValue::parse(&resp_str).expect("json");
        assert_eq!(resp.get("id").and_then(JsonValue::as_i64), Some(7));
        assert_eq!(
            resp.get("error")
                .and_then(|e| e.get("code"))
                .and_then(JsonValue::as_i64),
            Some(METHOD_NOT_FOUND_CODE)
        );
    }
}
