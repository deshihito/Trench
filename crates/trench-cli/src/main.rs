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
}
