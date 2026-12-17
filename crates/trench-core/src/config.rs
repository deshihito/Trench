#[derive(Debug, Clone, PartialEq)]
pub struct ViewportSpec {
    pub name: String,
    pub width: u32,
    pub height: u32,
}

impl ViewportSpec {
    pub fn new(name: impl Into<String>, width: u32, height: u32) -> Self {
        Self {
            name: name.into(),
            width,
            height,
        }
    }

    pub fn label(&self) -> String {
        format!("{}x{}", self.width, self.height)
    }

    pub fn default_triad() -> Vec<Self> {
        vec![
            Self::new("desktop", 1280, 800),
            Self::new("tablet", 768, 1024),
            Self::new("mobile", 390, 844),
        ]
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct TrenchConfig {
    pub viewports: Vec<ViewportSpec>,
    pub base_grid_px: f64,
    pub min_overall_score: f64,
    pub max_faults: usize,
    pub chrome_binary: Option<String>,
    pub cdp_ws_url: Option<String>,
    pub timeout_ms: u64,
}

impl Default for TrenchConfig {
    fn default() -> Self {
        Self {
            viewports: ViewportSpec::default_triad(),
            base_grid_px: 4.0,
            min_overall_score: 0.85,
            max_faults: 10,
            chrome_binary: None,
            cdp_ws_url: None,
            timeout_ms: 10_000,
        }
    }
}

impl TrenchConfig {
    pub fn from_toml_str(src: &str) -> Result<Self, String> {
        let mut cfg = Self::default();
        for (idx, raw_line) in src.lines().enumerate() {
            let line = raw_line.split('#').next().unwrap_or("").trim();
            if line.is_empty() || line.starts_with('[') {
                continue;
            }
            let Some((k, v)) = line.split_once('=') else {
                return Err(format!("line {}: invalid key=value entry", idx + 1));
            };
            let key = k.trim();
            let val = v.trim().trim_matches('"');
            match key {
                "base_grid_px" => {
                    cfg.base_grid_px = val
                        .parse::<f64>()
                        .map_err(|_| format!("line {}: invalid base_grid_px", idx + 1))?;
                }
                "min_overall_score" => {
                    cfg.min_overall_score = val
                        .parse::<f64>()
                        .map_err(|_| format!("line {}: invalid min_overall_score", idx + 1))?;
                }
                "max_faults" => {
                    cfg.max_faults = val
                        .parse::<usize>()
                        .map_err(|_| format!("line {}: invalid max_faults", idx + 1))?;
                }
                "timeout_ms" => {
                    cfg.timeout_ms = val
                        .parse::<u64>()
                        .map_err(|_| format!("line {}: invalid timeout_ms", idx + 1))?;
                }
                "chrome_binary" if !val.is_empty() => {
                    cfg.chrome_binary = Some(val.to_string());
                }
                "cdp_ws_url" if !val.is_empty() => {
                    cfg.cdp_ws_url = Some(val.to_string());
                }
                _ => {}
            }
        }
        Ok(cfg)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_config_has_three_viewports() {
        let cfg = TrenchConfig::default();
        assert_eq!(cfg.viewports.len(), 3);
        assert_eq!(cfg.viewports[0].label(), "1280x800");
        assert_eq!(cfg.viewports[2].label(), "390x844");
    }

    #[test]
    fn parses_minimal_trench_toml() {
        let toml = "
        # Trench configuration
        base_grid_px = 8.0
        min_overall_score = 0.90
        max_faults = 15
        ";
        let cfg = TrenchConfig::from_toml_str(toml).expect("valid config");
        assert!((cfg.base_grid_px - 8.0).abs() < 1e-9);
        assert!((cfg.min_overall_score - 0.90).abs() < 1e-9);
        assert_eq!(cfg.max_faults, 15);
    }
}
