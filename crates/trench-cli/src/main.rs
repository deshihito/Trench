mod args;
mod format;

use std::path::{Path, PathBuf};

use trench_core::config::{TrenchConfig, ViewportSpec};
use trench_core::ir::EvaluationReport;

const DEFAULT_CONFIG_FILENAME: &str = ".trench.toml";

struct CliExecution {
    exit_code: i32,
    stdout: String,
    stderr: String,
}

impl CliExecution {
    fn ok(stdout: String) -> Self {
        Self {
            exit_code: 0,
            stdout,
            stderr: String::new(),
        }
    }

    fn gate_failed(stdout: String) -> Self {
        Self {
            exit_code: 1,
            stdout,
            stderr: String::new(),
        }
    }

    fn usage_or_runtime_err(msg: impl Into<String>) -> Self {
        Self {
            exit_code: 2,
            stdout: String::new(),
            stderr: format!("error: {}", msg.into()),
        }
    }
}

#[derive(Default)]
struct ConfigOverrides {
    min_score: Option<f64>,
    max_faults: Option<usize>,
    grid_px: Option<f64>,
    viewports: Option<Vec<ViewportSpec>>,
}

fn main() {
    let raw_args: Vec<String> = std::env::args().skip(1).collect();
    let exec = execute_cli(&raw_args, Path::new("."));
    if !exec.stdout.is_empty() {
        println!("{}", exec.stdout);
    }
    if !exec.stderr.is_empty() {
        eprintln!("{}", exec.stderr);
    }
    if exec.exit_code != 0 {
        std::process::exit(exec.exit_code);
    }
}

fn execute_cli(raw_args: &[String], cwd: &Path) -> CliExecution {
    let command = match args::parse_args(raw_args) {
        Ok(cmd) => cmd,
        Err(e) => return CliExecution::usage_or_runtime_err(e),
    };

    match command {
        args::CliCommand::Help => CliExecution::ok(args::help_text().to_string()),
        args::CliCommand::Version => CliExecution::ok(args::version_text()),
        args::CliCommand::Check(opts) => run_check(opts, cwd),
        args::CliCommand::Diff(opts) => run_diff(opts, cwd),
        args::CliCommand::Catalog(opts) => run_catalog(opts, cwd),
        args::CliCommand::Compose(opts) => run_compose(opts, cwd),
    }
}

fn run_catalog(opts: args::CatalogOptions, cwd: &Path) -> CliExecution {
    let payload = trench_core::compose::catalog_to_json_value(opts.tag.as_deref());
    let pretty_json = payload.stringify_pretty(2);

    if let Some(out_rel) = opts.out_path.as_deref() {
        let out_file = resolve_path(cwd, out_rel);
        if let Err(e) = write_json_file(&out_file, &pretty_json) {
            return CliExecution::usage_or_runtime_err(e);
        }
    }

    match opts.format {
        args::OutputFormat::Json => CliExecution::ok(pretty_json),
        args::OutputFormat::Compact => {
            let packs = payload
                .get("style_packs")
                .and_then(trench_core::json::JsonValue::as_array)
                .unwrap_or(&[]);
            let comps = payload
                .get("components")
                .and_then(trench_core::json::JsonValue::as_array)
                .unwrap_or(&[]);

            let mut lines = Vec::new();
            lines.push(format!(
                "trench catalog | style_packs {} | regulated_components {}",
                packs.len(),
                comps.len()
            ));
            lines.push("style_packs:".to_string());
            for p in packs {
                let id = p.get("id").and_then(|v| v.as_str()).unwrap_or("");
                let arch = p.get("archetype").and_then(|v| v.as_str()).unwrap_or("");
                let tags = p
                    .get("tags")
                    .and_then(|v| v.as_array())
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|x| x.as_str())
                            .collect::<Vec<_>>()
                            .join(", ")
                    })
                    .unwrap_or_default();
                lines.push(format!("  {:<18} [{:<15}] tags: {tags}", id, arch));
            }
            lines.push("components:".to_string());
            for c in comps {
                let id = c.get("id").and_then(|v| v.as_str()).unwrap_or("");
                let cat = c.get("category").and_then(|v| v.as_str()).unwrap_or("");
                let req = c
                    .get("required_slots")
                    .and_then(|v| v.as_array())
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|x| x.as_str())
                            .collect::<Vec<_>>()
                            .join(", ")
                    })
                    .unwrap_or_default();
                lines.push(format!(
                    "  {:<18} ({:<10}) required_slots: [{req}]",
                    id, cat
                ));
            }
            CliExecution::ok(lines.join("\n"))
        }
    }
}

fn run_compose(opts: args::ComposeOptions, cwd: &Path) -> CliExecution {
    let spec_file = resolve_path(cwd, &opts.spec_path);
    let raw_spec = match std::fs::read_to_string(&spec_file) {
        Ok(s) => s,
        Err(e) => {
            return CliExecution::usage_or_runtime_err(format!(
                "failed to read compose spec '{}': {e}",
                opts.spec_path
            ));
        }
    };

    let compose_opts = trench_core::compose::ComposeOptions {
        pack_override: opts.pack.clone(),
        tag_override: opts.tag.clone(),
    };

    let composed = match trench_core::compose::compose_from_json_str(&raw_spec, &compose_opts) {
        Ok(doc) => doc,
        Err(e) => return CliExecution::usage_or_runtime_err(e),
    };

    let verify_cfg = if opts.verify {
        match load_merged_config(
            cwd,
            opts.config_path.as_deref(),
            ConfigOverrides {
                min_score: opts.min_score,
                max_faults: opts.max_faults,
                grid_px: opts.grid_px,
                viewports: opts.viewports,
            },
        ) {
            Ok(c) => Some(c),
            Err(e) => return CliExecution::usage_or_runtime_err(e),
        }
    } else {
        None
    };

    let written_path = if let Some(out_rel) = opts.out_path.as_deref() {
        let out_file = resolve_path(cwd, out_rel);
        if let Some(parent) = out_file.parent() {
            if !parent.as_os_str().is_empty() {
                if let Err(e) = std::fs::create_dir_all(parent) {
                    return CliExecution::usage_or_runtime_err(format!(
                        "failed to create parent directory for '{}': {e}",
                        out_file.display()
                    ));
                }
            }
        }
        if let Err(e) = std::fs::write(&out_file, &composed.html) {
            return CliExecution::usage_or_runtime_err(format!(
                "failed to write '{}': {e}",
                out_file.display()
            ));
        }
        Some(out_file)
    } else {
        None
    };

    let Some(cfg) = verify_cfg else {
        return match opts.format {
            args::OutputFormat::Json => {
                let include_html = opts.out_path.is_none();
                let payload = composed.to_json_value(include_html, opts.out_path.as_deref());
                CliExecution::ok(payload.stringify_pretty(2))
            }
            args::OutputFormat::Compact => {
                if let Some(out_rel) = opts.out_path.as_deref() {
                    CliExecution::ok(format!(
                        "[OK] trench compose | pack {} ({}) | sections {} | contracts {} | out: {out_rel}",
                        composed.pack.id,
                        composed.pack.archetype.as_str(),
                        composed.section_count,
                        composed.applied_contracts.len()
                    ))
                } else {
                    CliExecution::ok(composed.html.trim_end().to_string())
                }
            }
        };
    };

    let mut eval_cfg = cfg.clone();
    eval_cfg.max_faults = usize::MAX;

    let eval_target = match written_path.as_ref() {
        Some(p) => p.to_string_lossy().to_string(),
        None => trench_core::capture::loader::inline_html_to_data_url(&composed.html),
    };

    let mut full_report = match trench_core::evaluate_target(&eval_target, &eval_cfg) {
        Ok(mut rep) => {
            if let Some(out_rel) = opts.out_path.as_deref() {
                rep.target_source = out_rel.to_string();
            } else {
                rep.target_source = format!("compose:{}", opts.spec_path);
            }
            rep
        }
        Err(e) => return CliExecution::usage_or_runtime_err(e),
    };

    let passed = format::check_passes_gate(&full_report, cfg.min_overall_score);
    let mut display_report = full_report.clone();
    if display_report.faults.len() > cfg.max_faults {
        display_report.faults.truncate(cfg.max_faults);
    }
    // Preserve gate verdict in compact formatter even when display faults were truncated to 0
    let compact_body =
        if !passed && format::check_passes_gate(&display_report, cfg.min_overall_score) {
            let orig = format::format_report_compact(&full_report, cfg.min_overall_score);
            let first_line = orig.lines().next().unwrap_or("");
            let disp_str = format::format_report_compact(&display_report, cfg.min_overall_score);
            let rest: Vec<&str> = disp_str.lines().skip(1).collect();
            format!(
                "{first_line}
{}",
                rest.join(
                    "
"
                )
            )
        } else {
            format::format_report_compact(&display_report, cfg.min_overall_score)
        };

    let _ = &mut full_report;

    let rendered = match opts.format {
        args::OutputFormat::Compact => {
            let header = format!(
                "[{}] trench compose --verify | pack {} ({}) | sections {} | contracts {}",
                if passed { "PASS" } else { "FAIL" },
                composed.pack.id,
                composed.pack.archetype.as_str(),
                composed.section_count,
                composed.applied_contracts.len()
            );
            format!(
                "{header}
{compact_body}"
            )
        }
        args::OutputFormat::Json => {
            let include_html = opts.out_path.is_none();
            let mut base_entries = composed
                .to_json_value(include_html, opts.out_path.as_deref())
                .as_object()
                .map(|s| s.to_vec())
                .unwrap_or_default();
            let rep_val = trench_core::json::JsonValue::parse(&display_report.to_json())
                .unwrap_or(trench_core::json::JsonValue::Null);
            base_entries.push(("passed".into(), trench_core::json::JsonValue::Bool(passed)));
            base_entries.push(("report".into(), rep_val));
            trench_core::json::JsonValue::Object(base_entries).stringify_pretty(2)
        }
    };

    if passed {
        CliExecution::ok(rendered)
    } else {
        CliExecution::gate_failed(rendered)
    }
}

fn run_check(opts: args::CheckOptions, cwd: &Path) -> CliExecution {
    let cfg = match load_merged_config(
        cwd,
        opts.config_path.as_deref(),
        ConfigOverrides {
            min_score: opts.min_score,
            max_faults: opts.max_faults,
            grid_px: opts.grid_px,
            viewports: opts.viewports,
        },
    ) {
        Ok(c) => c,
        Err(e) => return CliExecution::usage_or_runtime_err(e),
    };

    let mut report = match load_or_evaluate_report(cwd, &opts.target, &cfg) {
        Ok(rep) => rep,
        Err(e) => return CliExecution::usage_or_runtime_err(e),
    };

    if report.faults.len() > cfg.max_faults {
        report.faults.truncate(cfg.max_faults);
    }

    if let Some(out_rel) = opts.out_path.as_deref() {
        let out_file = resolve_path(cwd, out_rel);
        if let Err(e) = write_json_file(&out_file, &report.to_json()) {
            return CliExecution::usage_or_runtime_err(e);
        }
    }

    let rendered = match opts.format {
        args::OutputFormat::Compact => {
            format::format_report_compact(&report, cfg.min_overall_score)
        }
        args::OutputFormat::Json => report.to_json(),
    };

    if format::check_passes_gate(&report, cfg.min_overall_score) {
        CliExecution::ok(rendered)
    } else {
        CliExecution::gate_failed(rendered)
    }
}

fn run_diff(opts: args::DiffOptions, cwd: &Path) -> CliExecution {
    let cfg = match load_merged_config(
        cwd,
        opts.config_path.as_deref(),
        ConfigOverrides {
            min_score: None,
            max_faults: opts.max_faults,
            grid_px: opts.grid_px,
            viewports: opts.viewports,
        },
    ) {
        Ok(c) => c,
        Err(e) => return CliExecution::usage_or_runtime_err(e),
    };

    let before_file = resolve_path(cwd, &opts.before_path);
    let before_rep = match read_report_json(&before_file, &opts.before_path) {
        Ok(rep) => rep,
        Err(e) => return CliExecution::usage_or_runtime_err(e),
    };

    let after_rep = match load_or_evaluate_report(cwd, &opts.after_target, &cfg) {
        Ok(rep) => rep,
        Err(e) => return CliExecution::usage_or_runtime_err(e),
    };

    let diff = trench_core::metrics::aggregate::diff_reports(&before_rep, &after_rep);

    if let Some(out_rel) = opts.out_path.as_deref() {
        let out_file = resolve_path(cwd, out_rel);
        if let Err(e) = write_json_file(&out_file, &diff.to_json()) {
            return CliExecution::usage_or_runtime_err(e);
        }
    }

    let rendered = match opts.format {
        args::OutputFormat::Compact => format::format_diff_compact(&diff),
        args::OutputFormat::Json => diff.to_json(),
    };

    if diff.has_regression {
        CliExecution::gate_failed(rendered)
    } else {
        CliExecution::ok(rendered)
    }
}

fn load_merged_config(
    cwd: &Path,
    explicit_config: Option<&str>,
    overrides: ConfigOverrides,
) -> Result<TrenchConfig, String> {
    let mut cfg = if let Some(rel_path) = explicit_config {
        let path = resolve_path(cwd, rel_path);
        let raw = std::fs::read_to_string(&path)
            .map_err(|e| format!("failed to read config '{rel_path}': {e}"))?;
        parse_config_with_viewports(&raw, rel_path)?
    } else {
        let auto_path = resolve_path(cwd, DEFAULT_CONFIG_FILENAME);
        if auto_path.is_file() {
            let raw = std::fs::read_to_string(&auto_path)
                .map_err(|e| format!("failed to read '{DEFAULT_CONFIG_FILENAME}': {e}"))?;
            parse_config_with_viewports(&raw, DEFAULT_CONFIG_FILENAME)?
        } else {
            TrenchConfig::default()
        }
    };

    if let Some(min_score) = overrides.min_score {
        cfg.min_overall_score = min_score;
    }
    if let Some(max_faults) = overrides.max_faults {
        cfg.max_faults = max_faults;
    }
    if let Some(grid_px) = overrides.grid_px {
        cfg.base_grid_px = grid_px;
    }
    if let Some(viewports) = overrides.viewports {
        cfg.viewports = viewports;
    }

    Ok(cfg)
}

fn parse_config_with_viewports(src: &str, label: &str) -> Result<TrenchConfig, String> {
    let mut cfg = TrenchConfig::from_toml_str(src)
        .map_err(|e| format!("invalid config in '{label}': {e}"))?;

    for (idx, raw_line) in src.lines().enumerate() {
        let line = raw_line.split('#').next().unwrap_or("").trim();
        if line.is_empty() || line.starts_with('[') {
            continue;
        }
        if let Some((k, v)) = line.split_once('=') {
            if k.trim() == "viewports" {
                let val = v.trim().trim_matches('[').trim_matches(']');
                let cleaned: String = val.chars().filter(|&c| c != '"' && c != '\'').collect();
                cfg.viewports = args::parse_viewports_spec(&cleaned)
                    .map_err(|e| format!("invalid config in '{label}' (line {}): {e}", idx + 1))?;
            }
        }
    }

    Ok(cfg)
}

fn load_or_evaluate_report(
    cwd: &Path,
    target: &str,
    cfg: &TrenchConfig,
) -> Result<EvaluationReport, String> {
    let trimmed = target.trim();
    if trimmed.is_empty() {
        return Err("target cannot be empty".to_string());
    }

    if is_url_scheme(trimmed) {
        return trench_core::evaluate_target(trimmed, cfg);
    }

    let candidate_path = resolve_path(cwd, trimmed);
    if trimmed.to_ascii_lowercase().ends_with(".json") {
        return read_report_json(&candidate_path, trimmed);
    }

    if candidate_path.is_file() && !is_html_extension(trimmed) {
        if let Ok(raw) = std::fs::read_to_string(&candidate_path) {
            if raw.trim_start().starts_with('{') {
                return EvaluationReport::from_json(&raw)
                    .map_err(|e| format!("invalid report JSON in '{trimmed}': {e}"));
            }
        }
    }

    if cwd != Path::new(".") && candidate_path.exists() {
        let resolved_str = candidate_path.to_string_lossy();
        trench_core::evaluate_target(&resolved_str, cfg)
    } else {
        trench_core::evaluate_target(trimmed, cfg)
    }
}

fn read_report_json(path: &Path, display_name: &str) -> Result<EvaluationReport, String> {
    let raw = std::fs::read_to_string(path)
        .map_err(|e| format!("failed to read '{display_name}': {e}"))?;
    EvaluationReport::from_json(&raw)
        .map_err(|e| format!("invalid report JSON in '{display_name}': {e}"))
}

fn write_json_file(path: &Path, json_payload: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent).map_err(|e| {
                format!(
                    "failed to create parent directory for '{}': {e}",
                    path.display()
                )
            })?;
        }
    }
    let mut content = String::with_capacity(json_payload.len() + 1);
    content.push_str(json_payload);
    content.push('\n');
    std::fs::write(path, content).map_err(|e| format!("failed to write '{}': {e}", path.display()))
}

fn resolve_path(cwd: &Path, raw: &str) -> PathBuf {
    let p = Path::new(raw);
    if p.is_absolute() || cwd == Path::new(".") {
        p.to_path_buf()
    } else {
        cwd.join(p)
    }
}

fn is_url_scheme(s: &str) -> bool {
    let lower = s.to_ascii_lowercase();
    lower.starts_with("http://")
        || lower.starts_with("https://")
        || lower.starts_with("file://")
        || lower.starts_with("data:")
}

fn is_html_extension(s: &str) -> bool {
    let lower = s.to_ascii_lowercase();
    lower.ends_with(".html") || lower.ends_with(".htm")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use trench_core::ir::{DimensionKey, Severity, SpatialFault, TrenchVector};

    static TEST_DIR_SEQ: AtomicUsize = AtomicUsize::new(1);

    struct TempSandbox {
        dir: PathBuf,
    }

    impl TempSandbox {
        fn new() -> Self {
            let seq = TEST_DIR_SEQ.fetch_add(1, Ordering::Relaxed);
            let dir =
                std::env::temp_dir().join(format!("trench-cli-unit-{}-{seq}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).expect("create temp test dir");
            Self { dir }
        }
    }

    impl Drop for TempSandbox {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    fn vec_str(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| (*s).to_string()).collect()
    }

    fn sample_report(overall: f64, faults: Vec<SpatialFault>) -> EvaluationReport {
        EvaluationReport {
            target_source: "http://localhost:3000".to_string(),
            overall,
            vector: TrenchVector {
                collision_free: overall,
                alignment: overall,
                rhythm_consistency: overall,
                visual_hierarchy: overall,
                density_balance: overall,
                legibility_affordance: overall,
                responsive_stability: overall,
            },
            faults,
        }
    }

    #[test]
    fn check_command_merges_trench_toml_writes_out_json_and_controls_exit_codes() {
        let sb = TempSandbox::new();
        std::fs::write(
            sb.dir.join(".trench.toml"),
            "min_overall_score = 0.90\nmax_faults = 5\nbase_grid_px = 8.0\n",
        )
        .expect("write .trench.toml");

        let rep = sample_report(0.88, Vec::new());
        std::fs::write(sb.dir.join("input.json"), rep.to_json()).expect("write input.json");

        // .trench.toml の min_overall_score = 0.90 により 0.88 は FAIL (exit 1) かつ --out は保存される
        let fail_exec = execute_cli(
            &vec_str(&["check", "input.json", "--out", "out/saved.json"]),
            &sb.dir,
        );
        assert_eq!(fail_exec.exit_code, 1);
        assert!(fail_exec.stdout.contains("[FAIL] trench check"));
        assert!(sb.dir.join("out/saved.json").is_file());

        // CLI フラグ --min-score 0.85 が .trench.toml より優先され PASS (exit 0)
        let pass_exec = execute_cli(
            &vec_str(&["check", "input.json", "--min-score", "0.85"]),
            &sb.dir,
        );
        assert_eq!(pass_exec.exit_code, 0);
        assert!(pass_exec.stdout.contains("[PASS] trench check"));
    }

    #[test]
    fn diff_command_returns_zero_on_improvement_and_one_on_regression() {
        let sb = TempSandbox::new();
        let fault = SpatialFault {
            dim: DimensionKey::CollisionFree,
            viewport: "390x844".to_string(),
            severity: Severity::Error,
            targets: vec!["#nav-btn".to_string()],
            metric: "overlap_area_px2".to_string(),
            actual: 600.0,
            expected: 0.0,
            hint: "ボタン重なりを解消してください。".to_string(),
        };

        let low = sample_report(0.72, vec![fault]);
        let high = sample_report(0.96, Vec::new());
        std::fs::write(sb.dir.join("low.json"), low.to_json()).expect("write low");
        std::fs::write(sb.dir.join("high.json"), high.to_json()).expect("write high");

        let improved = execute_cli(&vec_str(&["diff", "low.json", "high.json"]), &sb.dir);
        assert_eq!(improved.exit_code, 0);
        assert!(improved.stdout.contains("(IMPROVED)"));

        let regressed = execute_cli(&vec_str(&["diff", "high.json", "low.json"]), &sb.dir);
        assert_eq!(regressed.exit_code, 1);
        assert!(regressed.stdout.contains("(REGRESSION)"));
    }

    #[test]
    fn usage_and_io_errors_return_exit_code_two() {
        let sb = TempSandbox::new();

        let bad_cli = execute_cli(&vec_str(&["check"]), &sb.dir);
        assert_eq!(bad_cli.exit_code, 2);
        assert!(bad_cli.stderr.starts_with("error:"));

        let missing_before = execute_cli(
            &vec_str(&["diff", "missing.json", "also_missing.json"]),
            &sb.dir,
        );
        assert_eq!(missing_before.exit_code, 2);
        assert!(missing_before.stderr.contains("failed to read"));

        let missing_cfg = execute_cli(
            &vec_str(&["check", "input.json", "--config", "nonexistent.toml"]),
            &sb.dir,
        );
        assert_eq!(missing_cfg.exit_code, 2);
    }

    #[test]
    fn catalog_and_compose_commands_render_regulated_html_and_reject_raw_injection() {
        let sb = TempSandbox::new();

        let cat_exec = execute_cli(
            &vec_str(&["catalog", "--tag", "seamless", "--json"]),
            &sb.dir,
        );
        assert_eq!(cat_exec.exit_code, 0);
        assert!(cat_exec.stdout.contains("seamless-fluid"));

        let spec_payload = concat!(
            "{",
            "\"title\":\"CLI Composed Page\",",
            "\"sections\":[",
            "{\"component\":\"top_nav\",\"slots\":{\"brand\":\"Trench CLI\",\"cta\":\"Launch\"}},",
            "{\"component\":\"hero_header\",\"slots\":{\"title\":\"Deterministic Regulated UI\"}}",
            "]}"
        );
        std::fs::write(sb.dir.join("ui.json"), spec_payload).expect("write ui.json");

        let comp_exec = execute_cli(
            &vec_str(&["compose", "ui.json", "--tag", "pop", "--out", "out/ui.html"]),
            &sb.dir,
        );
        assert_eq!(comp_exec.exit_code, 0);
        assert!(comp_exec.stdout.contains("neobrutal-pop"));
        let html = std::fs::read_to_string(sb.dir.join("out/ui.html")).expect("read out/ui.html");
        assert!(html.contains("bento-pop"));

        let bad_payload = "{\"raw_html\":\"<div>nope</div>\",\"sections\":[]}";
        std::fs::write(sb.dir.join("slop.json"), bad_payload).expect("write slop.json");
        let bad_exec = execute_cli(&vec_str(&["compose", "slop.json"]), &sb.dir);
        assert_eq!(bad_exec.exit_code, 2);
        assert!(bad_exec.stderr.contains("zero-prose violation"));

        let existing_html = sb.dir.join("existing.html");
        std::fs::write(&existing_html, "<html>ORIGINAL</html>").expect("seed existing.html");
        let bad_cfg_exec = execute_cli(
            &vec_str(&[
                "compose",
                "ui.json",
                "--verify",
                "--out",
                "existing.html",
                "--config",
                "missing.toml",
            ]),
            &sb.dir,
        );
        assert_eq!(bad_cfg_exec.exit_code, 2);
        assert_eq!(
            std::fs::read_to_string(&existing_html).expect("read existing.html"),
            "<html>ORIGINAL</html>"
        );
    }
}
