use crate::config::ViewportSpec;
use crate::json::JsonValue;

pub fn round2(v: f64) -> f64 {
    (v.clamp(0.0, 1.0) * 100.0).round() / 100.0
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rgba {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: f64,
}

impl Rgba {
    pub const TRANSPARENT: Self = Self {
        r: 0,
        g: 0,
        b: 0,
        a: 0.0,
    };
    pub const WHITE: Self = Self {
        r: 255,
        g: 255,
        b: 255,
        a: 1.0,
    };
    pub const BLACK: Self = Self {
        r: 0,
        g: 0,
        b: 0,
        a: 1.0,
    };

    pub fn from_css_str(raw: &str) -> Option<Self> {
        let s = raw.trim().to_ascii_lowercase();
        if s == "transparent" {
            return Some(Self::TRANSPARENT);
        }
        if let Some(hex) = s.strip_prefix('#') {
            if !hex.is_ascii() {
                return None;
            }
            return match hex.len() {
                6 => {
                    let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
                    let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
                    let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
                    Some(Self { r, g, b, a: 1.0 })
                }
                3 => {
                    let r = u8::from_str_radix(&hex[0..1], 16).ok()? * 17;
                    let g = u8::from_str_radix(&hex[1..2], 16).ok()? * 17;
                    let b = u8::from_str_radix(&hex[2..3], 16).ok()? * 17;
                    Some(Self { r, g, b, a: 1.0 })
                }
                _ => None,
            };
        }
        let inner = s
            .strip_prefix("rgba(")
            .or_else(|| s.strip_prefix("rgb("))?
            .strip_suffix(')')?;
        let parts: Vec<&str> = inner.split(',').map(|p| p.trim()).collect();
        if parts.len() < 3 {
            return None;
        }
        let r = parts[0].parse::<f64>().ok()?.clamp(0.0, 255.0) as u8;
        let g = parts[1].parse::<f64>().ok()?.clamp(0.0, 255.0) as u8;
        let b = parts[2].parse::<f64>().ok()?.clamp(0.0, 255.0) as u8;
        let a = if parts.len() >= 4 {
            parts[3].parse::<f64>().ok()?.clamp(0.0, 1.0)
        } else {
            1.0
        };
        Some(Self { r, g, b, a })
    }

    pub fn composite_over(&self, bg: &Self) -> Self {
        let a = self.a.clamp(0.0, 1.0);
        let out_a = a + bg.a * (1.0 - a);
        if out_a <= 1e-9 {
            return Self::TRANSPARENT;
        }
        let blend = |fg_c: u8, bg_c: u8| -> u8 {
            let v = (fg_c as f64 * a + bg_c as f64 * bg.a * (1.0 - a)) / out_a;
            v.round().clamp(0.0, 255.0) as u8
        };
        Self {
            r: blend(self.r, bg.r),
            g: blend(self.g, bg.g),
            b: blend(self.b, bg.b),
            a: out_a,
        }
    }

    pub fn relative_luminance(&self) -> f64 {
        let chan = |c: u8| -> f64 {
            let v = c as f64 / 255.0;
            if v <= 0.03928 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * chan(self.r) + 0.7152 * chan(self.g) + 0.0722 * chan(self.b)
    }

    pub fn contrast_ratio(&self, other: &Self) -> f64 {
        let l1 = self.relative_luminance();
        let l2 = other.relative_luminance();
        let (hi, lo) = if l1 >= l2 { (l1, l2) } else { (l2, l1) };
        (hi + 0.05) / (lo + 0.05)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RectF64 {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl RectF64 {
    pub fn new(x: f64, y: f64, width: f64, height: f64) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    pub fn right(&self) -> f64 {
        self.x + self.width
    }

    pub fn bottom(&self) -> f64 {
        self.y + self.height
    }

    pub fn center_x(&self) -> f64 {
        self.x + self.width * 0.5
    }

    pub fn center_y(&self) -> f64 {
        self.y + self.height * 0.5
    }

    pub fn area(&self) -> f64 {
        self.width.max(0.0) * self.height.max(0.0)
    }

    pub fn intersection(&self, other: &Self) -> Option<Self> {
        let x1 = self.x.max(other.x);
        let y1 = self.y.max(other.y);
        let x2 = self.right().min(other.right());
        let y2 = self.bottom().min(other.bottom());
        if x2 > x1 && y2 > y1 {
            Some(Self::new(x1, y1, x2 - x1, y2 - y1))
        } else {
            None
        }
    }

    pub fn contains_rect(&self, other: &Self) -> bool {
        other.x >= self.x - 0.5
            && other.y >= self.y - 0.5
            && other.right() <= self.right() + 0.5
            && other.bottom() <= self.bottom() + 0.5
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OverflowMode {
    Visible,
    Hidden,
    Clip,
    Scroll,
    Auto,
}

impl OverflowMode {
    pub fn from_css(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "hidden" => Self::Hidden,
            "clip" => Self::Clip,
            "scroll" => Self::Scroll,
            "auto" => Self::Auto,
            _ => Self::Visible,
        }
    }

    pub fn clips_content(&self) -> bool {
        matches!(self, Self::Hidden | Self::Clip | Self::Scroll | Self::Auto)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PositionMode {
    Static,
    Relative,
    Absolute,
    Fixed,
    Sticky,
}

impl PositionMode {
    pub fn from_css(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "relative" => Self::Relative,
            "absolute" => Self::Absolute,
            "fixed" => Self::Fixed,
            "sticky" => Self::Sticky,
            _ => Self::Static,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ComputedStyleSubset {
    pub display: String,
    pub visibility: String,
    pub opacity: f64,
    pub position: PositionMode,
    pub z_index: i32,
    pub overflow_x: OverflowMode,
    pub overflow_y: OverflowMode,
    pub font_size_px: f64,
    pub font_weight: u16,
    pub line_height_px: f64,
    pub color: Rgba,
    pub background_color: Rgba,
    pub padding_top: f64,
    pub padding_right: f64,
    pub padding_bottom: f64,
    pub padding_left: f64,
    pub gap_px: f64,
}

impl Default for ComputedStyleSubset {
    fn default() -> Self {
        Self {
            display: "block".to_string(),
            visibility: "visible".to_string(),
            opacity: 1.0,
            position: PositionMode::Static,
            z_index: 0,
            overflow_x: OverflowMode::Visible,
            overflow_y: OverflowMode::Visible,
            font_size_px: 16.0,
            font_weight: 400,
            line_height_px: 24.0,
            color: Rgba::BLACK,
            background_color: Rgba::TRANSPARENT,
            padding_top: 0.0,
            padding_right: 0.0,
            padding_bottom: 0.0,
            padding_left: 0.0,
            gap_px: 0.0,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct TextBoxRect {
    pub bounds: RectF64,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DomNodeSnapshot {
    pub node_id: usize,
    pub parent_id: Option<usize>,
    pub tag_name: String,
    pub id_attr: Option<String>,
    pub classes: Vec<String>,
    pub test_id: Option<String>,
    pub role: Option<String>,
    pub href: Option<String>,
    pub text_content: String,
    pub bounds: RectF64,
    pub scroll_width: f64,
    pub scroll_height: f64,
    pub client_width: f64,
    pub client_height: f64,
    pub paint_order: usize,
    pub style: ComputedStyleSubset,
    pub text_boxes: Vec<TextBoxRect>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ViewportSnapshot {
    pub viewport: ViewportSpec,
    pub doc_scroll_width: f64,
    pub doc_scroll_height: f64,
    pub nodes: Vec<DomNodeSnapshot>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct NormalizedNode {
    pub node_id: usize,
    pub parent_id: Option<usize>,
    pub selector: String,
    pub tag_name: String,
    pub role: Option<String>,
    pub is_interactive: bool,
    pub text_content: String,
    pub bounds: RectF64,
    pub clip_bounds: Option<RectF64>,
    pub scroll_width: f64,
    pub scroll_height: f64,
    pub client_width: f64,
    pub client_height: f64,
    pub paint_order: usize,
    pub effective_bg: Rgba,
    pub style: ComputedStyleSubset,
    pub text_boxes: Vec<TextBoxRect>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct NormalizedViewport {
    pub viewport: ViewportSpec,
    pub doc_scroll_width: f64,
    pub doc_scroll_height: f64,
    pub nodes: Vec<NormalizedNode>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DimensionKey {
    CollisionFree,
    Alignment,
    RhythmConsistency,
    VisualHierarchy,
    DensityBalance,
    LegibilityAffordance,
    ResponsiveStability,
}

impl DimensionKey {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::CollisionFree => "collision_free",
            Self::Alignment => "alignment",
            Self::RhythmConsistency => "rhythm_consistency",
            Self::VisualHierarchy => "visual_hierarchy",
            Self::DensityBalance => "density_balance",
            Self::LegibilityAffordance => "legibility_affordance",
            Self::ResponsiveStability => "responsive_stability",
        }
    }

    pub fn from_str_key(s: &str) -> Option<Self> {
        match s {
            "collision_free" => Some(Self::CollisionFree),
            "alignment" => Some(Self::Alignment),
            "rhythm_consistency" => Some(Self::RhythmConsistency),
            "visual_hierarchy" => Some(Self::VisualHierarchy),
            "density_balance" => Some(Self::DensityBalance),
            "legibility_affordance" => Some(Self::LegibilityAffordance),
            "responsive_stability" => Some(Self::ResponsiveStability),
            _ => None,
        }
    }

    pub fn all() -> [Self; 7] {
        [
            Self::CollisionFree,
            Self::Alignment,
            Self::RhythmConsistency,
            Self::VisualHierarchy,
            Self::DensityBalance,
            Self::LegibilityAffordance,
            Self::ResponsiveStability,
        ]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    Error,
    Warn,
    Info,
}

impl Severity {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Error => "error",
            Self::Warn => "warn",
            Self::Info => "info",
        }
    }

    pub fn from_str_key(s: &str) -> Option<Self> {
        match s {
            "error" => Some(Self::Error),
            "warn" => Some(Self::Warn),
            "info" => Some(Self::Info),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct TrenchVector {
    pub collision_free: f64,
    pub alignment: f64,
    pub rhythm_consistency: f64,
    pub visual_hierarchy: f64,
    pub density_balance: f64,
    pub legibility_affordance: f64,
    pub responsive_stability: f64,
}

impl TrenchVector {
    pub fn perfect() -> Self {
        Self {
            collision_free: 1.0,
            alignment: 1.0,
            rhythm_consistency: 1.0,
            visual_hierarchy: 1.0,
            density_balance: 1.0,
            legibility_affordance: 1.0,
            responsive_stability: 1.0,
        }
    }

    pub fn normalized(&self) -> Self {
        Self {
            collision_free: round2(self.collision_free),
            alignment: round2(self.alignment),
            rhythm_consistency: round2(self.rhythm_consistency),
            visual_hierarchy: round2(self.visual_hierarchy),
            density_balance: round2(self.density_balance),
            legibility_affordance: round2(self.legibility_affordance),
            responsive_stability: round2(self.responsive_stability),
        }
    }

    pub fn get(&self, dim: DimensionKey) -> f64 {
        match dim {
            DimensionKey::CollisionFree => self.collision_free,
            DimensionKey::Alignment => self.alignment,
            DimensionKey::RhythmConsistency => self.rhythm_consistency,
            DimensionKey::VisualHierarchy => self.visual_hierarchy,
            DimensionKey::DensityBalance => self.density_balance,
            DimensionKey::LegibilityAffordance => self.legibility_affordance,
            DimensionKey::ResponsiveStability => self.responsive_stability,
        }
    }

    pub fn to_json_value(&self) -> JsonValue {
        let n = self.normalized();
        JsonValue::Object(vec![
            ("collision_free".into(), JsonValue::Number(n.collision_free)),
            ("alignment".into(), JsonValue::Number(n.alignment)),
            (
                "rhythm_consistency".into(),
                JsonValue::Number(n.rhythm_consistency),
            ),
            (
                "visual_hierarchy".into(),
                JsonValue::Number(n.visual_hierarchy),
            ),
            (
                "density_balance".into(),
                JsonValue::Number(n.density_balance),
            ),
            (
                "legibility_affordance".into(),
                JsonValue::Number(n.legibility_affordance),
            ),
            (
                "responsive_stability".into(),
                JsonValue::Number(n.responsive_stability),
            ),
        ])
    }

    pub fn from_json_value(v: &JsonValue) -> Result<Self, String> {
        let req = |k: &str| -> Result<f64, String> {
            v.get(k)
                .and_then(JsonValue::as_f64)
                .ok_or_else(|| format!("missing vector dimension '{k}'"))
        };
        Ok(Self {
            collision_free: req("collision_free")?,
            alignment: req("alignment")?,
            rhythm_consistency: req("rhythm_consistency")?,
            visual_hierarchy: req("visual_hierarchy")?,
            density_balance: req("density_balance")?,
            legibility_affordance: req("legibility_affordance")?,
            responsive_stability: req("responsive_stability")?,
        }
        .normalized())
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct SpatialFault {
    pub dim: DimensionKey,
    pub viewport: String,
    pub severity: Severity,
    pub targets: Vec<String>,
    pub metric: String,
    pub actual: f64,
    pub expected: f64,
    pub hint: String,
}

impl SpatialFault {
    pub fn fingerprint(&self) -> String {
        format!(
            "{}|{}|{}|{}",
            self.dim.as_str(),
            self.viewport,
            self.metric,
            self.targets.join(",")
        )
    }

    pub fn to_json_value(&self) -> JsonValue {
        JsonValue::Object(vec![
            ("dim".into(), JsonValue::Str(self.dim.as_str().to_string())),
            ("viewport".into(), JsonValue::Str(self.viewport.clone())),
            (
                "severity".into(),
                JsonValue::Str(self.severity.as_str().to_string()),
            ),
            (
                "targets".into(),
                JsonValue::Array(self.targets.iter().cloned().map(JsonValue::Str).collect()),
            ),
            ("metric".into(), JsonValue::Str(self.metric.clone())),
            (
                "actual".into(),
                JsonValue::Number((self.actual * 100.0).round() / 100.0),
            ),
            (
                "expected".into(),
                JsonValue::Number((self.expected * 100.0).round() / 100.0),
            ),
            ("hint".into(), JsonValue::Str(self.hint.clone())),
        ])
    }

    pub fn from_json_value(v: &JsonValue) -> Result<Self, String> {
        let dim_str = v
            .get("dim")
            .and_then(JsonValue::as_str)
            .ok_or("missing fault.dim")?;
        let dim = DimensionKey::from_str_key(dim_str).ok_or("unknown fault.dim")?;
        let sev_str = v
            .get("severity")
            .and_then(JsonValue::as_str)
            .ok_or("missing fault.severity")?;
        let severity = Severity::from_str_key(sev_str).ok_or("unknown fault.severity")?;
        let targets = v
            .get("targets")
            .and_then(JsonValue::as_array)
            .ok_or("missing fault.targets")?
            .iter()
            .filter_map(JsonValue::as_str)
            .map(ToString::to_string)
            .collect();
        Ok(Self {
            dim,
            viewport: v
                .get("viewport")
                .and_then(JsonValue::as_str)
                .unwrap_or("")
                .to_string(),
            severity,
            targets,
            metric: v
                .get("metric")
                .and_then(JsonValue::as_str)
                .unwrap_or("")
                .to_string(),
            actual: v.get("actual").and_then(JsonValue::as_f64).unwrap_or(0.0),
            expected: v.get("expected").and_then(JsonValue::as_f64).unwrap_or(0.0),
            hint: v
                .get("hint")
                .and_then(JsonValue::as_str)
                .unwrap_or("")
                .to_string(),
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct MetricOutcome {
    pub score: f64,
    pub faults: Vec<SpatialFault>,
}

impl MetricOutcome {
    pub fn clean() -> Self {
        Self {
            score: 1.0,
            faults: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct TrenchVectorOutcomes {
    pub collision_free: MetricOutcome,
    pub alignment: MetricOutcome,
    pub rhythm_consistency: MetricOutcome,
    pub visual_hierarchy: MetricOutcome,
    pub density_balance: MetricOutcome,
    pub legibility_affordance: MetricOutcome,
    pub responsive_stability: MetricOutcome,
}

#[derive(Debug, Clone, PartialEq)]
pub struct EvaluationReport {
    pub target_source: String,
    pub overall: f64,
    pub vector: TrenchVector,
    pub faults: Vec<SpatialFault>,
}

impl EvaluationReport {
    pub fn to_json(&self) -> String {
        JsonValue::Object(vec![
            (
                "target_source".into(),
                JsonValue::Str(self.target_source.clone()),
            ),
            ("overall".into(), JsonValue::Number(round2(self.overall))),
            ("vector".into(), self.vector.to_json_value()),
            (
                "faults".into(),
                JsonValue::Array(
                    self.faults
                        .iter()
                        .map(SpatialFault::to_json_value)
                        .collect(),
                ),
            ),
        ])
        .stringify()
    }

    pub fn from_json(src: &str) -> Result<Self, String> {
        let val = JsonValue::parse(src)?;
        let target_source = val
            .get("target_source")
            .and_then(JsonValue::as_str)
            .unwrap_or("unknown")
            .to_string();
        let overall = round2(
            val.get("overall")
                .and_then(JsonValue::as_f64)
                .ok_or("missing overall")?,
        );
        let vector = TrenchVector::from_json_value(val.get("vector").ok_or("missing vector")?)?;
        let faults = match val.get("faults").and_then(JsonValue::as_array) {
            Some(arr) => arr
                .iter()
                .map(SpatialFault::from_json_value)
                .collect::<Result<Vec<_>, _>>()?,
            None => Vec::new(),
        };
        Ok(Self {
            target_source,
            overall,
            vector,
            faults,
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct DiffReport {
    pub overall_delta: f64,
    pub dimension_deltas: Vec<(DimensionKey, f64)>,
    pub resolved_faults: Vec<SpatialFault>,
    pub new_faults: Vec<SpatialFault>,
    pub has_regression: bool,
}

impl DiffReport {
    pub fn to_json(&self) -> String {
        let deltas_obj = self
            .dimension_deltas
            .iter()
            .map(|(k, d)| {
                (
                    k.as_str().to_string(),
                    JsonValue::Number((*d * 100.0).round() / 100.0),
                )
            })
            .collect();
        JsonValue::Object(vec![
            (
                "overall_delta".into(),
                JsonValue::Number((self.overall_delta * 100.0).round() / 100.0),
            ),
            ("dimension_deltas".into(), JsonValue::Object(deltas_obj)),
            (
                "resolved_faults".into(),
                JsonValue::Array(
                    self.resolved_faults
                        .iter()
                        .map(SpatialFault::to_json_value)
                        .collect(),
                ),
            ),
            (
                "new_faults".into(),
                JsonValue::Array(
                    self.new_faults
                        .iter()
                        .map(SpatialFault::to_json_value)
                        .collect(),
                ),
            ),
            (
                "has_regression".into(),
                JsonValue::Bool(self.has_regression),
            ),
        ])
        .stringify()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn report_json_roundtrip() {
        let rep = EvaluationReport {
            target_source: "http://localhost:3000".to_string(),
            overall: 0.876,
            vector: TrenchVector::perfect(),
            faults: vec![SpatialFault {
                dim: DimensionKey::Alignment,
                viewport: "1280x800".to_string(),
                severity: Severity::Warn,
                targets: vec![".title".to_string(), ".body".to_string()],
                metric: "left_edge_delta_px".to_string(),
                actual: 4.0,
                expected: 0.0,
                hint: "左端が4pxずれています。".to_string(),
            }],
        };
        let encoded = rep.to_json();
        let decoded = EvaluationReport::from_json(&encoded).expect("roundtrip");
        assert_eq!(decoded.overall, 0.88);
        assert_eq!(decoded.faults.len(), 1);
        assert_eq!(decoded.faults[0].dim, DimensionKey::Alignment);
    }

    #[test]
    fn from_css_str_rejects_multibyte_fullwidth_hex_without_panicking() {
        assert_eq!(Rgba::from_css_str("#ｆｆ"), None);
        assert_eq!(Rgba::from_css_str("#あ"), None);
        assert_eq!(Rgba::from_css_str("#12345g"), None);
    }

    #[test]
    fn wcag_contrast_black_on_white() {
        let ratio = Rgba::BLACK.contrast_ratio(&Rgba::WHITE);
        assert!((ratio - 21.0).abs() < 0.05);
    }
}
