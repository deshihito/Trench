use trench_core::config::ViewportSpec;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutputFormat {
    Compact,
    Json,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CheckOptions {
    pub target: String,
    pub min_score: Option<f64>,
    pub max_faults: Option<usize>,
    pub grid_px: Option<f64>,
    pub viewports: Option<Vec<ViewportSpec>>,
    pub config_path: Option<String>,
    pub format: OutputFormat,
    pub out_path: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DiffOptions {
    pub before_path: String,
    pub after_target: String,
    pub config_path: Option<String>,
    pub viewports: Option<Vec<ViewportSpec>>,
    pub grid_px: Option<f64>,
    pub max_faults: Option<usize>,
    pub format: OutputFormat,
    pub out_path: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CatalogOptions {
    pub tag: Option<String>,
    pub format: OutputFormat,
    pub out_path: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ComposeOptions {
    pub spec_path: String,
    pub out_path: Option<String>,
    pub pack: Option<String>,
    pub tag: Option<String>,
    pub verify: bool,
    pub min_score: Option<f64>,
    pub max_faults: Option<usize>,
    pub grid_px: Option<f64>,
    pub viewports: Option<Vec<ViewportSpec>>,
    pub config_path: Option<String>,
    pub format: OutputFormat,
}

#[derive(Debug, Clone, PartialEq)]
pub enum CliCommand {
    Help,
    Version,
    Check(CheckOptions),
    Diff(DiffOptions),
    Catalog(CatalogOptions),
    Compose(ComposeOptions),
}

pub fn version_text() -> String {
    format!("trench {}", env!("CARGO_PKG_VERSION"))
}

pub fn help_text() -> &'static str {
    "\
trench - Deterministic spatial UI layout evaluator, regulated UI composer, and CI quality gate

USAGE:
  trench check <target> [OPTIONS]
  trench diff <before.json> <after.json-or-target> [OPTIONS]
  trench catalog [OPTIONS]
  trench compose <spec.json> [OPTIONS]
  trench --help | --version

SUBCOMMANDS:
  check      Evaluate a URL, HTML file, or report JSON against spatial quality gates
  diff       Compare a baseline report JSON against an updated JSON or live target
  catalog    List MIT-calibrated designer style packs and zero-prose regulated components
  compose    Synthesize deterministic HTML from a component slot JSON spec (with optional --verify)

CHECK OPTIONS:
  --min-score <f64>          Minimum overall score in [0.0, 1.0] (default: 0.85)
  --max-faults <usize>       Maximum SpatialFault entries to emit (default: 10)
  --grid <f64>               Base spatial rhythm grid in px (default: 4.0)
  --viewports <spec>         Comma-separated viewports (e.g. 1280x800,768x1024,390x844)
  --config <path>            Path to .trench.toml configuration file
  --format <compact|json>    Output format (default: compact)
  --json                     Shorthand for --format json
  --out <file.json>          Write EvaluationReport JSON to file

DIFF OPTIONS:
  --config <path>            Path to .trench.toml (used when <after> is a live target)
  --viewports <spec>         Override viewports when <after> is a live target
  --grid <f64>               Override base grid px when <after> is a live target
  --max-faults <usize>       Override max faults when <after> is a live target
  --format <compact|json>    Output format (default: compact)
  --json                     Shorthand for --format json
  --out <file.json>          Write DiffReport JSON to file

CATALOG OPTIONS:
  --tag <tag>                Filter packs and components by UX tag (e.g. pop, seamless, editorial)
  --format <compact|json>    Output format (default: compact)
  --json                     Shorthand for --format json
  --out <file.json>          Write catalog JSON to file

COMPOSE OPTIONS:
  --out <file.html>          Write composed HTML document to file
  --pack <id>                Override style pack ID (e.g. dads-civic-jp, neobrutal-pop, tufte-editorial)
  --tag <tag>                Resolve style pack & layout archetype by UX tag (e.g. pop, seamless, editorial)
  --verify                   Verify composed HTML in Headless Chromium against Trench 7D quality gates
  --min-score <f64>          Minimum overall score when --verify is enabled (default: 0.85)
  --max-faults <usize>       Maximum SpatialFault entries when --verify is enabled (default: 10)
  --grid <f64>               Base spatial rhythm grid in px when --verify is enabled (default: 4.0)
  --viewports <spec>         Override viewports when --verify is enabled
  --config <path>            Path to .trench.toml when --verify is enabled
  --format <compact|json>    Output format (default: compact)
  --json                     Shorthand for --format json

EXIT CODES:
  0    Quality gate / composition passed (or --help / --version)
  1    Quality gate failed (score below threshold, error fault present, or regression)
  2    CLI usage error, regulation violation, invalid configuration, or capture failure"
}

pub fn parse_args(args: &[String]) -> Result<CliCommand, String> {
    if args.is_empty() {
        return Ok(CliCommand::Help);
    }

    match args[0].as_str() {
        "-h" | "--help" | "help" => Ok(CliCommand::Help),
        "-V" | "--version" | "version" => Ok(CliCommand::Version),
        "check" => parse_check_args(&args[1..]),
        "diff" => parse_diff_args(&args[1..]),
        "catalog" => parse_catalog_args(&args[1..]),
        "compose" => parse_compose_args(&args[1..]),
        other => Err(format!(
            "unknown subcommand '{other}' (expected 'check', 'diff', 'catalog', 'compose', '--help', or '--version')"
        )),
    }
}

fn parse_catalog_args(tokens: &[String]) -> Result<CliCommand, String> {
    let mut tag: Option<String> = None;
    let mut format = OutputFormat::Compact;
    let mut out_path: Option<String> = None;

    let mut i = 0;
    while i < tokens.len() {
        let tok = tokens[i].as_str();
        if matches!(tok, "-h" | "--help") {
            return Ok(CliCommand::Help);
        }
        if tok.starts_with('-') && tok.len() > 1 {
            let (flag, inline_val) = split_flag(tok);
            match flag {
                "--json" => {
                    reject_inline_value(flag, inline_val)?;
                    format = OutputFormat::Json;
                }
                "--compact" => {
                    reject_inline_value(flag, inline_val)?;
                    format = OutputFormat::Compact;
                }
                "--format" => {
                    let raw = take_value(flag, inline_val, tokens, &mut i)?;
                    format = parse_output_format(raw)?;
                }
                "--tag" => {
                    let raw = take_value(flag, inline_val, tokens, &mut i)?;
                    tag = Some(parse_non_empty_path(flag, raw)?);
                }
                "--out" => {
                    let raw = take_value(flag, inline_val, tokens, &mut i)?;
                    out_path = Some(parse_non_empty_path(flag, raw)?);
                }
                _ => return Err(format!("unknown option '{flag}' for 'trench catalog'")),
            }
            i += 1;
            continue;
        }
        return Err(format!(
            "unexpected positional argument '{tok}' for 'trench catalog'"
        ));
    }

    Ok(CliCommand::Catalog(CatalogOptions {
        tag,
        format,
        out_path,
    }))
}

fn parse_compose_args(tokens: &[String]) -> Result<CliCommand, String> {
    let mut spec_path: Option<String> = None;
    let mut out_path: Option<String> = None;
    let mut pack: Option<String> = None;
    let mut tag: Option<String> = None;
    let mut verify = false;
    let mut min_score: Option<f64> = None;
    let mut max_faults: Option<usize> = None;
    let mut grid_px: Option<f64> = None;
    let mut viewports: Option<Vec<ViewportSpec>> = None;
    let mut config_path: Option<String> = None;
    let mut format = OutputFormat::Compact;

    let mut i = 0;
    let mut positional_only = false;

    while i < tokens.len() {
        let tok = tokens[i].as_str();
        if !positional_only && tok == "--" {
            positional_only = true;
            i += 1;
            continue;
        }
        if !positional_only && matches!(tok, "-h" | "--help") {
            return Ok(CliCommand::Help);
        }
        if !positional_only && tok.starts_with('-') && tok.len() > 1 {
            let (flag, inline_val) = split_flag(tok);
            match flag {
                "--json" => {
                    reject_inline_value(flag, inline_val)?;
                    format = OutputFormat::Json;
                }
                "--compact" => {
                    reject_inline_value(flag, inline_val)?;
                    format = OutputFormat::Compact;
                }
                "--format" => {
                    let raw = take_value(flag, inline_val, tokens, &mut i)?;
                    format = parse_output_format(raw)?;
                }
                "--verify" => {
                    reject_inline_value(flag, inline_val)?;
                    verify = true;
                }
                "--out" => {
                    let raw = take_value(flag, inline_val, tokens, &mut i)?;
                    out_path = Some(parse_non_empty_path(flag, raw)?);
                }
                "--pack" => {
                    let raw = take_value(flag, inline_val, tokens, &mut i)?;
                    pack = Some(parse_non_empty_path(flag, raw)?);
                }
                "--tag" => {
                    let raw = take_value(flag, inline_val, tokens, &mut i)?;
                    tag = Some(parse_non_empty_path(flag, raw)?);
                }
                "--min-score" => {
                    let raw = take_value(flag, inline_val, tokens, &mut i)?;
                    min_score = Some(parse_min_score(raw)?);
                }
                "--max-faults" => {
                    let raw = take_value(flag, inline_val, tokens, &mut i)?;
                    max_faults = Some(parse_max_faults(raw)?);
                }
                "--grid" => {
                    let raw = take_value(flag, inline_val, tokens, &mut i)?;
                    grid_px = Some(parse_grid_px(raw)?);
                }
                "--viewports" => {
                    let raw = take_value(flag, inline_val, tokens, &mut i)?;
                    viewports = Some(parse_viewports_spec(raw)?);
                }
                "--config" => {
                    let raw = take_value(flag, inline_val, tokens, &mut i)?;
                    config_path = Some(parse_non_empty_path(flag, raw)?);
                }
                _ => return Err(format!("unknown option '{flag}' for 'trench compose'")),
            }
            i += 1;
            continue;
        }

        if spec_path.is_none() {
            if tok.trim().is_empty() {
                return Err("spec path for 'trench compose' cannot be empty".to_string());
            }
            spec_path = Some(tok.to_string());
        } else {
            return Err(format!(
                "unexpected extra positional argument '{tok}' for 'trench compose'"
            ));
        }
        i += 1;
    }

    let Some(spec_path) = spec_path else {
        return Err("missing required <spec.json> argument for 'trench compose'".to_string());
    };

    Ok(CliCommand::Compose(ComposeOptions {
        spec_path,
        out_path,
        pack,
        tag,
        verify,
        min_score,
        max_faults,
        grid_px,
        viewports,
        config_path,
        format,
    }))
}

fn parse_check_args(tokens: &[String]) -> Result<CliCommand, String> {
    let mut target: Option<String> = None;
    let mut min_score: Option<f64> = None;
    let mut max_faults: Option<usize> = None;
    let mut grid_px: Option<f64> = None;
    let mut viewports: Option<Vec<ViewportSpec>> = None;
    let mut config_path: Option<String> = None;
    let mut format = OutputFormat::Compact;
    let mut out_path: Option<String> = None;

    let mut i = 0;
    let mut positional_only = false;

    while i < tokens.len() {
        let tok = tokens[i].as_str();
        if !positional_only && tok == "--" {
            positional_only = true;
            i += 1;
            continue;
        }
        if !positional_only && matches!(tok, "-h" | "--help") {
            return Ok(CliCommand::Help);
        }
        if !positional_only && tok.starts_with('-') && tok.len() > 1 {
            let (flag, inline_val) = split_flag(tok);
            match flag {
                "--json" => {
                    reject_inline_value(flag, inline_val)?;
                    format = OutputFormat::Json;
                }
                "--compact" => {
                    reject_inline_value(flag, inline_val)?;
                    format = OutputFormat::Compact;
                }
                "--format" => {
                    let raw = take_value(flag, inline_val, tokens, &mut i)?;
                    format = parse_output_format(raw)?;
                }
                "--min-score" => {
                    let raw = take_value(flag, inline_val, tokens, &mut i)?;
                    min_score = Some(parse_min_score(raw)?);
                }
                "--max-faults" => {
                    let raw = take_value(flag, inline_val, tokens, &mut i)?;
                    max_faults = Some(parse_max_faults(raw)?);
                }
                "--grid" => {
                    let raw = take_value(flag, inline_val, tokens, &mut i)?;
                    grid_px = Some(parse_grid_px(raw)?);
                }
                "--viewports" => {
                    let raw = take_value(flag, inline_val, tokens, &mut i)?;
                    viewports = Some(parse_viewports_spec(raw)?);
                }
                "--config" => {
                    let raw = take_value(flag, inline_val, tokens, &mut i)?;
                    config_path = Some(parse_non_empty_path(flag, raw)?);
                }
                "--out" => {
                    let raw = take_value(flag, inline_val, tokens, &mut i)?;
                    out_path = Some(parse_non_empty_path(flag, raw)?);
                }
                _ => return Err(format!("unknown option '{flag}' for 'trench check'")),
            }
            i += 1;
            continue;
        }

        if target.is_none() {
            if tok.trim().is_empty() {
                return Err("target for 'trench check' cannot be empty".to_string());
            }
            target = Some(tok.to_string());
        } else {
            return Err(format!(
                "unexpected extra positional argument '{tok}' for 'trench check'"
            ));
        }
        i += 1;
    }

    let Some(target) = target else {
        return Err("missing required <target> argument for 'trench check'".to_string());
    };

    Ok(CliCommand::Check(CheckOptions {
        target,
        min_score,
        max_faults,
        grid_px,
        viewports,
        config_path,
        format,
        out_path,
    }))
}

fn parse_diff_args(tokens: &[String]) -> Result<CliCommand, String> {
    let mut positionals: Vec<String> = Vec::with_capacity(2);
    let mut config_path: Option<String> = None;
    let mut viewports: Option<Vec<ViewportSpec>> = None;
    let mut grid_px: Option<f64> = None;
    let mut max_faults: Option<usize> = None;
    let mut format = OutputFormat::Compact;
    let mut out_path: Option<String> = None;

    let mut i = 0;
    let mut positional_only = false;

    while i < tokens.len() {
        let tok = tokens[i].as_str();
        if !positional_only && tok == "--" {
            positional_only = true;
            i += 1;
            continue;
        }
        if !positional_only && matches!(tok, "-h" | "--help") {
            return Ok(CliCommand::Help);
        }
        if !positional_only && tok.starts_with('-') && tok.len() > 1 {
            let (flag, inline_val) = split_flag(tok);
            match flag {
                "--json" => {
                    reject_inline_value(flag, inline_val)?;
                    format = OutputFormat::Json;
                }
                "--compact" => {
                    reject_inline_value(flag, inline_val)?;
                    format = OutputFormat::Compact;
                }
                "--format" => {
                    let raw = take_value(flag, inline_val, tokens, &mut i)?;
                    format = parse_output_format(raw)?;
                }
                "--config" => {
                    let raw = take_value(flag, inline_val, tokens, &mut i)?;
                    config_path = Some(parse_non_empty_path(flag, raw)?);
                }
                "--viewports" => {
                    let raw = take_value(flag, inline_val, tokens, &mut i)?;
                    viewports = Some(parse_viewports_spec(raw)?);
                }
                "--grid" => {
                    let raw = take_value(flag, inline_val, tokens, &mut i)?;
                    grid_px = Some(parse_grid_px(raw)?);
                }
                "--max-faults" => {
                    let raw = take_value(flag, inline_val, tokens, &mut i)?;
                    max_faults = Some(parse_max_faults(raw)?);
                }
                "--out" => {
                    let raw = take_value(flag, inline_val, tokens, &mut i)?;
                    out_path = Some(parse_non_empty_path(flag, raw)?);
                }
                _ => return Err(format!("unknown option '{flag}' for 'trench diff'")),
            }
            i += 1;
            continue;
        }

        if tok.trim().is_empty() {
            return Err("positional argument for 'trench diff' cannot be empty".to_string());
        }
        if positionals.len() >= 2 {
            return Err(format!(
                "unexpected extra positional argument '{tok}' for 'trench diff'"
            ));
        }
        positionals.push(tok.to_string());
        i += 1;
    }

    if positionals.len() < 2 {
        return Err(
            "missing required '<before.json> <after.json-or-target>' arguments for 'trench diff'"
                .to_string(),
        );
    }

    Ok(CliCommand::Diff(DiffOptions {
        before_path: positionals[0].clone(),
        after_target: positionals[1].clone(),
        config_path,
        viewports,
        grid_px,
        max_faults,
        format,
        out_path,
    }))
}

fn split_flag(token: &str) -> (&str, Option<&str>) {
    match token.split_once('=') {
        Some((flag, val)) => (flag, Some(val)),
        None => (token, None),
    }
}

fn reject_inline_value(flag: &str, inline_val: Option<&str>) -> Result<(), String> {
    if inline_val.is_some() {
        Err(format!("option '{flag}' does not take a value"))
    } else {
        Ok(())
    }
}

fn take_value<'a>(
    flag: &str,
    inline_val: Option<&'a str>,
    tokens: &'a [String],
    idx: &mut usize,
) -> Result<&'a str, String> {
    if let Some(val) = inline_val {
        return Ok(val);
    }
    let next_idx = *idx + 1;
    if next_idx >= tokens.len() {
        return Err(format!("option '{flag}' requires a value"));
    }
    *idx = next_idx;
    Ok(tokens[next_idx].as_str())
}

fn parse_output_format(raw: &str) -> Result<OutputFormat, String> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "compact" => Ok(OutputFormat::Compact),
        "json" => Ok(OutputFormat::Json),
        _ => Err(format!(
            "invalid --format '{raw}' (expected 'compact' or 'json')"
        )),
    }
}

fn parse_min_score(raw: &str) -> Result<f64, String> {
    let val = raw
        .trim()
        .parse::<f64>()
        .map_err(|_| format!("invalid --min-score '{raw}': expected float in [0.0, 1.0]"))?;
    if !val.is_finite() || !(0.0..=1.0).contains(&val) {
        return Err(format!(
            "invalid --min-score '{raw}': value must be within [0.0, 1.0]"
        ));
    }
    Ok(val)
}

fn parse_max_faults(raw: &str) -> Result<usize, String> {
    raw.trim()
        .parse::<usize>()
        .map_err(|_| format!("invalid --max-faults '{raw}': expected non-negative integer"))
}

fn parse_grid_px(raw: &str) -> Result<f64, String> {
    let val = raw
        .trim()
        .parse::<f64>()
        .map_err(|_| format!("invalid --grid '{raw}': expected positive number"))?;
    if !val.is_finite() || val <= 0.0 {
        return Err(format!("invalid --grid '{raw}': value must be > 0.0"));
    }
    Ok(val)
}

fn parse_non_empty_path(flag: &str, raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(format!("option '{flag}' cannot be empty"));
    }
    Ok(trimmed.to_string())
}

pub fn parse_viewports_spec(spec: &str) -> Result<Vec<ViewportSpec>, String> {
    let trimmed = spec.trim();
    if trimmed.is_empty() {
        return Err("invalid --viewports: specification cannot be empty".to_string());
    }

    let mut out = Vec::new();
    for entry in trimmed.split(',') {
        let item = entry.trim();
        if item.is_empty() {
            return Err(format!(
                "invalid --viewports '{spec}': empty viewport entry"
            ));
        }

        match item.to_ascii_lowercase().as_str() {
            "desktop" => {
                out.push(ViewportSpec::new("desktop", 1280, 800));
                continue;
            }
            "tablet" => {
                out.push(ViewportSpec::new("tablet", 768, 1024));
                continue;
            }
            "mobile" => {
                out.push(ViewportSpec::new("mobile", 390, 844));
                continue;
            }
            _ => {}
        }

        if let Some((name_part, dims_part)) = item.split_once(':').or_else(|| item.split_once('='))
        {
            let name = name_part.trim();
            if name.is_empty() {
                return Err(format!(
                    "invalid viewport '{item}': custom name before ':' cannot be empty"
                ));
            }
            let (w, h) = parse_dimensions(dims_part.trim(), item)?;
            out.push(ViewportSpec::new(name, w, h));
        } else {
            let (w, h) = parse_dimensions(item, item)?;
            let name = match (w, h) {
                (1280, 800) => "desktop".to_string(),
                (768, 1024) => "tablet".to_string(),
                (390, 844) => "mobile".to_string(),
                _ => format!("{w}x{h}"),
            };
            out.push(ViewportSpec::new(name, w, h));
        }
    }

    Ok(out)
}

fn parse_dimensions(dims: &str, full_item: &str) -> Result<(u32, u32), String> {
    let lower = dims.to_ascii_lowercase();
    let Some((w_str, h_str)) = lower.split_once('x') else {
        return Err(format!(
            "invalid viewport '{full_item}': expected WIDTHxHEIGHT (e.g. 1280x800) or preset name"
        ));
    };
    let w = w_str
        .trim()
        .parse::<u32>()
        .map_err(|_| format!("invalid viewport width in '{full_item}'"))?;
    let h = h_str
        .trim()
        .parse::<u32>()
        .map_err(|_| format!("invalid viewport height in '{full_item}'"))?;
    if w == 0 || h == 0 {
        return Err(format!(
            "invalid viewport '{full_item}': width and height must be > 0"
        ));
    }
    Ok((w, h))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vec_str(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| (*s).to_string()).collect()
    }

    #[test]
    fn parses_help_and_empty_invocation() {
        assert_eq!(parse_args(&[]), Ok(CliCommand::Help));
        assert_eq!(parse_args(&vec_str(&["--help"])), Ok(CliCommand::Help));
        assert_eq!(parse_args(&vec_str(&["-h"])), Ok(CliCommand::Help));
        assert_eq!(
            parse_args(&vec_str(&["check", "--help"])),
            Ok(CliCommand::Help)
        );
        assert!(help_text().contains("trench check <target>"));
    }

    #[test]
    fn parses_version_flags() {
        assert_eq!(
            parse_args(&vec_str(&["--version"])),
            Ok(CliCommand::Version)
        );
        assert_eq!(parse_args(&vec_str(&["-V"])), Ok(CliCommand::Version));
        assert!(version_text().starts_with("trench "));
    }

    #[test]
    fn parses_check_with_minimal_defaults() {
        let cmd = parse_args(&vec_str(&["check", "http://localhost:3000"])).expect("valid check");
        assert_eq!(
            cmd,
            CliCommand::Check(CheckOptions {
                target: "http://localhost:3000".to_string(),
                min_score: None,
                max_faults: None,
                grid_px: None,
                viewports: None,
                config_path: None,
                format: OutputFormat::Compact,
                out_path: None,
            })
        );
    }

    #[test]
    fn parses_check_with_all_options_and_equals_syntax() {
        let cmd = parse_args(&vec_str(&[
            "check",
            "./dist/index.html",
            "--min-score",
            "0.92",
            "--max-faults=15",
            "--grid",
            "8",
            "--viewports",
            "1440x900,mobile",
            "--config",
            "ci.trench.toml",
            "--format=json",
            "--out",
            "report.json",
        ]))
        .expect("full check options");

        assert_eq!(
            cmd,
            CliCommand::Check(CheckOptions {
                target: "./dist/index.html".to_string(),
                min_score: Some(0.92),
                max_faults: Some(15),
                grid_px: Some(8.0),
                viewports: Some(vec![
                    ViewportSpec::new("1440x900", 1440, 900),
                    ViewportSpec::new("mobile", 390, 844),
                ]),
                config_path: Some("ci.trench.toml".to_string()),
                format: OutputFormat::Json,
                out_path: Some("report.json".to_string()),
            })
        );
    }

    #[test]
    fn parses_check_json_shorthand_before_target() {
        let cmd = parse_args(&vec_str(&["check", "--json", "https://example.com"]))
            .expect("json shorthand");
        match cmd {
            CliCommand::Check(opts) => {
                assert_eq!(opts.target, "https://example.com");
                assert_eq!(opts.format, OutputFormat::Json);
            }
            other => panic!("unexpected command: {other:?}"),
        }
    }

    #[test]
    fn parses_diff_subcommand_compact_and_json() {
        let compact = parse_args(&vec_str(&["diff", "before.json", "after.json"])).expect("diff");
        assert_eq!(
            compact,
            CliCommand::Diff(DiffOptions {
                before_path: "before.json".to_string(),
                after_target: "after.json".to_string(),
                config_path: None,
                viewports: None,
                grid_px: None,
                max_faults: None,
                format: OutputFormat::Compact,
                out_path: None,
            })
        );

        let json = parse_args(&vec_str(&[
            "diff",
            "baseline.json",
            "http://localhost:5173",
            "--format",
            "json",
            "--out",
            "diff.json",
        ]))
        .expect("diff json");
        match json {
            CliCommand::Diff(opts) => {
                assert_eq!(opts.before_path, "baseline.json");
                assert_eq!(opts.after_target, "http://localhost:5173");
                assert_eq!(opts.format, OutputFormat::Json);
                assert_eq!(opts.out_path.as_deref(), Some("diff.json"));
            }
            other => panic!("unexpected command: {other:?}"),
        }
    }

    #[test]
    fn parses_named_and_preset_viewports_specifications() {
        let vps = parse_viewports_spec("desktop,tablet,custom:1920x1080,390x844")
            .expect("valid viewports");
        assert_eq!(vps.len(), 4);
        assert_eq!(vps[0], ViewportSpec::new("desktop", 1280, 800));
        assert_eq!(vps[1], ViewportSpec::new("tablet", 768, 1024));
        assert_eq!(vps[2], ViewportSpec::new("custom", 1920, 1080));
        assert_eq!(vps[3], ViewportSpec::new("mobile", 390, 844));
    }

    #[test]
    fn rejects_out_of_range_min_score_and_non_positive_grid() {
        assert!(parse_args(&vec_str(&["check", "index.html", "--min-score", "1.2"])).is_err());
        assert!(parse_args(&vec_str(&["check", "index.html", "--min-score", "-0.1"])).is_err());
        assert!(parse_args(&vec_str(&["check", "index.html", "--grid", "0"])).is_err());
        assert!(parse_args(&vec_str(&["check", "index.html", "--grid", "-4"])).is_err());
    }

    #[test]
    fn rejects_invalid_viewports_and_format_values() {
        assert!(parse_args(&vec_str(&["check", "index.html", "--viewports", "0x800"])).is_err());
        assert!(parse_args(&vec_str(&["check", "index.html", "--viewports", "wide"])).is_err());
        assert!(parse_args(&vec_str(&["check", "index.html", "--format", "yaml"])).is_err());
    }

    #[test]
    fn rejects_missing_targets_unknown_flags_and_unknown_subcommands() {
        assert!(parse_args(&vec_str(&["check"])).is_err());
        assert!(parse_args(&vec_str(&["diff", "only_before.json"])).is_err());
        assert!(parse_args(&vec_str(&["check", "index.html", "--unknown"])).is_err());
        assert!(parse_args(&vec_str(&["check", "index.html", "--min-score"])).is_err());
        assert!(parse_args(&vec_str(&["serve"])).is_err());
    }

    #[test]
    fn parses_catalog_and_compose_subcommands() {
        let cat = parse_args(&vec_str(&["catalog", "--tag", "pop", "--json"])).expect("catalog");
        assert_eq!(
            cat,
            CliCommand::Catalog(CatalogOptions {
                tag: Some("pop".to_string()),
                format: OutputFormat::Json,
                out_path: None,
            })
        );

        let comp = parse_args(&vec_str(&[
            "compose",
            "spec.json",
            "--tag=editorial",
            "--out",
            "dist/page.html",
            "--verify",
            "--min-score",
            "0.95",
        ]))
        .expect("compose");
        assert_eq!(
            comp,
            CliCommand::Compose(ComposeOptions {
                spec_path: "spec.json".to_string(),
                out_path: Some("dist/page.html".to_string()),
                pack: None,
                tag: Some("editorial".to_string()),
                verify: true,
                min_score: Some(0.95),
                max_faults: None,
                grid_px: None,
                viewports: None,
                config_path: None,
                format: OutputFormat::Compact,
            })
        );
    }
}
