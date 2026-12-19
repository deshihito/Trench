pub mod capture;
pub mod config;
pub mod ir;
pub mod json;
pub mod metrics;
pub mod spatial;

use crate::config::TrenchConfig;
use crate::ir::{EvaluationReport, NormalizedViewport, TrenchVectorOutcomes, ViewportSnapshot};

pub fn evaluate_snapshots(
    target_source: &str,
    snapshots: &[ViewportSnapshot],
    config: &TrenchConfig,
) -> EvaluationReport {
    let normalized: Vec<NormalizedViewport> = snapshots
        .iter()
        .map(spatial::normalize::normalize_viewport)
        .collect();

    let outcomes = TrenchVectorOutcomes {
        collision_free: metrics::collision::evaluate(&normalized, config),
        alignment: metrics::alignment::evaluate(&normalized, config),
        rhythm_consistency: metrics::rhythm::evaluate(&normalized, config),
        visual_hierarchy: metrics::hierarchy::evaluate(&normalized, config),
        density_balance: metrics::density::evaluate(&normalized, config),
        legibility_affordance: metrics::legibility::evaluate(&normalized, config),
        responsive_stability: metrics::responsive::evaluate(&normalized, config),
    };

    metrics::aggregate::compute_report(target_source, &normalized, &outcomes, config)
}

pub fn evaluate_target(input: &str, config: &TrenchConfig) -> Result<EvaluationReport, String> {
    let url = capture::loader::resolve_target_to_url(input)?;
    let snapshots = capture::cdp::capture_viewports(&url, config)?;
    Ok(evaluate_snapshots(input, &snapshots, config))
}

pub mod compose;
