mod args;
mod format;

fn main() {
    let raw_args: Vec<String> = std::env::args().skip(1).collect();
    match args::parse_args(&raw_args) {
        Ok(args::CliCommand::Help) => {
            println!("trench 0.1.0 - Deterministic spatial UI layout evaluator");
        }
        Ok(args::CliCommand::Version) => {
            println!("trench 0.1.0");
        }
        Ok(args::CliCommand::Check {
            target,
            min_score,
            max_faults,
            format,
        }) => {
            let cfg = trench_core::config::TrenchConfig {
                min_overall_score: min_score,
                max_faults,
                ..Default::default()
            };
            match trench_core::evaluate_target(&target, &cfg) {
                Ok(rep) => {
                    match format {
                        args::OutputFormat::Compact => {
                            println!("{}", format::format_report_compact(&rep));
                        }
                        args::OutputFormat::Json => {
                            println!("{}", rep.to_json());
                        }
                    }
                    if rep.overall < cfg.min_overall_score {
                        std::process::exit(1);
                    }
                }
                Err(e) => {
                    eprintln!("error: {e}");
                    std::process::exit(2);
                }
            }
        }
        Ok(args::CliCommand::Diff {
            before_path,
            after_target,
            format,
        }) => {
            let Ok(before_raw) = std::fs::read_to_string(&before_path) else {
                eprintln!("error: failed to read {before_path}");
                std::process::exit(2);
            };
            let Ok(before_rep) = trench_core::ir::EvaluationReport::from_json(&before_raw) else {
                eprintln!("error: invalid JSON in {before_path}");
                std::process::exit(2);
            };
            let Ok(after_raw) = std::fs::read_to_string(&after_target) else {
                eprintln!("error: failed to read {after_target}");
                std::process::exit(2);
            };
            let Ok(after_rep) = trench_core::ir::EvaluationReport::from_json(&after_raw) else {
                eprintln!("error: invalid JSON in {after_target}");
                std::process::exit(2);
            };
            let diff = trench_core::metrics::aggregate::diff_reports(&before_rep, &after_rep);
            match format {
                args::OutputFormat::Compact => println!("{}", format::format_diff_compact(&diff)),
                args::OutputFormat::Json => println!("{}", diff.to_json()),
            }
            if diff.has_regression {
                std::process::exit(1);
            }
        }
        Err(e) => {
            eprintln!("error: {e}");
            std::process::exit(2);
        }
    }
}
