use std::collections::HashMap;

use trench_core::config::{TrenchConfig, ViewportSpec};
use trench_core::ir::{round2, DimensionKey, EvaluationReport, Severity, SpatialFault};
use trench_core::json::JsonValue;

pub const INVALID_PARAMS_CODE: i64 = -32602;

#[derive(Debug, Clone)]
pub struct StoredSnapshot {
    pub snapshot_id: String,
    pub report: EvaluationReport,
}

#[derive(Debug, Default)]
pub struct SessionStore {
    next_seq: u64,
    snapshots: HashMap<String, StoredSnapshot>,
    latest_by_target: HashMap<String, String>,
    last_snapshot_id: Option<String>,
}

impl SessionStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn record_snapshot(&mut self, report: EvaluationReport) -> String {
        self.next_seq += 1;
        let snapshot_id = format!("snap-{}", self.next_seq);
        let target_key = normalize_target_key(&report.target_source);

        let entry = StoredSnapshot {
            snapshot_id: snapshot_id.clone(),
            report,
        };

        if !target_key.is_empty() {
            self.latest_by_target
                .insert(target_key, snapshot_id.clone());
        }
        self.last_snapshot_id = Some(snapshot_id.clone());
        self.snapshots.insert(snapshot_id.clone(), entry);
        snapshot_id
    }

    pub fn get_snapshot(&self, snapshot_id: &str) -> Option<&StoredSnapshot> {
        self.snapshots.get(snapshot_id.trim())
    }

    pub fn latest_for_target(&self, target: &str) -> Option<&StoredSnapshot> {
        let key = normalize_target_key(target);
        if key.is_empty() {
            return None;
        }
        let id = self.latest_by_target.get(&key)?;
        self.snapshots.get(id)
    }

    pub fn latest_snapshot(&self) -> Option<&StoredSnapshot> {
        let id = self.last_snapshot_id.as_deref()?;
        self.snapshots.get(id)
    }
}

pub fn list_tools_payload() -> JsonValue {
    JsonValue::Object(vec![(
        "tools".into(),
        JsonValue::Array(vec![
            evaluate_tool_schema(),
            diff_tool_schema(),
            catalog_tool_schema(),
            compose_tool_schema(),
        ]),
    )])
}

pub fn dispatch_tool_call(
    params: Option<&JsonValue>,
    store: &mut SessionStore,
) -> Result<JsonValue, (i64, String)> {
    let Some(params_obj) = params else {
        return Err((
            INVALID_PARAMS_CODE,
            "tools/call requires a 'params' object".to_string(),
        ));
    };
    if params_obj.as_object().is_none() {
        return Err((
            INVALID_PARAMS_CODE,
            "tools/call 'params' must be a JSON object".to_string(),
        ));
    }

    let Some(tool_name) = params_obj.get("name").and_then(JsonValue::as_str) else {
        return Err((
            INVALID_PARAMS_CODE,
            "tools/call requires string parameter 'name'".to_string(),
        ));
    };

    let empty_args = JsonValue::Object(Vec::new());
    let args = match params_obj.get("arguments") {
        None | Some(JsonValue::Null) => &empty_args,
        Some(v) if v.as_object().is_some() => v,
        Some(_) => {
            return Err((
                INVALID_PARAMS_CODE,
                "tools/call 'arguments' must be a JSON object".to_string(),
            ));
        }
    };

    match tool_name {
        "trench_evaluate" => Ok(handle_trench_evaluate(args, store)),
        "trench_diff" => Ok(handle_trench_diff(args, store)),
        "trench_catalog" => Ok(handle_trench_catalog(args)),
        "trench_compose" => Ok(handle_trench_compose(args, store)),
        other => Err((
            INVALID_PARAMS_CODE,
            format!(
                "unknown tool '{other}' (expected 'trench_evaluate', 'trench_diff', 'trench_catalog', or 'trench_compose')"
            ),
        )),
    }
}

fn handle_trench_catalog(args: &JsonValue) -> JsonValue {
    let tag_filter = match args.get("tag") {
        None | Some(JsonValue::Null) => None,
        Some(JsonValue::Str(s)) => Some(s.as_str()),
        Some(_) => return make_tool_result_error("parameter 'tag' must be a string"),
    };
    let catalog = trench_core::compose::catalog_to_json_value(tag_filter);
    make_tool_result_ok(&catalog)
}

fn handle_trench_compose(args: &JsonValue, store: &mut SessionStore) -> JsonValue {
    let pack_override = match args.get("pack") {
        None | Some(JsonValue::Null) => None,
        Some(JsonValue::Str(s)) if !s.trim().is_empty() => Some(s.trim().to_string()),
        Some(JsonValue::Str(_)) => None,
        Some(_) => return make_tool_result_error("parameter 'pack' must be a string"),
    };
    let tag_override = match args.get("tag") {
        None | Some(JsonValue::Null) => None,
        Some(JsonValue::Str(s)) if !s.trim().is_empty() => Some(s.trim().to_string()),
        Some(JsonValue::Str(_)) => None,
        Some(_) => return make_tool_result_error("parameter 'tag' must be a string"),
    };

    let out_path = match args.get("out_path") {
        None | Some(JsonValue::Null) => None,
        Some(JsonValue::Str(s)) if !s.trim().is_empty() => Some(s.trim()),
        Some(JsonValue::Str(_)) => None,
        Some(_) => return make_tool_result_error("parameter 'out_path' must be a string"),
    };

    let include_html = match args.get("include_html") {
        None | Some(JsonValue::Null) => out_path.is_none(),
        Some(JsonValue::Bool(b)) => *b,
        Some(_) => return make_tool_result_error("parameter 'include_html' must be a boolean"),
    };

    let verify = match args.get("verify") {
        None | Some(JsonValue::Null) => false,
        Some(JsonValue::Bool(b)) => *b,
        Some(_) => return make_tool_result_error("parameter 'verify' must be a boolean"),
    };

    let verify_cfg = if verify {
        match build_config_from_args(args) {
            Ok(c) => Some(c),
            Err(msg) => return make_tool_result_error(&msg),
        }
    } else {
        None
    };

    let compose_opts = trench_core::compose::ComposeOptions {
        pack_override,
        tag_override,
    };

    let composed = if let Some(spec_val) = args.get("spec") {
        match spec_val {
            JsonValue::Object(_) => {
                trench_core::compose::compose_from_json_value(spec_val, &compose_opts)
            }
            JsonValue::Str(raw) => trench_core::compose::compose_from_json_str(raw, &compose_opts),
            _ => {
                return make_tool_result_error(
                    "parameter 'spec' must be a JSON object or JSON string",
                );
            }
        }
    } else if let Some(spec_path) = args
        .get("spec_path")
        .and_then(JsonValue::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        match std::fs::read_to_string(spec_path) {
            Ok(raw) => trench_core::compose::compose_from_json_str(&raw, &compose_opts),
            Err(e) => {
                return make_tool_result_error(&format!(
                    "failed to read spec_path '{spec_path}': {e}"
                ));
            }
        }
    } else {
        return make_tool_result_error(
            "trench_compose requires 'spec' (object or JSON string) or 'spec_path'",
        );
    };

    let doc = match composed {
        Ok(d) => d,
        Err(msg) => return make_tool_result_error(&msg),
    };

    if let Some(path_str) = out_path {
        let p = std::path::Path::new(path_str);
        if let Some(parent) = p.parent() {
            if !parent.as_os_str().is_empty() {
                if let Err(e) = std::fs::create_dir_all(parent) {
                    return make_tool_result_error(&format!(
                        "failed to create parent directory for '{path_str}': {e}"
                    ));
                }
            }
        }
        if let Err(e) = std::fs::write(p, &doc.html) {
            return make_tool_result_error(&format!("failed to write '{path_str}': {e}"));
        }
    }

    let Some(cfg) = verify_cfg else {
        let payload = doc.to_json_value(include_html, out_path);
        return make_tool_result_ok(&payload);
    };

    let mut eval_cfg = cfg.clone();
    eval_cfg.max_faults = usize::MAX;

    let target_for_eval = match out_path {
        Some(p) => p.to_string(),
        None => trench_core::capture::loader::inline_html_to_data_url(&doc.html),
    };

    let mut report = match trench_core::evaluate_target(&target_for_eval, &eval_cfg) {
        Ok(mut rep) => {
            rep.target_source = out_path
                .map(ToOwned::to_owned)
                .unwrap_or_else(|| format!("compose:{}", doc.pack.id));
            rep
        }
        Err(msg) => return make_tool_result_error(&msg),
    };

    sort_faults_by_priority(&mut report.faults);
    let total_faults = report.faults.len();
    let error_count = report
        .faults
        .iter()
        .filter(|f| f.severity == Severity::Error)
        .count();
    let passed = report.overall + 1e-9 >= cfg.min_overall_score && error_count == 0;
    let snapshot_id = store.record_snapshot(report.clone());

    let top_faults: Vec<JsonValue> = report
        .faults
        .iter()
        .take(cfg.max_faults)
        .map(SpatialFault::to_json_value)
        .collect();

    let mut fields = doc
        .to_json_value(include_html, out_path)
        .as_object()
        .map(|s| s.to_vec())
        .unwrap_or_default();
    fields.push(("snapshot_id".into(), JsonValue::Str(snapshot_id)));
    fields.push(("passed".into(), JsonValue::Bool(passed)));
    fields.push(("overall".into(), JsonValue::Number(round2(report.overall))));
    fields.push((
        "min_score".into(),
        JsonValue::Number(round2(cfg.min_overall_score)),
    ));
    fields.push(("vector".into(), report.vector.to_json_value()));
    fields.push((
        "total_faults".into(),
        JsonValue::Number(total_faults as f64),
    ));
    fields.push(("error_count".into(), JsonValue::Number(error_count as f64)));
    fields.push(("faults".into(), JsonValue::Array(top_faults)));

    make_tool_result_ok(&JsonValue::Object(fields))
}

fn handle_trench_evaluate(args: &JsonValue, store: &mut SessionStore) -> JsonValue {
    let cfg = match build_config_from_args(args) {
        Ok(c) => c,
        Err(msg) => return make_tool_result_error(&msg),
    };

    let explicit_target = args
        .get("target")
        .and_then(JsonValue::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let mut report = if let Some(inline_val) = args.get("report_json") {
        match parse_inline_report(inline_val, "report_json") {
            Ok(mut rep) => {
                if let Some(t) = explicit_target {
                    rep.target_source = t.to_string();
                }
                rep
            }
            Err(msg) => return make_tool_result_error(&msg),
        }
    } else if let Some(target_str) = explicit_target {
        match evaluate_or_read_target(target_str, &cfg) {
            Ok(rep) => rep,
            Err(msg) => return make_tool_result_error(&msg),
        }
    } else {
        return make_tool_result_error(
            "trench_evaluate requires 'target' (URL or file path) or 'report_json'",
        );
    };

    sort_faults_by_priority(&mut report.faults);
    let total_faults = report.faults.len();
    let error_count = report
        .faults
        .iter()
        .filter(|f| f.severity == Severity::Error)
        .count();
    let passed = report.overall + 1e-9 >= cfg.min_overall_score && error_count == 0;

    let full_report_for_store = report.clone();
    let snapshot_id = store.record_snapshot(full_report_for_store);

    let top_faults: Vec<JsonValue> = report
        .faults
        .iter()
        .take(cfg.max_faults)
        .map(SpatialFault::to_json_value)
        .collect();

    let payload = JsonValue::Object(vec![
        ("snapshot_id".into(), JsonValue::Str(snapshot_id)),
        ("target".into(), JsonValue::Str(report.target_source)),
        ("passed".into(), JsonValue::Bool(passed)),
        ("overall".into(), JsonValue::Number(round2(report.overall))),
        (
            "min_score".into(),
            JsonValue::Number(round2(cfg.min_overall_score)),
        ),
        ("vector".into(), report.vector.to_json_value()),
        (
            "total_faults".into(),
            JsonValue::Number(total_faults as f64),
        ),
        ("error_count".into(), JsonValue::Number(error_count as f64)),
        ("faults".into(), JsonValue::Array(top_faults)),
    ]);

    make_tool_result_ok(&payload)
}

fn handle_trench_diff(args: &JsonValue, store: &mut SessionStore) -> JsonValue {
    let cfg = match build_config_from_args(args) {
        Ok(c) => c,
        Err(msg) => return make_tool_result_error(&msg),
    };

    let explicit_target = args
        .get("target")
        .or_else(|| args.get("after_target"))
        .and_then(JsonValue::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let mut after_report = if let Some(inline_after) = args
        .get("after_report_json")
        .or_else(|| args.get("report_json"))
    {
        match parse_inline_report(inline_after, "after_report_json") {
            Ok(mut rep) => {
                if let Some(t) = explicit_target {
                    rep.target_source = t.to_string();
                }
                rep
            }
            Err(msg) => return make_tool_result_error(&msg),
        }
    } else if let Some(target_str) = explicit_target {
        match evaluate_or_read_target(target_str, &cfg) {
            Ok(rep) => rep,
            Err(msg) => return make_tool_result_error(&msg),
        }
    } else {
        return make_tool_result_error(
            "trench_diff requires 'target' (or 'after_target') or 'after_report_json'",
        );
    };

    sort_faults_by_priority(&mut after_report.faults);

    // after_report を記録する前にベースラインを解決し、自己比較を防止
    let (before_label, before_report) =
        match resolve_baseline(args, explicit_target, &after_report.target_source, store) {
            Ok(pair) => pair,
            Err(msg) => return make_tool_result_error(&msg),
        };

    let after_snapshot_id = store.record_snapshot(after_report.clone());
    let diff = trench_core::metrics::aggregate::diff_reports(&before_report, &after_report);

    let status = if diff.has_regression {
        "regressed"
    } else if diff.overall_delta > 1e-6 || !diff.resolved_faults.is_empty() {
        "improved"
    } else {
        "unchanged"
    };

    let dim_deltas_obj: Vec<(String, JsonValue)> = DimensionKey::all()
        .into_iter()
        .map(|dim| {
            let raw = diff
                .dimension_deltas
                .iter()
                .find(|(k, _)| *k == dim)
                .map(|(_, d)| *d)
                .unwrap_or_else(|| after_report.vector.get(dim) - before_report.vector.get(dim));
            (
                dim.as_str().to_string(),
                JsonValue::Number(round_signed2(raw)),
            )
        })
        .collect();

    let mut sorted_resolved = diff.resolved_faults.clone();
    sort_faults_by_priority(&mut sorted_resolved);
    let resolved_compact: Vec<JsonValue> = sorted_resolved
        .iter()
        .take(cfg.max_faults)
        .map(compact_resolved_fault_json)
        .collect();

    let mut sorted_new = diff.new_faults.clone();
    sort_faults_by_priority(&mut sorted_new);
    let new_fps: Vec<String> = sorted_new.iter().map(SpatialFault::fingerprint).collect();
    let new_faults_json: Vec<JsonValue> = sorted_new
        .iter()
        .take(cfg.max_faults)
        .map(SpatialFault::to_json_value)
        .collect();

    let remaining_budget = cfg.max_faults.saturating_sub(new_faults_json.len());
    let remaining_faults_json: Vec<JsonValue> = after_report
        .faults
        .iter()
        .filter(|f| !new_fps.contains(&f.fingerprint()))
        .take(remaining_budget)
        .map(SpatialFault::to_json_value)
        .collect();

    let payload = JsonValue::Object(vec![
        ("before_snapshot_id".into(), JsonValue::Str(before_label)),
        (
            "after_snapshot_id".into(),
            JsonValue::Str(after_snapshot_id),
        ),
        ("target".into(), JsonValue::Str(after_report.target_source)),
        ("status".into(), JsonValue::Str(status.to_string())),
        (
            "has_regression".into(),
            JsonValue::Bool(diff.has_regression),
        ),
        (
            "overall_before".into(),
            JsonValue::Number(round2(before_report.overall)),
        ),
        (
            "overall_after".into(),
            JsonValue::Number(round2(after_report.overall)),
        ),
        (
            "overall_delta".into(),
            JsonValue::Number(round_signed2(diff.overall_delta)),
        ),
        ("vector_after".into(), after_report.vector.to_json_value()),
        ("dimension_deltas".into(), JsonValue::Object(dim_deltas_obj)),
        (
            "resolved_count".into(),
            JsonValue::Number(diff.resolved_faults.len() as f64),
        ),
        (
            "new_count".into(),
            JsonValue::Number(diff.new_faults.len() as f64),
        ),
        (
            "remaining_fault_count".into(),
            JsonValue::Number(after_report.faults.len() as f64),
        ),
        ("resolved_faults".into(), JsonValue::Array(resolved_compact)),
        ("new_faults".into(), JsonValue::Array(new_faults_json)),
        (
            "remaining_faults".into(),
            JsonValue::Array(remaining_faults_json),
        ),
    ]);

    make_tool_result_ok(&payload)
}

fn resolve_baseline(
    args: &JsonValue,
    explicit_target: Option<&str>,
    inferred_target: &str,
    store: &SessionStore,
) -> Result<(String, EvaluationReport), String> {
    if let Some(snap_id) = args
        .get("before_snapshot_id")
        .and_then(JsonValue::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let stored = store.get_snapshot(snap_id).ok_or_else(|| {
            format!("baseline snapshot '{snap_id}' not found in current MCP session")
        })?;
        return Ok((stored.snapshot_id.clone(), stored.report.clone()));
    }

    if let Some(inline_before) = args.get("before_report_json") {
        let rep = parse_inline_report(inline_before, "before_report_json")?;
        return Ok(("inline".to_string(), rep));
    }

    if let Some(before_path) = args
        .get("before_path")
        .and_then(JsonValue::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let raw = std::fs::read_to_string(before_path)
            .map_err(|e| format!("failed to read before_path '{before_path}': {e}"))?;
        let rep = EvaluationReport::from_json(&raw)
            .map_err(|e| format!("invalid JSON in before_path '{before_path}': {e}"))?;
        return Ok((before_path.to_string(), rep));
    }

    if let Some(t) = explicit_target {
        if let Some(stored) = store.latest_for_target(t) {
            return Ok((stored.snapshot_id.clone(), stored.report.clone()));
        }
    }

    if let Some(stored) = store.latest_for_target(inferred_target) {
        return Ok((stored.snapshot_id.clone(), stored.report.clone()));
    }

    if let Some(stored) = store.latest_snapshot() {
        return Ok((stored.snapshot_id.clone(), stored.report.clone()));
    }

    Err(
        "no baseline snapshot found in session: call 'trench_evaluate' first or supply 'before_snapshot_id' / 'before_report_json'"
            .to_string(),
    )
}

fn build_config_from_args(args: &JsonValue) -> Result<TrenchConfig, String> {
    let mut cfg = TrenchConfig::default();

    if let Some(ms_val) = args.get("min_score") {
        if !matches!(ms_val, JsonValue::Null) {
            let ms = ms_val
                .as_f64()
                .ok_or("parameter 'min_score' must be a number in [0.0, 1.0]")?;
            if !ms.is_finite() || !(0.0..=1.0).contains(&ms) {
                return Err("parameter 'min_score' must be within [0.0, 1.0]".to_string());
            }
            cfg.min_overall_score = ms;
        }
    }

    if let Some(mf_val) = args.get("max_faults") {
        if !matches!(mf_val, JsonValue::Null) {
            let mf = mf_val
                .as_f64()
                .ok_or("parameter 'max_faults' must be a non-negative integer")?;
            if !mf.is_finite() || mf < 0.0 || mf.fract() != 0.0 {
                return Err("parameter 'max_faults' must be a non-negative integer".to_string());
            }
            cfg.max_faults = mf as usize;
        }
    }

    if let Some(grid_val) = args.get("base_grid_px").or_else(|| args.get("grid")) {
        if !matches!(grid_val, JsonValue::Null) {
            let g = grid_val
                .as_f64()
                .ok_or("parameter 'base_grid_px' must be a positive number")?;
            if !g.is_finite() || g <= 0.0 {
                return Err("parameter 'base_grid_px' must be > 0.0".to_string());
            }
            cfg.base_grid_px = g;
        }
    }

    if let Some(vp_val) = args.get("viewports") {
        if !matches!(vp_val, JsonValue::Null) {
            cfg.viewports = parse_viewports_value(vp_val)?;
        }
    }

    Ok(cfg)
}

fn parse_viewports_value(val: &JsonValue) -> Result<Vec<ViewportSpec>, String> {
    let items: Vec<String> = match val {
        JsonValue::Str(s) => s
            .split(',')
            .map(|p| p.trim().to_string())
            .filter(|p| !p.is_empty())
            .collect(),
        JsonValue::Array(arr) => {
            let mut out = Vec::with_capacity(arr.len());
            for elem in arr {
                let s = elem
                    .as_str()
                    .ok_or("each item in 'viewports' array must be a string")?
                    .trim();
                if !s.is_empty() {
                    out.push(s.to_string());
                }
            }
            out
        }
        _ => return Err("parameter 'viewports' must be a string or array of strings".to_string()),
    };

    if items.is_empty() {
        return Err("parameter 'viewports' cannot be empty".to_string());
    }

    let mut specs = Vec::with_capacity(items.len());
    for item in items {
        specs.push(parse_single_viewport(&item)?);
    }
    Ok(specs)
}

fn parse_single_viewport(item: &str) -> Result<ViewportSpec, String> {
    match item.to_ascii_lowercase().as_str() {
        "desktop" => return Ok(ViewportSpec::new("desktop", 1280, 800)),
        "tablet" => return Ok(ViewportSpec::new("tablet", 768, 1024)),
        "mobile" => return Ok(ViewportSpec::new("mobile", 390, 844)),
        _ => {}
    }

    let (custom_name, dims) = match item.split_once(':') {
        Some((n, d)) => (Some(n.trim()), d.trim()),
        None => (None, item.trim()),
    };
    let lower = dims.to_ascii_lowercase();
    let Some((w_str, h_str)) = lower.split_once('x') else {
        return Err(format!(
            "invalid viewport '{item}': expected WIDTHxHEIGHT or preset ('desktop', 'tablet', 'mobile')"
        ));
    };
    let w = w_str
        .trim()
        .parse::<u32>()
        .map_err(|_| format!("invalid viewport width in '{item}'"))?;
    let h = h_str
        .trim()
        .parse::<u32>()
        .map_err(|_| format!("invalid viewport height in '{item}'"))?;
    if w == 0 || h == 0 {
        return Err(format!("invalid viewport '{item}': dimensions must be > 0"));
    }

    let name = match custom_name {
        Some(n) if !n.is_empty() => n.to_string(),
        Some(_) => return Err(format!("invalid viewport '{item}': empty custom name")),
        None => match (w, h) {
            (1280, 800) => "desktop".to_string(),
            (768, 1024) => "tablet".to_string(),
            (390, 844) => "mobile".to_string(),
            _ => format!("{w}x{h}"),
        },
    };

    Ok(ViewportSpec::new(name, w, h))
}

fn parse_inline_report(val: &JsonValue, field_name: &str) -> Result<EvaluationReport, String> {
    match val {
        JsonValue::Str(raw) => {
            EvaluationReport::from_json(raw).map_err(|e| format!("invalid {field_name}: {e}"))
        }
        JsonValue::Object(_) => EvaluationReport::from_json(&val.stringify())
            .map_err(|e| format!("invalid {field_name}: {e}")),
        _ => Err(format!(
            "parameter '{field_name}' must be a JSON string or EvaluationReport object"
        )),
    }
}

fn evaluate_or_read_target(target: &str, cfg: &TrenchConfig) -> Result<EvaluationReport, String> {
    let lower = target.to_ascii_lowercase();
    let is_url = lower.starts_with("http://")
        || lower.starts_with("https://")
        || lower.starts_with("file://")
        || lower.starts_with("data:");
    if !is_url && lower.ends_with(".json") {
        let raw = std::fs::read_to_string(target)
            .map_err(|e| format!("failed to read report JSON '{target}': {e}"))?;
        return EvaluationReport::from_json(&raw)
            .map_err(|e| format!("invalid report JSON in '{target}': {e}"));
    }
    trench_core::evaluate_target(target, cfg)
}

fn sort_faults_by_priority(faults: &mut [SpatialFault]) {
    faults.sort_by(|a, b| {
        a.severity
            .cmp(&b.severity)
            .then_with(|| b.actual.total_cmp(&a.actual))
            .then_with(|| a.viewport.cmp(&b.viewport))
            .then_with(|| a.metric.cmp(&b.metric))
    });
}

fn compact_resolved_fault_json(f: &SpatialFault) -> JsonValue {
    JsonValue::Object(vec![
        ("dim".into(), JsonValue::Str(f.dim.as_str().to_string())),
        ("viewport".into(), JsonValue::Str(f.viewport.clone())),
        (
            "severity".into(),
            JsonValue::Str(f.severity.as_str().to_string()),
        ),
        (
            "targets".into(),
            JsonValue::Array(f.targets.iter().cloned().map(JsonValue::Str).collect()),
        ),
        ("metric".into(), JsonValue::Str(f.metric.clone())),
        (
            "actual".into(),
            JsonValue::Number((f.actual * 100.0).round() / 100.0),
        ),
    ])
}

fn make_tool_result_ok(payload: &JsonValue) -> JsonValue {
    JsonValue::Object(vec![
        (
            "content".into(),
            JsonValue::Array(vec![JsonValue::Object(vec![
                ("type".into(), JsonValue::Str("text".into())),
                ("text".into(), JsonValue::Str(payload.stringify())),
            ])]),
        ),
        ("isError".into(), JsonValue::Bool(false)),
    ])
}

fn make_tool_result_error(message: &str) -> JsonValue {
    let err_payload =
        JsonValue::Object(vec![("error".into(), JsonValue::Str(message.to_string()))]);
    JsonValue::Object(vec![
        (
            "content".into(),
            JsonValue::Array(vec![JsonValue::Object(vec![
                ("type".into(), JsonValue::Str("text".into())),
                ("text".into(), JsonValue::Str(err_payload.stringify())),
            ])]),
        ),
        ("isError".into(), JsonValue::Bool(true)),
    ])
}

fn normalize_target_key(target: &str) -> String {
    let trimmed = target.trim();
    if trimmed.is_empty() || trimmed == "unknown" {
        return String::new();
    }
    trimmed.trim_end_matches('/').to_string()
}

fn round_signed2(v: f64) -> f64 {
    let rounded = (v * 100.0).round() / 100.0;
    if rounded.abs() < 1e-9 {
        0.0
    } else {
        rounded
    }
}

fn evaluate_tool_schema() -> JsonValue {
    JsonValue::Object(vec![
        ("name".into(), JsonValue::Str("trench_evaluate".into())),
        (
            "description".into(),
            JsonValue::Str(
                "Evaluate rendered Web UI spatial geometry across viewports and return the 7D Trench Vector, overall score, session snapshot_id, and top-priority SpatialFaults."
                    .into(),
            ),
        ),
        (
            "inputSchema".into(),
            JsonValue::Object(vec![
                ("type".into(), JsonValue::Str("object".into())),
                (
                    "properties".into(),
                    JsonValue::Object(vec![
                        (
                            "target".into(),
                            prop_schema(
                                "string",
                                "Target URL (e.g. http://localhost:3000), HTML path, or saved report .json path.",
                            ),
                        ),
                        (
                            "report_json".into(),
                            prop_schema(
                                "string",
                                "Optional precomputed EvaluationReport JSON string for offline evaluation and deterministic testing.",
                            ),
                        ),
                        (
                            "min_score".into(),
                            prop_schema(
                                "number",
                                "Minimum overall quality gate score in [0.0, 1.0] (default: 0.85).",
                            ),
                        ),
                        (
                            "max_faults".into(),
                            prop_schema(
                                "integer",
                                "Maximum number of top SpatialFault diagnostics to return (default: 10).",
                            ),
                        ),
                        (
                            "base_grid_px".into(),
                            prop_schema(
                                "number",
                                "Base spatial rhythm grid unit in pixels (default: 4.0).",
                            ),
                        ),
                        (
                            "viewports".into(),
                            JsonValue::Object(vec![
                                ("type".into(), JsonValue::Str("array".into())),
                                (
                                    "items".into(),
                                    JsonValue::Object(vec![(
                                        "type".into(),
                                        JsonValue::Str("string".into()),
                                    )]),
                                ),
                                (
                                    "description".into(),
                                    JsonValue::Str(
                                        "Optional viewport list (e.g. [\"1280x800\", \"768x1024\", \"390x844\"]).".into(),
                                    ),
                                ),
                            ]),
                        ),
                    ]),
                ),
                ("additionalProperties".into(), JsonValue::Bool(false)),
            ]),
        ),
    ])
}

fn diff_tool_schema() -> JsonValue {
    JsonValue::Object(vec![
        ("name".into(), JsonValue::Str("trench_diff".into())),
        (
            "description".into(),
            JsonValue::Str(
                "Compare current Web UI spatial geometry against a prior session snapshot_id (or baseline JSON) to verify 7D score improvements, resolved SpatialFaults, and zero regressions."
                    .into(),
            ),
        ),
        (
            "inputSchema".into(),
            JsonValue::Object(vec![
                ("type".into(), JsonValue::Str("object".into())),
                (
                    "properties".into(),
                    JsonValue::Object(vec![
                        (
                            "target".into(),
                            prop_schema(
                                "string",
                                "Updated target URL, HTML path, or report .json path to evaluate and compare against baseline.",
                            ),
                        ),
                        (
                            "after_target".into(),
                            prop_schema(
                                "string",
                                "Optional alias for 'target' specifying the updated target.",
                            ),
                        ),
                        (
                            "before_snapshot_id".into(),
                            prop_schema(
                                "string",
                                "Optional baseline snapshot_id (e.g. 'snap-1'); defaults to the latest snapshot for the target in this session.",
                            ),
                        ),
                        (
                            "before_report_json".into(),
                            prop_schema(
                                "string",
                                "Optional offline baseline EvaluationReport JSON string.",
                            ),
                        ),
                        (
                            "after_report_json".into(),
                            prop_schema(
                                "string",
                                "Optional offline updated EvaluationReport JSON string.",
                            ),
                        ),
                        (
                            "before_path".into(),
                            prop_schema(
                                "string",
                                "Optional file path to a saved baseline EvaluationReport JSON.",
                            ),
                        ),
                        (
                            "max_faults".into(),
                            prop_schema(
                                "integer",
                                "Maximum faults to include in diff diagnostics (default: 10).",
                            ),
                        ),
                        (
                            "base_grid_px".into(),
                            prop_schema(
                                "number",
                                "Optional base grid unit in pixels when evaluating a live target.",
                            ),
                        ),
                        (
                            "viewports".into(),
                            JsonValue::Object(vec![
                                ("type".into(), JsonValue::Str("array".into())),
                                (
                                    "items".into(),
                                    JsonValue::Object(vec![(
                                        "type".into(),
                                        JsonValue::Str("string".into()),
                                    )]),
                                ),
                                (
                                    "description".into(),
                                    JsonValue::Str(
                                        "Optional viewport list when evaluating a live target.".into(),
                                    ),
                                ),
                            ]),
                        ),
                    ]),
                ),
                ("additionalProperties".into(), JsonValue::Bool(false)),
            ]),
        ),
    ])
}

fn catalog_tool_schema() -> JsonValue {
    JsonValue::Object(vec![
        ("name".into(), JsonValue::Str("trench_catalog".into())),
        (
            "description".into(),
            JsonValue::Str(
                "Query MIT-calibrated designer style packs (by UX tag such as pop, seamless, editorial, dense-ops, civic-jp) and zero-prose regulated UI components with their required typed slots."
                    .into(),
            ),
        ),
        (
            "inputSchema".into(),
            JsonValue::Object(vec![
                ("type".into(), JsonValue::Str("object".into())),
                (
                    "properties".into(),
                    JsonValue::Object(vec![(
                        "tag".into(),
                        prop_schema(
                            "string",
                            "Optional UX tag filter (e.g. 'pop', 'seamless', 'editorial', 'dense-ops', 'civic-jp', 'terminal-tui', 'retro-arcade').",
                        ),
                    )]),
                ),
                ("additionalProperties".into(), JsonValue::Bool(false)),
            ]),
        ),
    ])
}

fn compose_tool_schema() -> JsonValue {
    JsonValue::Object(vec![
        ("name".into(), JsonValue::Str("trench_compose".into())),
        (
            "description".into(),
            JsonValue::Str(
                "Deterministically compose zero-prose HTML/CSS from regulated component IDs and typed slot JSON (rejecting raw HTML/CSS injection and enforcing WCAG AA contrast, 4px rhythm, CSS subgrid alignment, and >=44px hit targets), with optional Headless Chromium 7D verification."
                    .into(),
            ),
        ),
        (
            "inputSchema".into(),
            JsonValue::Object(vec![
                ("type".into(), JsonValue::Str("object".into())),
                (
                    "properties".into(),
                    JsonValue::Object(vec![
                        (
                            "spec".into(),
                            JsonValue::Object(vec![
                                (
                                    "description".into(),
                                    JsonValue::Str(
                                        "Compose specification object (or JSON string) containing title, optional pack/tag/custom_pack, and sections: [{ component, slots }]."
                                            .into(),
                                    ),
                                ),
                            ]),
                        ),
                        (
                            "spec_path".into(),
                            prop_schema(
                                "string",
                                "Optional path to a compose spec .json file on disk.",
                            ),
                        ),
                        (
                            "pack".into(),
                            prop_schema(
                                "string",
                                "Optional style pack ID override (e.g. 'dads-civic-jp', 'neobrutal-pop', 'seamless-fluid', 'tufte-editorial').",
                            ),
                        ),
                        (
                            "tag".into(),
                            prop_schema(
                                "string",
                                "Optional UX tag override switching both style pack and layout skeleton archetype (e.g. 'pop', 'seamless', 'editorial', 'dense-ops').",
                            ),
                        ),
                        (
                            "out_path".into(),
                            prop_schema(
                                "string",
                                "Optional output path to write the composed .html document.",
                            ),
                        ),
                        (
                            "include_html".into(),
                            prop_schema(
                                "boolean",
                                "Whether to return the full HTML string in the tool response (defaults to true when out_path is omitted, false when out_path is set).",
                            ),
                        ),
                        (
                            "verify".into(),
                            prop_schema(
                                "boolean",
                                "If true, evaluate the composed HTML in Headless Chromium across viewports and record a session snapshot_id.",
                            ),
                        ),
                        (
                            "min_score".into(),
                            prop_schema(
                                "number",
                                "Minimum overall quality gate score in [0.0, 1.0] when verify is true (default: 0.85).",
                            ),
                        ),
                        (
                            "max_faults".into(),
                            prop_schema(
                                "integer",
                                "Maximum SpatialFault entries to emit when verify is true (default: 10).",
                            ),
                        ),
                        (
                            "base_grid_px".into(),
                            prop_schema(
                                "number",
                                "Base spatial grid unit in pixels when verify is true (default: 4.0).",
                            ),
                        ),
                        (
                            "viewports".into(),
                            JsonValue::Object(vec![
                                ("type".into(), JsonValue::Str("array".into())),
                                (
                                    "items".into(),
                                    JsonValue::Object(vec![(
                                        "type".into(),
                                        JsonValue::Str("string".into()),
                                    )]),
                                ),
                                (
                                    "description".into(),
                                    JsonValue::Str(
                                        "Optional viewport list when verify is true.".into(),
                                    ),
                                ),
                            ]),
                        ),
                    ]),
                ),
                ("additionalProperties".into(), JsonValue::Bool(false)),
            ]),
        ),
    ])
}

fn prop_schema(json_type: &str, description: &str) -> JsonValue {
    JsonValue::Object(vec![
        ("type".into(), JsonValue::Str(json_type.to_string())),
        (
            "description".into(),
            JsonValue::Str(description.to_string()),
        ),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;
    use trench_core::ir::TrenchVector;

    fn make_sample_report(
        target: &str,
        collision: f64,
        alignment: f64,
        faults: Vec<SpatialFault>,
    ) -> EvaluationReport {
        let overall = round2((collision + alignment + 5.0) / 7.0);
        EvaluationReport {
            target_source: target.to_string(),
            overall,
            vector: TrenchVector {
                collision_free: collision,
                alignment,
                rhythm_consistency: 1.0,
                visual_hierarchy: 1.0,
                density_balance: 1.0,
                legibility_affordance: 1.0,
                responsive_stability: 1.0,
            },
            faults,
        }
    }

    fn make_fault(
        dim: DimensionKey,
        severity: Severity,
        selector: &str,
        actual: f64,
    ) -> SpatialFault {
        SpatialFault {
            dim,
            viewport: "1280x800".to_string(),
            severity,
            targets: vec![selector.to_string()],
            metric: "overlap_area_px2".to_string(),
            actual,
            expected: 0.0,
            hint: "要素間の余白を確保してください。".to_string(),
        }
    }

    fn extract_tool_payload(tool_result: &JsonValue) -> (bool, JsonValue) {
        let is_err = tool_result
            .get("isError")
            .and_then(JsonValue::as_bool)
            .unwrap_or(false);
        let text = tool_result
            .get("content")
            .and_then(JsonValue::as_array)
            .and_then(|arr| arr.first())
            .and_then(|item| item.get("text"))
            .and_then(JsonValue::as_str)
            .expect("content[0].text string");
        (is_err, JsonValue::parse(text).expect("valid JSON in text"))
    }

    #[test]
    fn tools_list_exposes_evaluate_and_diff_json_schemas() {
        let payload = list_tools_payload();
        let tools = payload
            .get("tools")
            .and_then(JsonValue::as_array)
            .expect("tools array");
        assert_eq!(tools.len(), 4);
        assert_eq!(
            tools[0].get("name").and_then(JsonValue::as_str),
            Some("trench_evaluate")
        );
        assert_eq!(
            tools[1].get("name").and_then(JsonValue::as_str),
            Some("trench_diff")
        );
        assert_eq!(
            tools[2].get("name").and_then(JsonValue::as_str),
            Some("trench_catalog")
        );
        assert_eq!(
            tools[3].get("name").and_then(JsonValue::as_str),
            Some("trench_compose")
        );
        assert_eq!(
            tools[0]
                .get("inputSchema")
                .and_then(|s| s.get("type"))
                .and_then(JsonValue::as_str),
            Some("object")
        );
        assert!(tools[0]
            .get("inputSchema")
            .and_then(|s| s.get("properties"))
            .and_then(|p| p.get("target"))
            .is_some());
        assert!(tools[1]
            .get("inputSchema")
            .and_then(|s| s.get("properties"))
            .and_then(|p| p.get("before_snapshot_id"))
            .is_some());
    }

    #[test]
    fn evaluate_records_snapshot_sorts_top_k_faults_and_stays_token_compact() {
        let mut store = SessionStore::new();
        let faults = vec![
            make_fault(DimensionKey::Alignment, Severity::Warn, ".sub", 4.0),
            make_fault(
                DimensionKey::CollisionFree,
                Severity::Error,
                "#btn-a",
                960.0,
            ),
            make_fault(
                DimensionKey::CollisionFree,
                Severity::Error,
                "#btn-b",
                1800.0,
            ),
        ];
        let report = make_sample_report("http://localhost:3000", 0.62, 0.85, faults);

        let params = JsonValue::Object(vec![
            ("name".into(), JsonValue::Str("trench_evaluate".into())),
            (
                "arguments".into(),
                JsonValue::Object(vec![
                    (
                        "target".into(),
                        JsonValue::Str("http://localhost:3000".into()),
                    ),
                    ("report_json".into(), JsonValue::Str(report.to_json())),
                    ("max_faults".into(), JsonValue::Number(2.0)),
                ]),
            ),
        ]);

        let result = dispatch_tool_call(Some(&params), &mut store).expect("tool call ok");
        let serialized_len = result.stringify().len();
        assert!(
            serialized_len < 2400,
            "response should remain token-compact, got {serialized_len} bytes"
        );

        let (is_err, body) = extract_tool_payload(&result);
        assert!(!is_err);
        assert_eq!(
            body.get("snapshot_id").and_then(JsonValue::as_str),
            Some("snap-1")
        );
        assert_eq!(body.get("passed").and_then(JsonValue::as_bool), Some(false));
        assert_eq!(
            body.get("total_faults").and_then(JsonValue::as_usize),
            Some(3)
        );
        assert_eq!(
            body.get("error_count").and_then(JsonValue::as_usize),
            Some(2)
        );

        let returned_faults = body
            .get("faults")
            .and_then(JsonValue::as_array)
            .expect("faults array");
        assert_eq!(returned_faults.len(), 2);
        // Error かつ actual 最大の #btn-b (1800.0) が先頭に来ることを検証
        assert_eq!(
            returned_faults[0]
                .get("targets")
                .and_then(JsonValue::as_array)
                .and_then(|a| a.first())
                .and_then(JsonValue::as_str),
            Some("#btn-b")
        );
    }

    #[test]
    fn diff_auto_resolves_target_baseline_and_reports_improvement() {
        let mut store = SessionStore::new();
        let before = make_sample_report(
            "http://localhost:3000",
            0.55,
            0.80,
            vec![make_fault(
                DimensionKey::CollisionFree,
                Severity::Error,
                "#cta",
                1200.0,
            )],
        );
        let after = make_sample_report("http://localhost:3000", 1.0, 0.95, Vec::new());

        let eval_params = JsonValue::Object(vec![
            ("name".into(), JsonValue::Str("trench_evaluate".into())),
            (
                "arguments".into(),
                JsonValue::Object(vec![(
                    "report_json".into(),
                    JsonValue::Str(before.to_json()),
                )]),
            ),
        ]);
        let _ = dispatch_tool_call(Some(&eval_params), &mut store).expect("eval");

        // before_snapshot_id 省略時にターゲット別直近ベースライン (snap-1) を自動参照
        let diff_params = JsonValue::Object(vec![
            ("name".into(), JsonValue::Str("trench_diff".into())),
            (
                "arguments".into(),
                JsonValue::Object(vec![
                    (
                        "target".into(),
                        JsonValue::Str("http://localhost:3000".into()),
                    ),
                    ("after_report_json".into(), JsonValue::Str(after.to_json())),
                ]),
            ),
        ]);
        let diff_res = dispatch_tool_call(Some(&diff_params), &mut store).expect("diff");
        let (is_err, body) = extract_tool_payload(&diff_res);

        assert!(!is_err);
        assert_eq!(
            body.get("before_snapshot_id").and_then(JsonValue::as_str),
            Some("snap-1")
        );
        assert_eq!(
            body.get("after_snapshot_id").and_then(JsonValue::as_str),
            Some("snap-2")
        );
        assert_eq!(
            body.get("status").and_then(JsonValue::as_str),
            Some("improved")
        );
        assert_eq!(
            body.get("has_regression").and_then(JsonValue::as_bool),
            Some(false)
        );
        assert_eq!(
            body.get("resolved_count").and_then(JsonValue::as_usize),
            Some(1)
        );
        let cf_delta = body
            .get("dimension_deltas")
            .and_then(|d| d.get("collision_free"))
            .and_then(JsonValue::as_f64)
            .expect("collision_free delta");
        assert!((cf_delta - 0.45).abs() < 1e-6);
    }

    #[test]
    fn diff_supports_explicit_snapshot_id_and_detects_regression() {
        let mut store = SessionStore::new();
        let clean = make_sample_report("http://localhost:4000", 1.0, 1.0, Vec::new());
        let broken = make_sample_report(
            "http://localhost:4000",
            0.50,
            0.90,
            vec![make_fault(
                DimensionKey::CollisionFree,
                Severity::Error,
                "#hero-btn",
                840.0,
            )],
        );

        let eval_params = JsonValue::Object(vec![
            ("name".into(), JsonValue::Str("trench_evaluate".into())),
            (
                "arguments".into(),
                JsonValue::Object(vec![(
                    "report_json".into(),
                    JsonValue::Str(clean.to_json()),
                )]),
            ),
        ]);
        let _ = dispatch_tool_call(Some(&eval_params), &mut store).expect("eval");

        let diff_params = JsonValue::Object(vec![
            ("name".into(), JsonValue::Str("trench_diff".into())),
            (
                "arguments".into(),
                JsonValue::Object(vec![
                    ("before_snapshot_id".into(), JsonValue::Str("snap-1".into())),
                    ("after_report_json".into(), JsonValue::Str(broken.to_json())),
                ]),
            ),
        ]);
        let diff_res = dispatch_tool_call(Some(&diff_params), &mut store).expect("diff");
        let (is_err, body) = extract_tool_payload(&diff_res);

        assert!(!is_err);
        assert_eq!(
            body.get("status").and_then(JsonValue::as_str),
            Some("regressed")
        );
        assert_eq!(
            body.get("has_regression").and_then(JsonValue::as_bool),
            Some(true)
        );
        assert_eq!(body.get("new_count").and_then(JsonValue::as_usize), Some(1));
    }

    #[test]
    fn session_store_isolates_latest_baseline_per_target() {
        let mut store = SessionStore::new();
        let rep_a = make_sample_report("http://localhost:3000/login", 0.60, 0.80, Vec::new());
        let rep_b = make_sample_report("http://localhost:3000/dashboard", 0.95, 0.95, Vec::new());
        let rep_a_fixed = make_sample_report("http://localhost:3000/login", 0.98, 0.96, Vec::new());

        let id_a = store.record_snapshot(rep_a);
        let id_b = store.record_snapshot(rep_b);
        assert_eq!(id_a, "snap-1");
        assert_eq!(id_b, "snap-2");

        // 直近の記録は /dashboard (snap-2) だが、/login 指定での diff は snap-1 と比較される
        let diff_params = JsonValue::Object(vec![
            ("name".into(), JsonValue::Str("trench_diff".into())),
            (
                "arguments".into(),
                JsonValue::Object(vec![
                    (
                        "target".into(),
                        JsonValue::Str("http://localhost:3000/login/".into()),
                    ),
                    (
                        "after_report_json".into(),
                        JsonValue::Str(rep_a_fixed.to_json()),
                    ),
                ]),
            ),
        ]);
        let res = dispatch_tool_call(Some(&diff_params), &mut store).expect("diff");
        let (is_err, body) = extract_tool_payload(&res);
        assert!(!is_err);
        assert_eq!(
            body.get("before_snapshot_id").and_then(JsonValue::as_str),
            Some("snap-1")
        );
    }

    #[test]
    fn tool_execution_errors_return_is_error_true() {
        let mut store = SessionStore::new();

        // ベースライン未登録状態での diff
        let no_base = JsonValue::Object(vec![
            ("name".into(), JsonValue::Str("trench_diff".into())),
            (
                "arguments".into(),
                JsonValue::Object(vec![(
                    "after_report_json".into(),
                    JsonValue::Str(
                        make_sample_report("http://localhost:3000", 1.0, 1.0, Vec::new()).to_json(),
                    ),
                )]),
            ),
        ]);
        let res1 = dispatch_tool_call(Some(&no_base), &mut store).expect("tool response");
        let (is_err1, body1) = extract_tool_payload(&res1);
        assert!(is_err1);
        assert!(body1
            .get("error")
            .and_then(JsonValue::as_str)
            .unwrap_or("")
            .contains("no baseline snapshot"));

        // 引数不足の evaluate
        let empty_eval = JsonValue::Object(vec![
            ("name".into(), JsonValue::Str("trench_evaluate".into())),
            ("arguments".into(), JsonValue::Object(Vec::new())),
        ]);
        let res2 = dispatch_tool_call(Some(&empty_eval), &mut store).expect("tool response");
        let (is_err2, _) = extract_tool_payload(&res2);
        assert!(is_err2);
    }

    #[test]
    fn invalid_tool_name_or_malformed_params_returns_jsonrpc_32602() {
        let mut store = SessionStore::new();
        let unknown = JsonValue::Object(vec![(
            "name".into(),
            JsonValue::Str("nonexistent_tool".into()),
        )]);
        let err = dispatch_tool_call(Some(&unknown), &mut store).expect_err("expected -32602");
        assert_eq!(err.0, INVALID_PARAMS_CODE);

        let missing_name = JsonValue::Object(Vec::new());
        let err2 =
            dispatch_tool_call(Some(&missing_name), &mut store).expect_err("expected -32602");
        assert_eq!(err2.0, INVALID_PARAMS_CODE);
    }

    #[test]
    fn catalog_and_compose_mcp_tools_filter_tags_and_enforce_regulations() {
        let mut store = SessionStore::new();

        let cat_params = JsonValue::Object(vec![
            ("name".into(), JsonValue::Str("trench_catalog".into())),
            (
                "arguments".into(),
                JsonValue::Object(vec![("tag".into(), JsonValue::Str("pop".into()))]),
            ),
        ]);
        let cat_res = dispatch_tool_call(Some(&cat_params), &mut store).expect("catalog ok");
        let (cat_err, cat_body) = extract_tool_payload(&cat_res);
        assert!(!cat_err);
        assert!(
            cat_body
                .get("pack_count")
                .and_then(JsonValue::as_usize)
                .unwrap_or(0)
                >= 1
        );

        let spec_str = concat!(
            "{",
            "\"title\":\"MCP Composed Console\",",
            "\"sections\":[",
            "{\"component\":\"top_nav\",\"slots\":{\"brand\":\"Trench MCP\",\"cta\":\"Ship\"}},",
            "{\"component\":\"hero_header\",\"slots\":{\"title\":\"Zero-Prose Synthesis\"}}",
            "]}"
        );
        let spec_json = JsonValue::parse(spec_str).expect("parse spec");

        let comp_params = JsonValue::Object(vec![
            ("name".into(), JsonValue::Str("trench_compose".into())),
            (
                "arguments".into(),
                JsonValue::Object(vec![
                    ("spec".into(), spec_json),
                    ("tag".into(), JsonValue::Str("editorial".into())),
                ]),
            ),
        ]);
        let comp_res = dispatch_tool_call(Some(&comp_params), &mut store).expect("compose ok");
        let (comp_err, comp_body) = extract_tool_payload(&comp_res);
        assert!(!comp_err);
        assert_eq!(
            comp_body.get("pack_id").and_then(JsonValue::as_str),
            Some("tufte-editorial")
        );
        assert_eq!(
            comp_body.get("archetype").and_then(JsonValue::as_str),
            Some("editorial-ruled")
        );
        assert!(comp_body
            .get("html")
            .and_then(JsonValue::as_str)
            .unwrap_or("")
            .contains("<!DOCTYPE html>"));

        let preserve_file =
            std::env::temp_dir().join(format!("trench-mcp-preserve-{}.html", std::process::id()));
        std::fs::write(&preserve_file, "<html>KEEP</html>").expect("seed preserve_file");
        let bad_verify_params = JsonValue::Object(vec![
            ("name".into(), JsonValue::Str("trench_compose".into())),
            (
                "arguments".into(),
                JsonValue::Object(vec![
                    (
                        "spec".into(),
                        JsonValue::parse(spec_str).expect("parse spec again"),
                    ),
                    (
                        "out_path".into(),
                        JsonValue::Str(preserve_file.to_string_lossy().to_string()),
                    ),
                    ("verify".into(), JsonValue::Bool(true)),
                    ("min_score".into(), JsonValue::Number(1.5)),
                ]),
            ),
        ]);
        let bad_res =
            dispatch_tool_call(Some(&bad_verify_params), &mut store).expect("tool err payload");
        let (is_bad_err, _) = extract_tool_payload(&bad_res);
        assert!(is_bad_err);
        assert_eq!(
            std::fs::read_to_string(&preserve_file).expect("read preserve_file"),
            "<html>KEEP</html>"
        );
        let _ = std::fs::remove_file(&preserve_file);

        let fw_hex_spec = JsonValue::parse(
            "{\"custom_pack\":{\"bg\":\"#ｆｆ\"},\"sections\":[{\"component\":\"hero_header\",\"slots\":{\"title\":\"T\"}}]}",
        )
        .expect("parse fw_hex_spec");
        let fw_params = JsonValue::Object(vec![
            ("name".into(), JsonValue::Str("trench_compose".into())),
            (
                "arguments".into(),
                JsonValue::Object(vec![("spec".into(), fw_hex_spec)]),
            ),
        ]);
        let fw_res = dispatch_tool_call(Some(&fw_params), &mut store).expect("fw hex err");
        let (is_fw_err, _) = extract_tool_payload(&fw_res);
        assert!(is_fw_err);
    }
}
