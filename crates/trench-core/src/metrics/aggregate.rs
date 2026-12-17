use std::cmp::Ordering;

use crate::config::TrenchConfig;
use crate::ir::{
    round2, DiffReport, DimensionKey, EvaluationReport, NormalizedViewport, SpatialFault,
    TrenchVector, TrenchVectorOutcomes,
};

/// ボトルネック減衰が発動する最小次元スコア閾値。
pub const BOTTLENECK_THRESHOLD: f64 = 0.75;

/// 単一次元の退行とみなす悪化幅閾値（`-0.03` を超える低下で退行）。
pub const SINGLE_DIM_REGRESSION_LIMIT: f64 = 0.03;

const EPSILON: f64 = 1e-6;

/// 各評価次元の重み（合計 1.00）。
pub fn dimension_weight(dim: DimensionKey) -> f64 {
    match dim {
        DimensionKey::CollisionFree => 0.22,
        DimensionKey::ResponsiveStability => 0.18,
        DimensionKey::Alignment => 0.15,
        DimensionKey::LegibilityAffordance => 0.15,
        DimensionKey::RhythmConsistency => 0.12,
        DimensionKey::VisualHierarchy => 0.10,
        DimensionKey::DensityBalance => 0.08,
    }
}

fn dimension_priority_rank(dim: DimensionKey) -> u8 {
    match dim {
        DimensionKey::CollisionFree => 0,
        DimensionKey::ResponsiveStability => 1,
        DimensionKey::Alignment => 2,
        DimensionKey::LegibilityAffordance => 3,
        DimensionKey::RhythmConsistency => 4,
        DimensionKey::VisualHierarchy => 5,
        DimensionKey::DensityBalance => 6,
    }
}

fn sanitize_score(v: f64) -> f64 {
    if v.is_nan() {
        0.0
    } else {
        v.clamp(0.0, 1.0)
    }
}

fn fault_deviation(fault: &SpatialFault) -> f64 {
    let diff = (fault.actual - fault.expected).abs();
    if diff.is_nan() {
        0.0
    } else {
        diff
    }
}

fn compare_fault_priority(a: &SpatialFault, b: &SpatialFault) -> Ordering {
    a.severity
        .cmp(&b.severity)
        .then_with(|| dimension_priority_rank(a.dim).cmp(&dimension_priority_rank(b.dim)))
        .then_with(|| fault_deviation(b).total_cmp(&fault_deviation(a)))
        .then_with(|| a.fingerprint().cmp(&b.fingerprint()))
        .then_with(|| a.hint.cmp(&b.hint))
}

fn consolidate_and_sort_faults(faults: Vec<SpatialFault>) -> Vec<SpatialFault> {
    let mut merged: Vec<(String, SpatialFault)> = Vec::with_capacity(faults.len());
    for candidate in faults {
        let fp = candidate.fingerprint();
        if let Some((_, existing)) = merged.iter_mut().find(|(k, _)| *k == fp) {
            if compare_fault_priority(&candidate, existing) == Ordering::Less {
                *existing = candidate;
            }
        } else {
            merged.push((fp, candidate));
        }
    }

    let mut deduplicated: Vec<SpatialFault> = merged.into_iter().map(|(_, f)| f).collect();
    deduplicated.sort_by(compare_fault_priority);
    deduplicated
}

fn compute_overall_score(vector: &TrenchVector) -> f64 {
    let weighted_base: f64 = DimensionKey::all()
        .into_iter()
        .map(|dim| dimension_weight(dim) * sanitize_score(vector.get(dim)))
        .sum();

    let physical_min =
        sanitize_score(vector.collision_free).min(sanitize_score(vector.responsive_stability));
    let other_min = [
        DimensionKey::Alignment,
        DimensionKey::LegibilityAffordance,
        DimensionKey::RhythmConsistency,
        DimensionKey::VisualHierarchy,
        DimensionKey::DensityBalance,
    ]
    .into_iter()
    .map(|dim| sanitize_score(vector.get(dim)))
    .fold(1.0_f64, f64::min);

    let physical_multiplier = if physical_min < BOTTLENECK_THRESHOLD {
        let deficit =
            ((BOTTLENECK_THRESHOLD - physical_min) / BOTTLENECK_THRESHOLD).clamp(0.0, 1.0);
        1.0 - 0.90 * deficit.powf(0.45)
    } else {
        1.0
    };

    let other_multiplier = if other_min < BOTTLENECK_THRESHOLD {
        let ratio = (other_min / BOTTLENECK_THRESHOLD).clamp(0.0, 1.0);
        0.50 + 0.50 * ratio.powf(1.5)
    } else {
        1.0
    };

    round2(weighted_base * physical_multiplier * other_multiplier)
}

pub fn compute_report(
    target_source: &str,
    _viewports: &[NormalizedViewport],
    outcomes: &TrenchVectorOutcomes,
    config: &TrenchConfig,
) -> EvaluationReport {
    let vector = TrenchVector {
        collision_free: sanitize_score(outcomes.collision_free.score),
        alignment: sanitize_score(outcomes.alignment.score),
        rhythm_consistency: sanitize_score(outcomes.rhythm_consistency.score),
        visual_hierarchy: sanitize_score(outcomes.visual_hierarchy.score),
        density_balance: sanitize_score(outcomes.density_balance.score),
        legibility_affordance: sanitize_score(outcomes.legibility_affordance.score),
        responsive_stability: sanitize_score(outcomes.responsive_stability.score),
    }
    .normalized();

    let overall = compute_overall_score(&vector);

    let mut raw_faults = Vec::new();
    for list in [
        &outcomes.collision_free.faults,
        &outcomes.alignment.faults,
        &outcomes.rhythm_consistency.faults,
        &outcomes.visual_hierarchy.faults,
        &outcomes.density_balance.faults,
        &outcomes.legibility_affordance.faults,
        &outcomes.responsive_stability.faults,
    ] {
        raw_faults.extend(list.iter().cloned());
    }

    let mut faults = consolidate_and_sort_faults(raw_faults);
    faults.truncate(config.max_faults);

    EvaluationReport {
        target_source: target_source.to_string(),
        overall,
        vector,
        faults,
    }
}

pub fn diff_reports(before: &EvaluationReport, after: &EvaluationReport) -> DiffReport {
    let dimension_deltas: Vec<(DimensionKey, f64)> = DimensionKey::all()
        .into_iter()
        .map(|k| (k, after.vector.get(k) - before.vector.get(k)))
        .collect();

    let before_unique = consolidate_and_sort_faults(before.faults.clone());
    let after_unique = consolidate_and_sort_faults(after.faults.clone());

    let before_fps: Vec<String> = before_unique
        .iter()
        .map(SpatialFault::fingerprint)
        .collect();
    let after_fps: Vec<String> = after_unique.iter().map(SpatialFault::fingerprint).collect();

    let resolved_faults: Vec<SpatialFault> = before_unique
        .into_iter()
        .filter(|f| !after_fps.contains(&f.fingerprint()))
        .collect();

    let new_faults: Vec<SpatialFault> = after_unique
        .into_iter()
        .filter(|f| !before_fps.contains(&f.fingerprint()))
        .collect();

    let overall_delta = after.overall - before.overall;
    let has_single_dim_regression = dimension_deltas
        .iter()
        .any(|&(_, delta)| delta < -(SINGLE_DIM_REGRESSION_LIMIT + EPSILON));
    let has_regression =
        !new_faults.is_empty() || overall_delta < -EPSILON || has_single_dim_regression;

    DiffReport {
        overall_delta,
        dimension_deltas,
        resolved_faults,
        new_faults,
        has_regression,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::{MetricOutcome, Severity};

    fn outcomes_from_scores(
        collision_free: f64,
        responsive_stability: f64,
        alignment: f64,
        legibility_affordance: f64,
        rhythm_consistency: f64,
        visual_hierarchy: f64,
        density_balance: f64,
    ) -> TrenchVectorOutcomes {
        TrenchVectorOutcomes {
            collision_free: MetricOutcome {
                score: collision_free,
                faults: Vec::new(),
            },
            alignment: MetricOutcome {
                score: alignment,
                faults: Vec::new(),
            },
            rhythm_consistency: MetricOutcome {
                score: rhythm_consistency,
                faults: Vec::new(),
            },
            visual_hierarchy: MetricOutcome {
                score: visual_hierarchy,
                faults: Vec::new(),
            },
            density_balance: MetricOutcome {
                score: density_balance,
                faults: Vec::new(),
            },
            legibility_affordance: MetricOutcome {
                score: legibility_affordance,
                faults: Vec::new(),
            },
            responsive_stability: MetricOutcome {
                score: responsive_stability,
                faults: Vec::new(),
            },
        }
    }

    fn make_fault(
        dim: DimensionKey,
        severity: Severity,
        viewport: &str,
        metric: &str,
        targets: &[&str],
        actual: f64,
        expected: f64,
    ) -> SpatialFault {
        SpatialFault {
            dim,
            viewport: viewport.to_string(),
            severity,
            targets: targets.iter().map(|s| (*s).to_string()).collect(),
            metric: metric.to_string(),
            actual,
            expected,
            hint: format!("{metric}: actual={actual}, expected={expected}"),
        }
    }

    #[test]
    fn dimension_weights_sum_to_unity_and_match_spec() {
        let total: f64 = DimensionKey::all().into_iter().map(dimension_weight).sum();
        assert!((total - 1.0).abs() < 1e-12);
        assert_eq!(dimension_weight(DimensionKey::CollisionFree), 0.22);
        assert_eq!(dimension_weight(DimensionKey::ResponsiveStability), 0.18);
        assert_eq!(dimension_weight(DimensionKey::Alignment), 0.15);
        assert_eq!(dimension_weight(DimensionKey::LegibilityAffordance), 0.15);
        assert_eq!(dimension_weight(DimensionKey::RhythmConsistency), 0.12);
        assert_eq!(dimension_weight(DimensionKey::VisualHierarchy), 0.10);
        assert_eq!(dimension_weight(DimensionKey::DensityBalance), 0.08);

        // When all dimensions are >= 0.75, overall equals the exact weighted sum rounded to 2 decimals.
        let outcomes = outcomes_from_scores(0.90, 0.85, 0.88, 0.92, 0.80, 0.85, 0.78);
        let rep = compute_report("test://clean", &[], &outcomes, &TrenchConfig::default());
        // 0.22*0.90 + 0.18*0.85 + 0.15*0.88 + 0.15*0.92 + 0.12*0.80 + 0.10*0.85 + 0.08*0.78 = 0.8644
        assert_eq!(rep.overall, 0.86);
    }

    #[test]
    fn perfect_and_uniform_high_vectors_produce_exact_scores() {
        let cfg = TrenchConfig::default();

        let perfect = outcomes_from_scores(1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0);
        assert_eq!(compute_report("test://p", &[], &perfect, &cfg).overall, 1.0);

        let pass_edge = outcomes_from_scores(0.85, 0.85, 0.85, 0.85, 0.85, 0.85, 0.85);
        assert_eq!(
            compute_report("test://85", &[], &pass_edge, &cfg).overall,
            0.85
        );

        let threshold_edge = outcomes_from_scores(0.75, 0.75, 0.75, 0.75, 0.75, 0.75, 0.75);
        assert_eq!(
            compute_report("test://75", &[], &threshold_edge, &cfg).overall,
            0.75
        );
    }

    #[test]
    fn collision_free_bottleneck_never_passes_085_threshold() {
        let cfg = TrenchConfig::default();
        let mut prev = -1.0;

        for &cf in &[0.0, 0.25, 0.50, 0.65, 0.74] {
            let outcomes = outcomes_from_scores(cf, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0);
            let rep = compute_report("test://collision-slop", &[], &outcomes, &cfg);
            assert!(
                rep.overall < cfg.min_overall_score,
                "collision_free={cf} must stay below 0.85, got {}",
                rep.overall
            );
            assert!(
                rep.overall >= prev,
                "overall must be monotonic: prev={prev}, curr={}",
                rep.overall
            );
            prev = rep.overall;
        }
    }

    #[test]
    fn responsive_stability_bottleneck_never_passes_085_threshold() {
        let cfg = TrenchConfig::default();
        let mut prev = -1.0;

        for &rs in &[0.0, 0.25, 0.50, 0.65, 0.74] {
            let outcomes = outcomes_from_scores(1.0, rs, 1.0, 1.0, 1.0, 1.0, 1.0);
            let rep = compute_report("test://responsive-slop", &[], &outcomes, &cfg);
            assert!(
                rep.overall < cfg.min_overall_score,
                "responsive_stability={rs} must stay below 0.85, got {}",
                rep.overall
            );
            assert!(
                rep.overall >= prev,
                "overall must be monotonic: prev={prev}, curr={}",
                rep.overall
            );
            prev = rep.overall;
        }
    }

    #[test]
    fn non_physical_dimension_bottleneck_attenuates_less_than_physical() {
        let cfg = TrenchConfig::default();

        let density_low = outcomes_from_scores(1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 0.60);
        let collision_low = outcomes_from_scores(0.60, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0);

        let rep_density = compute_report("test://density", &[], &density_low, &cfg);
        let rep_collision = compute_report("test://collision", &[], &collision_low, &cfg);

        // Pure linear weighted average for density=0.60 would be 0.92 + 0.048 = 0.97; bottleneck attenuates it.
        assert!(rep_density.overall < 0.90);
        assert!(rep_collision.overall < rep_density.overall);
    }

    #[test]
    fn duplicate_fault_fingerprints_are_consolidated_keeping_highest_priority() {
        let mut outcomes = outcomes_from_scores(0.60, 0.90, 0.90, 0.90, 0.90, 0.90, 0.90);
        outcomes.collision_free.faults = vec![
            make_fault(
                DimensionKey::CollisionFree,
                Severity::Warn,
                "1280x800",
                "overlap_area_px2",
                &["#cta", "#badge"],
                18.0,
                0.0,
            ),
            make_fault(
                DimensionKey::CollisionFree,
                Severity::Error,
                "1280x800",
                "overlap_area_px2",
                &["#cta", "#badge"],
                64.0,
                0.0,
            ),
            make_fault(
                DimensionKey::CollisionFree,
                Severity::Error,
                "1280x800",
                "overlap_area_px2",
                &["#cta", "#badge"],
                42.0,
                0.0,
            ),
        ];

        let rep = compute_report("test://dedup", &[], &outcomes, &TrenchConfig::default());
        assert_eq!(rep.faults.len(), 1);
        assert_eq!(rep.faults[0].severity, Severity::Error);
        assert_eq!(rep.faults[0].actual, 64.0);
    }

    #[test]
    fn faults_sort_by_severity_then_dimension_importance_then_deviation() {
        let mut outcomes = outcomes_from_scores(0.60, 0.65, 0.70, 0.70, 0.80, 0.80, 0.75);
        outcomes.density_balance.faults.push(make_fault(
            DimensionKey::DensityBalance,
            Severity::Error,
            "1280x800",
            "crowding_ratio",
            &[".grid"],
            0.95,
            0.65,
        ));
        outcomes.alignment.faults.push(make_fault(
            DimensionKey::Alignment,
            Severity::Error,
            "1280x800",
            "left_edge_delta_px",
            &[".card-a", ".card-b"],
            5.0,
            0.0,
        ));
        outcomes.legibility_affordance.faults.push(make_fault(
            DimensionKey::LegibilityAffordance,
            Severity::Error,
            "390x844",
            "contrast_ratio",
            &[".subtitle"],
            2.0,
            4.5,
        ));
        outcomes.collision_free.faults.push(make_fault(
            DimensionKey::CollisionFree,
            Severity::Error,
            "390x844",
            "overlap_area_px2",
            &["#nav", "#hero"],
            12.0,
            0.0,
        ));
        outcomes.collision_free.faults.push(make_fault(
            DimensionKey::CollisionFree,
            Severity::Error,
            "1280x800",
            "overlap_area_px2",
            &["#modal", "#toast"],
            48.0,
            0.0,
        ));
        outcomes.responsive_stability.faults.push(make_fault(
            DimensionKey::ResponsiveStability,
            Severity::Warn,
            "390x844",
            "horizontal_overflow_px",
            &["html"],
            120.0,
            0.0,
        ));
        outcomes.visual_hierarchy.faults.push(make_fault(
            DimensionKey::VisualHierarchy,
            Severity::Info,
            "1280x800",
            "heading_scale_ratio",
            &["h1", "h2"],
            1.05,
            1.25,
        ));

        let rep = compute_report("test://sort", &[], &outcomes, &TrenchConfig::default());
        assert_eq!(rep.faults.len(), 7);

        // 1-2: Error + CollisionFree sorted by deviation descending (48.0 then 12.0)
        assert_eq!(rep.faults[0].dim, DimensionKey::CollisionFree);
        assert_eq!(rep.faults[0].actual, 48.0);
        assert_eq!(rep.faults[1].dim, DimensionKey::CollisionFree);
        assert_eq!(rep.faults[1].actual, 12.0);
        // 3: Error + Alignment (0.15, rank 2) before LegibilityAffordance (0.15, rank 3)
        assert_eq!(rep.faults[2].dim, DimensionKey::Alignment);
        assert_eq!(rep.faults[3].dim, DimensionKey::LegibilityAffordance);
        // 4: Error + DensityBalance (0.08)
        assert_eq!(rep.faults[4].dim, DimensionKey::DensityBalance);
        // 5: Warn + ResponsiveStability
        assert_eq!(rep.faults[5].severity, Severity::Warn);
        assert_eq!(rep.faults[5].dim, DimensionKey::ResponsiveStability);
        // 6: Info + VisualHierarchy
        assert_eq!(rep.faults[6].severity, Severity::Info);
        assert_eq!(rep.faults[6].dim, DimensionKey::VisualHierarchy);
    }

    #[test]
    fn faults_are_truncated_to_config_max_faults_after_sorting() {
        let mut outcomes = outcomes_from_scores(0.60, 0.70, 0.80, 0.80, 0.80, 0.80, 0.80);
        for i in 0..8 {
            outcomes.alignment.faults.push(make_fault(
                DimensionKey::Alignment,
                Severity::Warn,
                "1280x800",
                "left_edge_delta_px",
                &[&format!("#item-{i}")],
                (i + 1) as f64 * 2.0,
                0.0,
            ));
        }
        outcomes.collision_free.faults.push(make_fault(
            DimensionKey::CollisionFree,
            Severity::Error,
            "390x844",
            "overlap_area_px2",
            &["#btn-a", "#btn-b"],
            30.0,
            0.0,
        ));

        let cfg = TrenchConfig {
            max_faults: 3,
            ..TrenchConfig::default()
        };
        let rep = compute_report("test://truncate", &[], &outcomes, &cfg);
        assert_eq!(rep.faults.len(), 3);
        assert_eq!(rep.faults[0].dim, DimensionKey::CollisionFree);
        assert_eq!(rep.faults[1].actual, 16.0);
        assert_eq!(rep.faults[2].actual, 14.0);
    }

    #[test]
    fn diff_reports_flags_regression_on_new_fault_even_when_overall_improves() {
        let cfg = TrenchConfig::default();
        let before = compute_report(
            "before",
            &[],
            &outcomes_from_scores(0.85, 0.85, 0.85, 0.85, 0.85, 0.85, 0.85),
            &cfg,
        );
        let mut after_outcomes = outcomes_from_scores(0.95, 0.95, 0.95, 0.95, 0.95, 0.95, 0.95);
        after_outcomes.alignment.faults.push(make_fault(
            DimensionKey::Alignment,
            Severity::Warn,
            "768x1024",
            "baseline_delta_px",
            &[".nav-a", ".nav-b"],
            3.0,
            0.0,
        ));
        let after = compute_report("after", &[], &after_outcomes, &cfg);

        let diff = diff_reports(&before, &after);
        assert!(diff.overall_delta > 0.0);
        assert_eq!(diff.new_faults.len(), 1);
        assert!(diff.has_regression);
    }

    #[test]
    fn diff_reports_flags_regression_on_overall_decrease_without_new_faults() {
        let cfg = TrenchConfig::default();
        let before = compute_report(
            "before",
            &[],
            &outcomes_from_scores(0.92, 0.92, 0.92, 0.92, 0.92, 0.92, 0.92),
            &cfg,
        );
        // Each dimension drops by only -0.02 (within -0.03 per dimension), but overall drops 0.92 -> 0.90.
        let after = compute_report(
            "after",
            &[],
            &outcomes_from_scores(0.90, 0.90, 0.90, 0.90, 0.90, 0.90, 0.90),
            &cfg,
        );

        let diff = diff_reports(&before, &after);
        assert!(diff.new_faults.is_empty());
        assert!(diff.overall_delta < 0.0);
        assert!(diff.has_regression);
    }

    #[test]
    fn diff_reports_flags_single_dimension_drop_exceeding_003_even_when_overall_improves() {
        let cfg = TrenchConfig::default();
        let before = compute_report(
            "before",
            &[],
            &outcomes_from_scores(0.85, 0.90, 0.90, 0.90, 0.90, 0.90, 0.90),
            &cfg,
        );
        // collision_free improves +0.10 (raising overall 0.89 -> 0.91), while density_balance drops -0.05 (< -0.03).
        let after = compute_report(
            "after",
            &[],
            &outcomes_from_scores(0.95, 0.90, 0.90, 0.90, 0.90, 0.90, 0.85),
            &cfg,
        );

        let diff = diff_reports(&before, &after);
        assert!(diff.overall_delta > 0.0);
        assert!(diff.new_faults.is_empty());
        assert!(diff.has_regression);
    }

    #[test]
    fn diff_reports_tolerates_exact_003_dip_and_tracks_resolved_faults() {
        let cfg = TrenchConfig::default();
        let mut before_outcomes = outcomes_from_scores(0.85, 0.90, 0.90, 0.90, 0.90, 0.90, 0.90);
        before_outcomes.collision_free.faults.push(make_fault(
            DimensionKey::CollisionFree,
            Severity::Error,
            "390x844",
            "overlap_area_px2",
            &["#cta", "#footer"],
            28.0,
            0.0,
        ));
        let before = compute_report("before", &[], &before_outcomes, &cfg);

        // density_balance dips from 0.90 to 0.87 (exact -0.03, NOT exceeding -0.03), collision_free improves, fault resolved.
        let after = compute_report(
            "after",
            &[],
            &outcomes_from_scores(0.95, 0.90, 0.90, 0.90, 0.90, 0.90, 0.87),
            &cfg,
        );

        let diff = diff_reports(&before, &after);
        assert_eq!(diff.resolved_faults.len(), 1);
        assert!(diff.new_faults.is_empty());
        assert!(diff.overall_delta > 0.0);
        assert!(!diff.has_regression);
    }
}
