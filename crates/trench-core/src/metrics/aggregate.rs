use crate::config::TrenchConfig;
use crate::ir::{
    round2, DiffReport, DimensionKey, EvaluationReport, NormalizedViewport, TrenchVector,
    TrenchVectorOutcomes,
};

pub fn compute_report(
    target_source: &str,
    _viewports: &[NormalizedViewport],
    outcomes: &TrenchVectorOutcomes,
    config: &TrenchConfig,
) -> EvaluationReport {
    let vector = TrenchVector {
        collision_free: outcomes.collision_free.score,
        alignment: outcomes.alignment.score,
        rhythm_consistency: outcomes.rhythm_consistency.score,
        visual_hierarchy: outcomes.visual_hierarchy.score,
        density_balance: outcomes.density_balance.score,
        legibility_affordance: outcomes.legibility_affordance.score,
        responsive_stability: outcomes.responsive_stability.score,
    }
    .normalized();

    let overall = round2(
        (vector.collision_free
            + vector.alignment
            + vector.rhythm_consistency
            + vector.visual_hierarchy
            + vector.density_balance
            + vector.legibility_affordance
            + vector.responsive_stability)
            / 7.0,
    );

    let mut faults = Vec::new();
    for list in [
        &outcomes.collision_free.faults,
        &outcomes.alignment.faults,
        &outcomes.rhythm_consistency.faults,
        &outcomes.visual_hierarchy.faults,
        &outcomes.density_balance.faults,
        &outcomes.legibility_affordance.faults,
        &outcomes.responsive_stability.faults,
    ] {
        faults.extend(list.iter().cloned());
    }
    faults.sort_by_key(|f| f.severity);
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
    let before_fps: Vec<String> = before.faults.iter().map(|f| f.fingerprint()).collect();
    let after_fps: Vec<String> = after.faults.iter().map(|f| f.fingerprint()).collect();
    let resolved_faults = before
        .faults
        .iter()
        .filter(|f| !after_fps.contains(&f.fingerprint()))
        .cloned()
        .collect();
    let new_faults: Vec<_> = after
        .faults
        .iter()
        .filter(|f| !before_fps.contains(&f.fingerprint()))
        .cloned()
        .collect();
    let has_regression = !new_faults.is_empty() || after.overall + 1e-6 < before.overall;
    DiffReport {
        overall_delta: after.overall - before.overall,
        dimension_deltas,
        resolved_faults,
        new_faults,
        has_regression,
    }
}
