use trench_core::json::JsonValue;

pub fn make_response(id: JsonValue, result: JsonValue) -> String {
    JsonValue::Object(vec![
        ("jsonrpc".into(), JsonValue::Str("2.0".into())),
        ("id".into(), id),
        ("result".into(), result),
    ])
    .stringify()
}

pub fn make_error(id: JsonValue, code: i64, message: &str) -> String {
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
    .stringify()
}
