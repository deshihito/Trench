use trench_core::ir::{DiffReport, EvaluationReport};

pub fn format_report_compact(report: &EvaluationReport) -> String {
    format!(
        "Trench overall: {:.2} ({})",
        report.overall, report.target_source
    )
}

pub fn format_diff_compact(diff: &DiffReport) -> String {
    format!("Trench delta: {:+.2}", diff.overall_delta)
}
