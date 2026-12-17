use trench_core::ir::{DiffReport, DimensionKey, EvaluationReport, Severity, SpatialFault};

const SCORE_BAR_WIDTH: usize = 10;

pub fn check_passes_gate(report: &EvaluationReport, min_score: f64) -> bool {
    let has_error_fault = report.faults.iter().any(|f| f.severity == Severity::Error);
    report.overall + 1e-9 >= min_score && !has_error_fault
}

pub fn format_report_compact(report: &EvaluationReport, min_score: f64) -> String {
    let passed = check_passes_gate(report, min_score);
    let gate_label = if passed { "PASS" } else { "FAIL" };

    let error_count = report
        .faults
        .iter()
        .filter(|f| f.severity == Severity::Error)
        .count();
    let warn_count = report
        .faults
        .iter()
        .filter(|f| f.severity == Severity::Warn)
        .count();

    let mut lines = Vec::with_capacity(10 + report.faults.len() * 2);
    lines.push(format!(
        "[{gate_label}] trench check | overall {:.2} (min {:.2}) | errors {error_count}, warns {warn_count} | target: {}",
        report.overall, min_score, report.target_source
    ));

    for dim in DimensionKey::all() {
        let val = report.vector.get(dim).clamp(0.0, 1.0);
        let bar = render_score_bar(val);
        lines.push(format!("  {:<21} [{bar}] {:.2}", dim.as_str(), val));
    }

    if report.faults.is_empty() {
        lines.push("faults: none".to_string());
    } else {
        lines.push(format!("faults ({}):", report.faults.len()));
        for (idx, fault) in report.faults.iter().enumerate() {
            lines.push(format!(
                "  {}. {}",
                idx + 1,
                format_fault_headline(fault, true)
            ));
            let hint = fault.hint.trim();
            if !hint.is_empty() {
                lines.push(format!("     hint: {hint}"));
            }
        }
    }

    lines.join("\n")
}

pub fn format_diff_compact(diff: &DiffReport) -> String {
    let (gate_label, status_label) = if diff.has_regression {
        ("FAIL", "REGRESSION")
    } else if diff.overall_delta > 1e-6 || !diff.resolved_faults.is_empty() {
        ("PASS", "IMPROVED")
    } else {
        ("PASS", "UNCHANGED")
    };

    let overall_delta = clean_zero(diff.overall_delta);
    let mut lines = Vec::new();
    lines.push(format!(
        "[{gate_label}] trench diff ({status_label}) | overall {overall_delta:+.2} | resolved {}, new {}",
        diff.resolved_faults.len(),
        diff.new_faults.len()
    ));

    for dim in DimensionKey::all() {
        let raw_delta = diff
            .dimension_deltas
            .iter()
            .find(|(k, _)| *k == dim)
            .map(|(_, d)| *d)
            .unwrap_or(0.0);
        let delta = clean_zero(raw_delta);
        let marker = if delta > 1e-4 {
            "▲"
        } else if delta < -1e-4 {
            "▼"
        } else {
            "="
        };
        lines.push(format!("  {:<21} {delta:+.2} {marker}", dim.as_str()));
    }

    if !diff.resolved_faults.is_empty() {
        lines.push(format!("resolved ({}):", diff.resolved_faults.len()));
        for fault in &diff.resolved_faults {
            lines.push(format!("  - {}", format_fault_headline(fault, false)));
        }
    }

    if !diff.new_faults.is_empty() {
        lines.push(format!("new ({}):", diff.new_faults.len()));
        for fault in &diff.new_faults {
            lines.push(format!("  + {}", format_fault_headline(fault, true)));
            let hint = fault.hint.trim();
            if !hint.is_empty() {
                lines.push(format!("    hint: {hint}"));
            }
        }
    }

    lines.join("\n")
}

pub fn render_score_bar(score: f64) -> String {
    let clamped = score.clamp(0.0, 1.0);
    let filled = ((clamped * SCORE_BAR_WIDTH as f64).round() as usize).min(SCORE_BAR_WIDTH);
    let empty = SCORE_BAR_WIDTH - filled;
    format!("{}{}", "█".repeat(filled), "░".repeat(empty))
}

fn format_fault_headline(fault: &SpatialFault, include_expected: bool) -> String {
    let sev = match fault.severity {
        Severity::Error => "ERROR",
        Severity::Warn => "WARN",
        Severity::Info => "INFO",
    };
    let targets = if fault.targets.is_empty() {
        "(document)".to_string()
    } else {
        fault.targets.join(", ")
    };
    let vp = if fault.viewport.is_empty() {
        "all"
    } else {
        fault.viewport.as_str()
    };
    if include_expected {
        format!(
            "[{sev}] {} @{vp} {targets} | {}={:.2} (expected {:.2})",
            fault.dim.as_str(),
            fault.metric,
            fault.actual,
            fault.expected
        )
    } else {
        format!(
            "[{sev}] {} @{vp} {targets} | {}={:.2}",
            fault.dim.as_str(),
            fault.metric,
            fault.actual
        )
    }
}

fn clean_zero(val: f64) -> f64 {
    if val.abs() < 0.005 {
        0.0
    } else {
        val
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use trench_core::ir::TrenchVector;

    fn sample_fault(severity: Severity, dim: DimensionKey, target: &str) -> SpatialFault {
        SpatialFault {
            dim,
            viewport: "1280x800".to_string(),
            severity,
            targets: vec![target.to_string()],
            metric: "overlap_area_px2".to_string(),
            actual: 480.0,
            expected: 0.0,
            hint: "余白を確保してください。".to_string(),
        }
    }

    #[test]
    fn score_bar_renders_exact_ten_cell_width() {
        assert_eq!(render_score_bar(1.0), "██████████");
        assert_eq!(render_score_bar(0.0), "░░░░░░░░░░");
        assert_eq!(render_score_bar(0.5), "█████░░░░░");
        assert_eq!(render_score_bar(1.4).chars().count(), 10);
        assert_eq!(render_score_bar(-0.3).chars().count(), 10);
    }

    #[test]
    fn format_report_compact_shows_pass_and_seven_dimension_bars() {
        let report = EvaluationReport {
            target_source: "http://localhost:3000".to_string(),
            overall: 0.96,
            vector: TrenchVector {
                collision_free: 1.0,
                alignment: 0.92,
                rhythm_consistency: 0.95,
                visual_hierarchy: 1.0,
                density_balance: 0.90,
                legibility_affordance: 1.0,
                responsive_stability: 0.95,
            },
            faults: Vec::new(),
        };

        let out = format_report_compact(&report, 0.85);
        assert!(out.starts_with("[PASS] trench check | overall 0.96 (min 0.85)"));
        for dim in DimensionKey::all() {
            assert!(
                out.contains(dim.as_str()),
                "missing dimension {}",
                dim.as_str()
            );
        }
        assert!(out.contains("faults: none"));
    }

    #[test]
    fn format_report_compact_fails_when_below_custom_min_score() {
        let report = EvaluationReport {
            target_source: "./index.html".to_string(),
            overall: 0.88,
            vector: TrenchVector::perfect(),
            faults: vec![sample_fault(
                Severity::Warn,
                DimensionKey::Alignment,
                ".hero-title",
            )],
        };

        assert!(check_passes_gate(&report, 0.85));
        assert!(!check_passes_gate(&report, 0.90));

        let out = format_report_compact(&report, 0.90);
        assert!(out.starts_with("[FAIL] trench check | overall 0.88 (min 0.90)"));
        assert!(out.contains("errors 0, warns 1"));
        assert!(out.contains("[WARN] alignment @1280x800 .hero-title"));
        assert!(out.contains("hint: 余白を確保してください。"));
    }

    #[test]
    fn format_report_compact_fails_when_error_fault_remains_even_above_threshold() {
        let report = EvaluationReport {
            target_source: "./slop.html".to_string(),
            overall: 0.91,
            vector: TrenchVector::perfect(),
            faults: vec![sample_fault(
                Severity::Error,
                DimensionKey::CollisionFree,
                "#cta-btn",
            )],
        };

        assert!(!check_passes_gate(&report, 0.85));
        let out = format_report_compact(&report, 0.85);
        assert!(out.starts_with("[FAIL] trench check"));
        assert!(out.contains("errors 1, warns 0"));
        assert!(out.contains("[ERROR] collision_free @1280x800 #cta-btn"));
    }

    #[test]
    fn format_diff_compact_renders_improvement_and_resolved_faults() {
        let diff = DiffReport {
            overall_delta: 0.14,
            dimension_deltas: vec![
                (DimensionKey::CollisionFree, 0.35),
                (DimensionKey::Alignment, 0.10),
                (DimensionKey::RhythmConsistency, 0.0),
                (DimensionKey::VisualHierarchy, 0.0),
                (DimensionKey::DensityBalance, 0.0),
                (DimensionKey::LegibilityAffordance, 0.0),
                (DimensionKey::ResponsiveStability, 0.0),
            ],
            resolved_faults: vec![sample_fault(
                Severity::Error,
                DimensionKey::CollisionFree,
                "#save-btn",
            )],
            new_faults: Vec::new(),
            has_regression: false,
        };

        let out = format_diff_compact(&diff);
        assert!(
            out.starts_with("[PASS] trench diff (IMPROVED) | overall +0.14 | resolved 1, new 0")
        );
        assert!(out.contains("collision_free        +0.35 ▲"));
        assert!(out.contains("rhythm_consistency    +0.00 ="));
        assert!(out.contains("resolved (1):"));
        assert!(out.contains("- [ERROR] collision_free @1280x800 #save-btn"));
    }

    #[test]
    fn format_diff_compact_renders_regression_and_new_fault_hints() {
        let diff = DiffReport {
            overall_delta: -0.12,
            dimension_deltas: vec![(DimensionKey::CollisionFree, -0.40)],
            resolved_faults: Vec::new(),
            new_faults: vec![sample_fault(
                Severity::Error,
                DimensionKey::CollisionFree,
                "#overlap-card",
            )],
            has_regression: true,
        };

        let out = format_diff_compact(&diff);
        assert!(
            out.starts_with("[FAIL] trench diff (REGRESSION) | overall -0.12 | resolved 0, new 1")
        );
        assert!(out.contains("collision_free        -0.40 ▼"));
        assert!(out.contains("new (1):"));
        assert!(out.contains("+ [ERROR] collision_free @1280x800 #overlap-card"));
        assert!(out.contains("hint: 余白を確保してください。"));
    }

    #[test]
    fn format_diff_compact_normalizes_negative_zero_when_unchanged() {
        let diff = DiffReport {
            overall_delta: -0.0001,
            dimension_deltas: vec![(DimensionKey::Alignment, -0.0002)],
            resolved_faults: Vec::new(),
            new_faults: Vec::new(),
            has_regression: false,
        };

        let out = format_diff_compact(&diff);
        assert!(out.starts_with("[PASS] trench diff (UNCHANGED) | overall +0.00"));
        assert!(!out.contains("-0.00"));
    }
}
