#[derive(Debug, Clone, PartialEq)]
pub enum OutputFormat {
    Compact,
    Json,
}

#[derive(Debug, Clone, PartialEq)]
pub enum CliCommand {
    Help,
    Version,
    Check {
        target: String,
        min_score: f64,
        max_faults: usize,
        format: OutputFormat,
    },
    Diff {
        before_path: String,
        after_target: String,
        format: OutputFormat,
    },
}

pub fn parse_args(args: &[String]) -> Result<CliCommand, String> {
    if args.is_empty() || matches!(args[0].as_str(), "-h" | "--help" | "help") {
        return Ok(CliCommand::Help);
    }
    if matches!(args[0].as_str(), "-V" | "--version" | "version") {
        return Ok(CliCommand::Version);
    }
    match args[0].as_str() {
        "check" if args.len() >= 2 => Ok(CliCommand::Check {
            target: args[1].clone(),
            min_score: 0.85,
            max_faults: 10,
            format: if args.iter().any(|a| a == "--json") {
                OutputFormat::Json
            } else {
                OutputFormat::Compact
            },
        }),
        "diff" if args.len() >= 3 => Ok(CliCommand::Diff {
            before_path: args[1].clone(),
            after_target: args[2].clone(),
            format: if args.iter().any(|a| a == "--json") {
                OutputFormat::Json
            } else {
                OutputFormat::Compact
            },
        }),
        other => Err(format!("unknown or incomplete subcommand '{other}'")),
    }
}
