use trench_core::json::JsonValue;

pub fn list_tools_payload() -> JsonValue {
    JsonValue::Object(vec![("tools".into(), JsonValue::Array(Vec::new()))])
}
