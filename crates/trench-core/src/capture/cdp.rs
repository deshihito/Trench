use crate::config::TrenchConfig;
use crate::ir::ViewportSnapshot;

pub fn capture_viewports(
    target_url: &str,
    _config: &TrenchConfig,
) -> Result<Vec<ViewportSnapshot>, String> {
    Err(format!("CDP capture stub for {target_url}"))
}
