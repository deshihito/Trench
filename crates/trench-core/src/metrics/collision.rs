use crate::config::TrenchConfig;
use crate::ir::{MetricOutcome, NormalizedViewport};

pub fn evaluate(_viewports: &[NormalizedViewport], _config: &TrenchConfig) -> MetricOutcome {
    MetricOutcome::clean()
}
