mod protocol;
mod tools;

use std::io::{self, BufRead, Write};

use tools::SessionStore;

fn main() {
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut reader = stdin.lock();
    let mut writer = stdout.lock();
    let mut store = SessionStore::new();
    let _ = run_stdio_loop(&mut reader, &mut writer, &mut store);
}

fn run_stdio_loop<R: BufRead, W: Write>(
    reader: &mut R,
    writer: &mut W,
    store: &mut SessionStore,
) -> io::Result<()> {
    let mut line = String::new();
    loop {
        line.clear();
        let n = reader.read_line(&mut line)?;
        if n == 0 {
            break;
        }
        if let Some(out) = protocol::handle_jsonrpc_line(&line, store) {
            writeln!(writer, "{out}")?;
            writer.flush()?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;
    use trench_core::ir::{DimensionKey, EvaluationReport, Severity, SpatialFault, TrenchVector};
    use trench_core::json::JsonValue;

    #[test]
    fn stdio_loop_handles_full_mcp_session_and_suppresses_notifications() {
        let before = EvaluationReport {
            target_source: "http://localhost:3000".to_string(),
            overall: 0.72,
            vector: TrenchVector {
                collision_free: 0.50,
                alignment: 0.85,
                rhythm_consistency: 0.90,
                visual_hierarchy: 0.95,
                density_balance: 0.92,
                legibility_affordance: 0.94,
                responsive_stability: 1.0,
            },
            faults: vec![SpatialFault {
                dim: DimensionKey::CollisionFree,
                viewport: "1280x800".to_string(),
                severity: Severity::Error,
                targets: vec!["#submit-btn".to_string()],
                metric: "overlap_area_px2".to_string(),
                actual: 640.0,
                expected: 0.0,
                hint: "ボタン重なりを解消してください。".to_string(),
            }],
        };

        let after = EvaluationReport {
            target_source: "http://localhost:3000".to_string(),
            overall: 0.96,
            vector: TrenchVector::perfect(),
            faults: Vec::new(),
        };

        let eval_call = JsonValue::Object(vec![
            ("jsonrpc".into(), JsonValue::Str("2.0".into())),
            ("id".into(), JsonValue::Number(3.0)),
            ("method".into(), JsonValue::Str("tools/call".into())),
            (
                "params".into(),
                JsonValue::Object(vec![
                    ("name".into(), JsonValue::Str("trench_evaluate".into())),
                    (
                        "arguments".into(),
                        JsonValue::Object(vec![(
                            "report_json".into(),
                            JsonValue::Str(before.to_json()),
                        )]),
                    ),
                ]),
            ),
        ])
        .stringify();

        let diff_call = JsonValue::Object(vec![
            ("jsonrpc".into(), JsonValue::Str("2.0".into())),
            ("id".into(), JsonValue::Number(4.0)),
            ("method".into(), JsonValue::Str("tools/call".into())),
            (
                "params".into(),
                JsonValue::Object(vec![
                    ("name".into(), JsonValue::Str("trench_diff".into())),
                    (
                        "arguments".into(),
                        JsonValue::Object(vec![(
                            "after_report_json".into(),
                            JsonValue::Str(after.to_json()),
                        )]),
                    ),
                ]),
            ),
        ])
        .stringify();

        let input_stream = [
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05"}}"#,
            r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
            r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#,
            eval_call.as_str(),
            diff_call.as_str(),
        ]
        .join("\n")
            + "\n";

        let mut reader = Cursor::new(input_stream.into_bytes());
        let mut output_buf: Vec<u8> = Vec::new();
        let mut store = SessionStore::new();

        run_stdio_loop(&mut reader, &mut output_buf, &mut store).expect("stdio loop");

        let out_str = String::from_utf8(output_buf).expect("utf8 output");
        let lines: Vec<&str> = out_str.lines().collect();
        // notifications/initialized は出力を生成しないため 5 入力に対して 4 行の応答となる
        assert_eq!(lines.len(), 4);

        let r1 = JsonValue::parse(lines[0]).expect("r1");
        assert_eq!(r1.get("id").and_then(JsonValue::as_i64), Some(1));

        let r2 = JsonValue::parse(lines[1]).expect("r2");
        assert_eq!(r2.get("id").and_then(JsonValue::as_i64), Some(2));

        let r3 = JsonValue::parse(lines[2]).expect("r3");
        assert_eq!(r3.get("id").and_then(JsonValue::as_i64), Some(3));

        let r4 = JsonValue::parse(lines[3]).expect("r4");
        assert_eq!(r4.get("id").and_then(JsonValue::as_i64), Some(4));
        let diff_text = r4
            .get("result")
            .and_then(|res| res.get("content"))
            .and_then(JsonValue::as_array)
            .and_then(|arr| arr.first())
            .and_then(|c| c.get("text"))
            .and_then(JsonValue::as_str)
            .expect("diff text");
        let diff_payload = JsonValue::parse(diff_text).expect("diff payload");
        assert_eq!(
            diff_payload.get("status").and_then(JsonValue::as_str),
            Some("improved")
        );
        assert_eq!(
            diff_payload
                .get("before_snapshot_id")
                .and_then(JsonValue::as_str),
            Some("snap-1")
        );
    }

    #[test]
    fn stdio_loop_recovers_after_parse_error_and_serves_subsequent_requests() {
        let input = "not-json\n{\"jsonrpc\":\"2.0\",\"id\":99,\"method\":\"ping\"}\n";
        let mut reader = Cursor::new(input.as_bytes());
        let mut output_buf: Vec<u8> = Vec::new();
        let mut store = SessionStore::new();

        run_stdio_loop(&mut reader, &mut output_buf, &mut store).expect("stdio loop");

        let out_str = String::from_utf8(output_buf).expect("utf8");
        let lines: Vec<&str> = out_str.lines().collect();
        assert_eq!(lines.len(), 2);

        let err_resp = JsonValue::parse(lines[0]).expect("err json");
        assert_eq!(
            err_resp
                .get("error")
                .and_then(|e| e.get("code"))
                .and_then(JsonValue::as_i64),
            Some(-32700)
        );

        let ok_resp = JsonValue::parse(lines[1]).expect("ok json");
        assert_eq!(ok_resp.get("id").and_then(JsonValue::as_i64), Some(99));
    }
}
