use std::collections::{BTreeMap, BTreeSet};

use crate::config::TrenchConfig;
use crate::ir::{
    DimensionKey, MetricOutcome, NormalizedNode, NormalizedViewport, Rgba, Severity, SpatialFault,
};

/// Minimum recommended font-size jump ratio between primary headings (`h1`/`h2`) and body copy.
const MIN_JUMP_RATIO: f64 = 1.18;
/// Minimum font-weight delta that can compensate for a modest size ratio (`< 1.18`).
const MIN_WEIGHT_DIFF: i32 = 200;
/// Maximum allowed distinct rounded `px` font sizes within a single viewport before scale scatter is flagged.
const MAX_COHERENT_FONT_SIZES: usize = 6;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TextRole {
    Heading(u8),
    BodyExplicit,
    BodyGeneral,
    Auxiliary,
}

#[derive(Debug, Clone)]
struct TypographicSample<'a> {
    node: &'a NormalizedNode,
    role: TextRole,
    font_size_px: f64,
    rounded_size_px: i32,
    font_weight: u16,
    contrast_ratio: f64,
    prominence: f64,
}

/// Evaluates the `visual_hierarchy` dimension across all normalized viewports.
///
/// Combines effective `font_size_px`, `font_weight`, and foreground-to-background WCAG
/// luminance contrast into a **Visual Prominence** metric, then checks:
/// 1. Heading monotonicity (`heading_inversion_px`) across `h1`..`h6`.
/// 2. Primary heading-to-body jump ratio (`jump_ratio` >= `1.18` or strong weight/prominence contrast).
/// 3. Typographic scale coherence (`distinct_font_sizes` < `7` rounded pixel sizes per viewport).
pub fn evaluate(viewports: &[NormalizedViewport], _config: &TrenchConfig) -> MetricOutcome {
    if viewports.is_empty() {
        return MetricOutcome::clean();
    }

    let mut all_faults = Vec::new();
    let mut vp_scores = Vec::with_capacity(viewports.len());

    for vp in viewports {
        let (score, mut faults) = evaluate_viewport(vp);
        vp_scores.push(score);
        all_faults.append(&mut faults);
    }

    all_faults.sort_by_key(|f| f.severity);

    let score = if vp_scores.len() == 1 {
        vp_scores[0]
    } else {
        let sum: f64 = vp_scores.iter().sum();
        let mean = sum / (vp_scores.len() as f64);
        let min = vp_scores.iter().copied().fold(1.0_f64, f64::min);
        (0.65 * mean + 0.35 * min).clamp(0.0, 1.0)
    };

    MetricOutcome {
        score,
        faults: all_faults,
    }
}

/// Computes perceptual Visual Prominence in effective typographic pixels from
/// `font_size_px`, `font_weight`, and foreground/background luminance contrast ratio.
pub fn visual_prominence(node: &NormalizedNode) -> (f64, f64) {
    let size = node.style.font_size_px.max(1.0);
    let weight = (node.style.font_weight as f64).clamp(100.0, 900.0);
    let weight_factor = 1.0 + 0.22 * ((weight - 400.0) / 300.0).clamp(-0.6, 1.4);

    let effective_alpha = (node.style.color.a * node.style.opacity).clamp(0.0, 1.0);
    let fg = Rgba {
        r: node.style.color.r,
        g: node.style.color.g,
        b: node.style.color.b,
        a: effective_alpha,
    };
    let bg = if node.effective_bg.a > 0.0 {
        node.effective_bg.composite_over(&Rgba::WHITE)
    } else {
        Rgba::WHITE
    };
    let composited_fg = fg.composite_over(&bg);
    let contrast = composited_fg.contrast_ratio(&bg);

    let contrast_norm = ((contrast - 1.0).max(0.0) / 20.0).clamp(0.0, 1.0);
    let contrast_factor = 0.25 + 0.75 * contrast_norm.powf(0.45);

    let prominence = size * weight_factor * contrast_factor;
    (prominence, contrast)
}

fn evaluate_viewport(vp: &NormalizedViewport) -> (f64, Vec<SpatialFault>) {
    let samples = extract_typographic_samples(vp);
    if samples.len() <= 1 {
        return (1.0, Vec::new());
    }

    let vp_label = vp.viewport.label();
    let mut faults = Vec::new();
    let mut penalty = 0.0;

    penalty += check_heading_monotonicity(&samples, &vp_label, &mut faults);
    penalty += check_jump_ratio(&samples, &vp_label, &mut faults);
    penalty += check_distinct_font_sizes(&samples, &vp_label, &mut faults);

    let score = if penalty <= 0.0 {
        1.0
    } else {
        (-1.2 * penalty).exp().clamp(0.0, 1.0)
    };

    (score, faults)
}

fn extract_typographic_samples(vp: &NormalizedViewport) -> Vec<TypographicSample<'_>> {
    let mut node_by_id: BTreeMap<usize, &NormalizedNode> = BTreeMap::new();
    for node in &vp.nodes {
        node_by_id.insert(node.node_id, node);
    }

    let mut parents_with_text_children: BTreeSet<usize> = BTreeSet::new();
    for node in &vp.nodes {
        if has_raw_text(node) && is_renderable_text_candidate(node) {
            let mut cur = node.parent_id;
            let mut depth = 0;
            while let Some(pid) = cur {
                if depth > 64 {
                    break;
                }
                parents_with_text_children.insert(pid);
                cur = node_by_id.get(&pid).and_then(|p| p.parent_id);
                depth += 1;
            }
        }
    }

    let mut out = Vec::new();
    for node in &vp.nodes {
        if !has_raw_text(node) || !is_renderable_text_candidate(node) {
            continue;
        }

        let tag = node.tag_name.trim().to_ascii_lowercase();

        // Skip inline formatting descendants inside a heading ancestor so heading spans
        // are not misclassified as competing body text.
        if heading_level_for_node(node, &tag).is_none() && has_heading_ancestor(node, &node_by_id) {
            continue;
        }

        // Skip outer layout containers that have no direct `text_boxes` of their own
        // when child elements already represent their text content.
        if is_structural_wrapper_tag(&tag)
            && node.text_boxes.is_empty()
            && parents_with_text_children.contains(&node.node_id)
        {
            continue;
        }

        let role = classify_text_role(node, &tag);
        let rounded_size_px = node.style.font_size_px.round() as i32;
        if rounded_size_px <= 0 {
            continue;
        }
        let (prominence, contrast_ratio) = visual_prominence(node);

        out.push(TypographicSample {
            node,
            role,
            font_size_px: node.style.font_size_px,
            rounded_size_px,
            font_weight: node.style.font_weight,
            contrast_ratio,
            prominence,
        });
    }

    out
}

fn has_raw_text(node: &NormalizedNode) -> bool {
    !node.text_content.trim().is_empty()
        || node.text_boxes.iter().any(|tb| !tb.text.trim().is_empty())
}

fn is_renderable_text_candidate(node: &NormalizedNode) -> bool {
    if node.bounds.width <= 0.0
        || node.bounds.height <= 0.0
        || node.style.font_size_px <= 0.0
        || node.style.opacity <= 0.01
    {
        return false;
    }
    let display = node.style.display.trim().to_ascii_lowercase();
    let visibility = node.style.visibility.trim().to_ascii_lowercase();
    if display == "none" || visibility == "hidden" || visibility == "collapse" {
        return false;
    }
    let tag = node.tag_name.trim().to_ascii_lowercase();
    !matches!(
        tag.as_str(),
        "script"
            | "style"
            | "noscript"
            | "template"
            | "svg"
            | "path"
            | "img"
            | "video"
            | "audio"
            | "canvas"
            | "iframe"
            | "hr"
            | "br"
    )
}

fn is_structural_wrapper_tag(tag: &str) -> bool {
    matches!(
        tag,
        "html"
            | "body"
            | "main"
            | "section"
            | "article"
            | "header"
            | "footer"
            | "nav"
            | "aside"
            | "div"
            | "ul"
            | "ol"
            | "dl"
            | "table"
            | "thead"
            | "tbody"
            | "tfoot"
            | "tr"
            | "form"
            | "fieldset"
            | "figure"
    )
}

fn heading_level_for_node(node: &NormalizedNode, lower_tag: &str) -> Option<u8> {
    match lower_tag {
        "h1" => Some(1),
        "h2" => Some(2),
        "h3" => Some(3),
        "h4" => Some(4),
        "h5" => Some(5),
        "h6" => Some(6),
        _ => {
            if node
                .role
                .as_deref()
                .is_some_and(|r| r.trim().eq_ignore_ascii_case("heading"))
            {
                Some(2)
            } else {
                None
            }
        }
    }
}

fn has_heading_ancestor(
    node: &NormalizedNode,
    node_by_id: &BTreeMap<usize, &NormalizedNode>,
) -> bool {
    let mut cur = node.parent_id;
    let mut depth = 0;
    while let Some(pid) = cur {
        if depth > 64 {
            break;
        }
        let Some(parent) = node_by_id.get(&pid) else {
            break;
        };
        let parent_tag = parent.tag_name.trim().to_ascii_lowercase();
        if heading_level_for_node(parent, &parent_tag).is_some() {
            return true;
        }
        cur = parent.parent_id;
        depth += 1;
    }
    false
}

fn classify_text_role(node: &NormalizedNode, lower_tag: &str) -> TextRole {
    if let Some(level) = heading_level_for_node(node, lower_tag) {
        return TextRole::Heading(level);
    }
    if matches!(
        lower_tag,
        "small" | "figcaption" | "caption" | "sup" | "sub" | "kbd" | "samp"
    ) {
        return TextRole::Auxiliary;
    }
    if matches!(lower_tag, "p" | "li" | "dd" | "blockquote" | "td") {
        return TextRole::BodyExplicit;
    }
    TextRole::BodyGeneral
}

fn check_heading_monotonicity(
    samples: &[TypographicSample<'_>],
    vp_label: &str,
    faults: &mut Vec<SpatialFault>,
) -> f64 {
    let mut by_level: BTreeMap<u8, Vec<&TypographicSample<'_>>> = BTreeMap::new();
    for sample in samples {
        if let TextRole::Heading(level) = sample.role {
            by_level.entry(level).or_default().push(sample);
        }
    }
    if by_level.len() < 2 {
        return 0.0;
    }

    let levels: Vec<u8> = by_level.keys().copied().collect();
    // Record inverted level pairs first so redundant transitive pairs can be suppressed.
    let mut inverted_pairs: BTreeMap<
        (u8, u8),
        (&TypographicSample<'_>, &TypographicSample<'_>, f64, bool),
    > = BTreeMap::new();

    for (i, &u_lvl) in levels.iter().enumerate() {
        let upper_group = &by_level[&u_lvl];
        let upper_min = upper_group
            .iter()
            .copied()
            .min_by(|a, b| a.prominence.total_cmp(&b.prominence))
            .unwrap();

        for &v_lvl in &levels[i + 1..] {
            let lower_group = &by_level[&v_lvl];
            let lower_max = lower_group
                .iter()
                .copied()
                .max_by(|a, b| a.prominence.total_cmp(&b.prominence))
                .unwrap();

            let size_delta = lower_max.font_size_px - upper_min.font_size_px;
            let prom_delta = lower_max.prominence - upper_min.prominence;

            if size_delta > 0.25 {
                inverted_pairs.insert((u_lvl, v_lvl), (upper_min, lower_max, size_delta, true));
            } else if prom_delta > 0.75 && lower_max.prominence > upper_min.prominence * 1.06 {
                inverted_pairs.insert((u_lvl, v_lvl), (upper_min, lower_max, prom_delta, false));
            }
        }
    }

    let mut penalty = 0.0;
    for (&(u_lvl, v_lvl), &(upper, lower, inversion_px, is_size_inversion)) in &inverted_pairs {
        let is_transitive = levels
            .iter()
            .copied()
            .filter(|&m| m > u_lvl && m < v_lvl)
            .any(|m| {
                inverted_pairs.contains_key(&(u_lvl, m)) && inverted_pairs.contains_key(&(m, v_lvl))
            });
        if is_transitive {
            continue;
        }

        let severity = if (is_size_inversion && inversion_px >= 4.0)
            || lower.prominence >= upper.prominence * 1.25
        {
            Severity::Error
        } else {
            Severity::Warn
        };

        let hint = if is_size_inversion {
            format!(
                "見出し階層が逆転しています。上位見出し h{u_lvl}（`{}`: {:.1}px / weight {}）よりも下位見出し h{v_lvl}（`{}`: {:.1}px / weight {}）が {:.1}px 大きく描画されています。h{u_lvl} の `font-size` を拡大するか h{v_lvl} を縮小し、h1 → h6 の単調減少スケールに揃えてください。",
                upper.node.selector,
                upper.font_size_px,
                upper.font_weight,
                lower.node.selector,
                lower.font_size_px,
                lower.font_weight,
                inversion_px,
            )
        } else {
            format!(
                "見出しの視覚的顕著度が逆転しています。上位見出し h{u_lvl}（`{}`: {:.1}px / weight {} / コントラスト比 {:.1}:1）よりも下位見出し h{v_lvl}（`{}`: {:.1}px / weight {} / コントラスト比 {:.1}:1）の方が強く目立っています。上位見出しの `font-weight` や文字色コントラストを高めるか、下位見出しの強調を抑えてください。",
                upper.node.selector,
                upper.font_size_px,
                upper.font_weight,
                upper.contrast_ratio,
                lower.node.selector,
                lower.font_size_px,
                lower.font_weight,
                lower.contrast_ratio,
            )
        };

        faults.push(SpatialFault {
            dim: DimensionKey::VisualHierarchy,
            viewport: vp_label.to_string(),
            severity,
            targets: vec![upper.node.selector.clone(), lower.node.selector.clone()],
            metric: "heading_inversion_px".to_string(),
            actual: inversion_px,
            expected: 0.0,
            hint,
        });

        let ref_px = upper.font_size_px.max(12.0);
        penalty += 0.22 + (0.45 * (inversion_px / ref_px)).min(0.38);
    }

    penalty
}

fn check_jump_ratio(
    samples: &[TypographicSample<'_>],
    vp_label: &str,
    faults: &mut Vec<SpatialFault>,
) -> f64 {
    let explicit_body: Vec<&TypographicSample<'_>> = samples
        .iter()
        .filter(|s| s.role == TextRole::BodyExplicit)
        .collect();

    let body_pool: Vec<&TypographicSample<'_>> = if !explicit_body.is_empty() {
        explicit_body
    } else {
        let non_interactive_general: Vec<&TypographicSample<'_>> = samples
            .iter()
            .filter(|s| s.role == TextRole::BodyGeneral && !s.node.is_interactive)
            .collect();
        if !non_interactive_general.is_empty() {
            non_interactive_general
        } else {
            samples
                .iter()
                .filter(|s| s.role == TextRole::BodyGeneral)
                .collect()
        }
    };

    let headings: Vec<&TypographicSample<'_>> = samples
        .iter()
        .filter(|s| matches!(s.role, TextRole::Heading(_)))
        .collect();

    // Case A: Viewport contains semantic headings AND body text.
    if !headings.is_empty() && !body_pool.is_empty() {
        let body_rep = median_body_sample(&body_pool);
        let body_size = body_rep.font_size_px.max(1.0);
        let body_prom = body_rep.prominence.max(1.0);

        let primary_headings: Vec<&TypographicSample<'_>> = headings
            .iter()
            .copied()
            .filter(|s| matches!(s.role, TextRole::Heading(1 | 2)))
            .collect();

        // Check primary headings (`h1`/`h2`); if absent, check the highest present heading level.
        let target_levels: Vec<u8> = if !primary_headings.is_empty() {
            let mut lvls = Vec::new();
            if primary_headings
                .iter()
                .any(|s| s.role == TextRole::Heading(1))
            {
                lvls.push(1);
            }
            if primary_headings
                .iter()
                .any(|s| s.role == TextRole::Heading(2))
            {
                lvls.push(2);
            }
            lvls
        } else {
            let top_lvl = headings
                .iter()
                .filter_map(|s| match s.role {
                    TextRole::Heading(l) => Some(l),
                    _ => None,
                })
                .min()
                .unwrap();
            vec![top_lvl]
        };

        let mut penalty = 0.0;
        for lvl in target_levels {
            let least_prominent = headings
                .iter()
                .copied()
                .filter(|s| s.role == TextRole::Heading(lvl))
                .min_by(|a, b| a.prominence.total_cmp(&b.prominence))
                .unwrap();

            let size_ratio = least_prominent.font_size_px / body_size;
            let weight_diff = (least_prominent.font_weight as i32) - (body_rep.font_weight as i32);
            let prom_ratio = least_prominent.prominence / body_prom;

            let lacks_jump = size_ratio < 1.0
                || (size_ratio < MIN_JUMP_RATIO
                    && (weight_diff < MIN_WEIGHT_DIFF || prom_ratio < MIN_JUMP_RATIO));

            if lacks_jump {
                let severity = if size_ratio <= 1.05 && weight_diff < MIN_WEIGHT_DIFF {
                    Severity::Error
                } else {
                    Severity::Warn
                };
                let recommended_px = (body_size * if lvl == 1 { 1.5 } else { 1.25 }).ceil();
                let hint = format!(
                    "見出し h{lvl}（`{}`: {:.1}px / weight {}）と本文（`{}`: {:.1}px / weight {}）のジャンプ率が {:.2} 倍と低く、視覚的な強弱が不足しています。見出しの `font-size` を {:.0}px 以上（1.18 倍以上）へ引き上げ、`font-weight: 600`〜`700` を併用して階層差を明確にしてください。",
                    least_prominent.node.selector,
                    least_prominent.font_size_px,
                    least_prominent.font_weight,
                    body_rep.node.selector,
                    body_rep.font_size_px,
                    body_rep.font_weight,
                    size_ratio,
                    recommended_px,
                );

                faults.push(SpatialFault {
                    dim: DimensionKey::VisualHierarchy,
                    viewport: vp_label.to_string(),
                    severity,
                    targets: vec![
                        least_prominent.node.selector.clone(),
                        body_rep.node.selector.clone(),
                    ],
                    metric: "jump_ratio".to_string(),
                    actual: size_ratio,
                    expected: MIN_JUMP_RATIO,
                    hint,
                });

                let deficit = ((MIN_JUMP_RATIO - size_ratio).max(0.0) / 0.18).clamp(0.0, 1.5);
                let base_weight = if lvl == 1 { 0.18 } else { 0.14 };
                let slope_weight = if lvl == 1 { 0.32 } else { 0.24 };
                penalty += base_weight + slope_weight * deficit;
            }
        }
        return penalty;
    }

    // Case B: Headingless multi-block content UI (>= 3 non-interactive text blocks with flat scale).
    let content_blocks: Vec<&TypographicSample<'_>> = samples
        .iter()
        .filter(|s| {
            matches!(s.role, TextRole::BodyExplicit | TextRole::BodyGeneral)
                && !s.node.is_interactive
        })
        .collect();

    if headings.is_empty() && content_blocks.len() >= 3 {
        let body_rep = median_body_sample(&content_blocks);
        let top_sample = content_blocks
            .iter()
            .copied()
            .max_by(|a, b| a.prominence.total_cmp(&b.prominence))
            .unwrap();

        let size_ratio = top_sample.font_size_px / body_rep.font_size_px.max(1.0);
        let weight_diff = (top_sample.font_weight as i32) - (body_rep.font_weight as i32);
        let prom_ratio = top_sample.prominence / body_rep.prominence.max(1.0);

        if size_ratio < MIN_JUMP_RATIO
            && (weight_diff < MIN_WEIGHT_DIFF || prom_ratio < MIN_JUMP_RATIO)
        {
            let recommended_px = (body_rep.font_size_px * 1.35).ceil();
            let targets = if top_sample.node.selector == body_rep.node.selector {
                vec![top_sample.node.selector.clone()]
            } else {
                vec![
                    top_sample.node.selector.clone(),
                    body_rep.node.selector.clone(),
                ]
            };
            let hint = format!(
                "ビューポート内に見出し要素（`h1`〜`h6`）が存在せず、テキスト要素間の最大サイズ比も {:.2} 倍（{:.1}px 対 {:.1}px）と平坦なテキスト塊になっています。セクションタイトルに `h1`/`h2` を導入し、本文に対して {:.0}px 以上（1.18 倍以上）かつ `font-weight: 600` 以上のジャンプ率を設定してください。",
                size_ratio,
                top_sample.font_size_px,
                body_rep.font_size_px,
                recommended_px,
            );

            faults.push(SpatialFault {
                dim: DimensionKey::VisualHierarchy,
                viewport: vp_label.to_string(),
                severity: Severity::Warn,
                targets,
                metric: "jump_ratio".to_string(),
                actual: size_ratio,
                expected: MIN_JUMP_RATIO,
                hint,
            });

            let deficit = ((MIN_JUMP_RATIO - size_ratio).max(0.0) / 0.18).clamp(0.0, 1.5);
            return 0.18 + 0.28 * deficit;
        }
    }

    0.0
}

fn median_body_sample<'a>(pool: &[&'a TypographicSample<'a>]) -> &'a TypographicSample<'a> {
    let mut sorted: Vec<&TypographicSample<'_>> = pool.to_vec();
    sorted.sort_by(|a, b| {
        a.font_size_px
            .total_cmp(&b.font_size_px)
            .then_with(|| a.prominence.total_cmp(&b.prominence))
    });
    sorted[sorted.len() / 2]
}

fn check_distinct_font_sizes(
    samples: &[TypographicSample<'_>],
    vp_label: &str,
    faults: &mut Vec<SpatialFault>,
) -> f64 {
    let mut size_to_selector: BTreeMap<i32, String> = BTreeMap::new();
    for sample in samples {
        size_to_selector
            .entry(sample.rounded_size_px)
            .or_insert_with(|| sample.node.selector.clone());
    }

    let distinct_count = size_to_selector.len();
    if distinct_count <= MAX_COHERENT_FONT_SIZES {
        return 0.0;
    }

    let sizes: Vec<i32> = size_to_selector.keys().copied().collect();
    let one_px_steps = sizes.windows(2).filter(|w| w[1] - w[0] <= 1).count();

    let severity = if distinct_count >= 9 || one_px_steps >= 4 {
        Severity::Error
    } else {
        Severity::Warn
    };

    let size_list = sizes
        .iter()
        .map(|px| format!("{px}px"))
        .collect::<Vec<_>>()
        .join(", ");
    let targets: Vec<String> = size_to_selector.values().take(8).cloned().collect();

    let hint = format!(
        "1ビューポート内に丸め後フォントサイズが {} 種類（{}）散在しており、タイポグラフィスケールが不統一です。`12px / 14px / 16px / 20px / 24px / 32px` などの 4〜6 段階のモジュラースケールへ集約してください。",
        distinct_count, size_list,
    );

    faults.push(SpatialFault {
        dim: DimensionKey::VisualHierarchy,
        viewport: vp_label.to_string(),
        severity,
        targets,
        metric: "distinct_font_sizes".to_string(),
        actual: distinct_count as f64,
        expected: MAX_COHERENT_FONT_SIZES as f64,
        hint,
    });

    let excess = (distinct_count - MAX_COHERENT_FONT_SIZES) as f64;
    (0.14 + 0.06 * (excess - 1.0) + 0.03 * (one_px_steps as f64)).min(0.45)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::ViewportSpec;
    use crate::ir::{ComputedStyleSubset, RectF64};

    fn make_node(
        node_id: usize,
        tag: &str,
        selector: &str,
        text: &str,
        font_size_px: f64,
        font_weight: u16,
        color: Rgba,
    ) -> NormalizedNode {
        NormalizedNode {
            node_id,
            parent_id: None,
            selector: selector.to_string(),
            tag_name: tag.to_string(),
            role: None,
            is_interactive: matches!(tag, "button" | "a" | "input"),
            text_content: text.to_string(),
            bounds: RectF64::new(24.0, (node_id as f64) * 48.0, 480.0, font_size_px * 1.5),
            clip_bounds: None,
            scroll_width: 480.0,
            scroll_height: font_size_px * 1.5,
            client_width: 480.0,
            client_height: font_size_px * 1.5,
            paint_order: node_id,
            effective_bg: Rgba::WHITE,
            style: ComputedStyleSubset {
                font_size_px,
                font_weight,
                line_height_px: font_size_px * 1.5,
                color,
                ..ComputedStyleSubset::default()
            },
            text_boxes: Vec::new(),
        }
    }

    fn with_parent(mut node: NormalizedNode, parent_id: usize) -> NormalizedNode {
        node.parent_id = Some(parent_id);
        node
    }

    fn make_viewport(nodes: Vec<NormalizedNode>) -> NormalizedViewport {
        NormalizedViewport {
            viewport: ViewportSpec::new("desktop", 1280, 800),
            doc_scroll_width: 1280.0,
            doc_scroll_height: 800.0,
            nodes,
        }
    }

    #[test]
    fn clean_modular_typography_hierarchy_scores_one() {
        let vp = make_viewport(vec![
            make_node(
                1,
                "h1",
                "h1.page-title",
                "Spatial Analytics",
                32.0,
                700,
                Rgba::from_css_str("#0f172a").unwrap(),
            ),
            make_node(
                2,
                "h2",
                "h2.section-title",
                "Key Metrics",
                24.0,
                600,
                Rgba::from_css_str("#1e293b").unwrap(),
            ),
            make_node(
                3,
                "h3",
                "h3.card-title",
                "Alignment Score",
                18.0,
                600,
                Rgba::from_css_str("#334155").unwrap(),
            ),
            make_node(
                4,
                "p",
                "p.body-copy",
                "All layout columns snap cleanly to the 8px baseline grid.",
                16.0,
                400,
                Rgba::from_css_str("#334155").unwrap(),
            ),
            make_node(
                5,
                "small",
                "small.caption",
                "Updated 2 minutes ago",
                12.0,
                400,
                Rgba::from_css_str("#64748b").unwrap(),
            ),
        ]);

        let outcome = evaluate(&[vp], &TrenchConfig::default());
        assert!(
            (outcome.score - 1.0).abs() < 1e-9,
            "expected perfect score 1.0, got {}",
            outcome.score
        );
        assert!(outcome.faults.is_empty());
    }

    #[test]
    fn detects_heading_font_size_inversion() {
        let vp = make_viewport(vec![
            make_node(
                1,
                "h1",
                "h1.hero",
                "Small Hero Title",
                20.0,
                700,
                Rgba::BLACK,
            ),
            make_node(
                2,
                "h2",
                "h2.sub",
                "Oversized Subheading",
                28.0,
                700,
                Rgba::BLACK,
            ),
            make_node(
                3,
                "p",
                "p.desc",
                "Standard paragraph body text.",
                15.0,
                400,
                Rgba::BLACK,
            ),
        ]);

        let outcome = evaluate(&[vp], &TrenchConfig::default());
        assert!(outcome.score < 0.75, "unexpected score: {}", outcome.score);
        let inv = outcome
            .faults
            .iter()
            .find(|f| f.metric == "heading_inversion_px")
            .expect("expected heading_inversion_px fault");
        assert_eq!(inv.dim, DimensionKey::VisualHierarchy);
        assert_eq!(inv.severity, Severity::Error);
        assert!((inv.actual - 8.0).abs() < 1e-6);
        assert!((inv.expected - 0.0).abs() < 1e-6);
        assert_eq!(inv.targets, vec!["h1.hero", "h2.sub"]);
        assert!(inv.hint.contains("h1") && inv.hint.contains("h2"));
    }

    #[test]
    fn detects_heading_prominence_inversion_via_weight_and_contrast() {
        let vp = make_viewport(vec![
            make_node(
                1,
                "h2",
                "h2.faint",
                "Muted Thin H2",
                20.0,
                300,
                Rgba::from_css_str("#cbd5e1").unwrap(),
            ),
            make_node(
                2,
                "h3",
                "h3.loud",
                "High-Contrast Bold H3",
                20.0,
                800,
                Rgba::BLACK,
            ),
            make_node(
                3,
                "p",
                "p.body",
                "Body paragraph text.",
                14.0,
                400,
                Rgba::from_css_str("#475569").unwrap(),
            ),
        ]);

        let outcome = evaluate(&[vp], &TrenchConfig::default());
        assert!(outcome.score < 0.80);
        let inv = outcome
            .faults
            .iter()
            .find(|f| f.metric == "heading_inversion_px")
            .expect("expected prominence inversion fault");
        assert!(inv.actual > 5.0);
        assert_eq!(inv.targets, vec!["h2.faint", "h3.loud"]);
    }

    #[test]
    fn detects_low_jump_ratio_on_flat_heading_and_body() {
        let vp = make_viewport(vec![
            make_node(
                1,
                "h1",
                "h1.flat-title",
                "Dashboard Overview",
                16.0,
                400,
                Rgba::BLACK,
            ),
            make_node(
                2,
                "h2",
                "h2.flat-section",
                "Recent Activity",
                16.0,
                500,
                Rgba::BLACK,
            ),
            make_node(
                3,
                "p",
                "p.flat-body",
                "No typographic contrast separates headings from body sentences.",
                16.0,
                400,
                Rgba::BLACK,
            ),
        ]);

        let outcome = evaluate(&[vp], &TrenchConfig::default());
        assert!(
            outcome.score < 0.60,
            "flat text wall should receive a low score, got {}",
            outcome.score
        );
        let jump_faults: Vec<&SpatialFault> = outcome
            .faults
            .iter()
            .filter(|f| f.metric == "jump_ratio")
            .collect();
        assert_eq!(jump_faults.len(), 2);
        assert!((jump_faults[0].actual - 1.0).abs() < 1e-6);
        assert!((jump_faults[0].expected - 1.18).abs() < 1e-6);
        assert!(jump_faults[0].hint.contains("ジャンプ率"));
    }

    #[test]
    fn allows_compact_heading_when_strong_weight_establishes_prominence() {
        let vp = make_viewport(vec![
            make_node(
                1,
                "h2",
                "h2.compact-bold",
                "Compact Card Heading",
                18.0,
                700,
                Rgba::BLACK,
            ),
            make_node(
                2,
                "p",
                "p.card-copy",
                "Card body text with lighter weight and muted gray tone.",
                16.0,
                400,
                Rgba::from_css_str("#475569").unwrap(),
            ),
        ]);

        let outcome = evaluate(&[vp], &TrenchConfig::default());
        assert!((outcome.score - 1.0).abs() < 1e-9);
        assert!(outcome.faults.is_empty());
    }

    #[test]
    fn detects_flat_headingless_text_wall() {
        let vp = make_viewport(vec![
            make_node(
                1,
                "div",
                "div.block-1",
                "Account Settings",
                16.0,
                400,
                Rgba::BLACK,
            ),
            make_node(
                2,
                "div",
                "div.block-2",
                "Manage your billing preferences and notifications.",
                16.0,
                400,
                Rgba::BLACK,
            ),
            make_node(
                3,
                "div",
                "div.block-3",
                "Current plan renews automatically next month.",
                16.0,
                400,
                Rgba::BLACK,
            ),
        ]);

        let outcome = evaluate(&[vp], &TrenchConfig::default());
        assert!(outcome.score < 0.70);
        let fault = outcome
            .faults
            .iter()
            .find(|f| f.metric == "jump_ratio")
            .expect("expected jump_ratio fault on headingless flat text wall");
        assert!((fault.actual - 1.0).abs() < 1e-6);
        assert!((fault.expected - 1.18).abs() < 1e-6);
    }

    #[test]
    fn detects_distinct_font_size_proliferation_at_seven_or_more_sizes() {
        let sizes = [11.0, 12.0, 13.0, 15.0, 16.0, 19.0, 23.0, 29.0];
        let nodes: Vec<NormalizedNode> = sizes
            .iter()
            .enumerate()
            .map(|(idx, &sz)| {
                let tag = if idx == 7 { "h1" } else { "p" };
                make_node(
                    idx + 1,
                    tag,
                    &format!("{tag}.s{}", sz as u32),
                    "Sample text",
                    sz,
                    if idx == 7 { 700 } else { 400 },
                    Rgba::BLACK,
                )
            })
            .collect();

        let outcome = evaluate(&[make_viewport(nodes)], &TrenchConfig::default());
        assert!(outcome.score < 0.85);
        let scatter = outcome
            .faults
            .iter()
            .find(|f| f.metric == "distinct_font_sizes")
            .expect("expected distinct_font_sizes fault");
        assert!((scatter.actual - 8.0).abs() < 1e-6);
        assert!((scatter.expected - 6.0).abs() < 1e-6);
        assert!(scatter.hint.contains("8 種類"));
    }

    #[test]
    fn rounds_subpixel_font_sizes_without_false_proliferation() {
        // Six distinct rounded pixel sizes (12, 14, 16, 20, 24, 32) with subpixel jitter.
        let specs = [
            ("h1", 32.1, 700),
            ("h2", 23.9, 600),
            ("h3", 20.04, 600),
            ("p", 16.1, 400),
            ("p", 15.9, 400),
            ("li", 14.2, 400),
            ("small", 11.8, 400),
        ];
        let nodes: Vec<NormalizedNode> = specs
            .iter()
            .enumerate()
            .map(|(i, &(tag, sz, w))| {
                make_node(
                    i + 1,
                    tag,
                    &format!("{tag}.item-{i}"),
                    "Text sample",
                    sz,
                    w,
                    Rgba::BLACK,
                )
            })
            .collect();

        let outcome = evaluate(&[make_viewport(nodes)], &TrenchConfig::default());
        assert!(
            !outcome
                .faults
                .iter()
                .any(|f| f.metric == "distinct_font_sizes"),
            "6 rounded font sizes should not trigger distinct_font_sizes"
        );
        assert!((outcome.score - 1.0).abs() < 1e-9);
    }

    #[test]
    fn skips_wrapper_containers_and_inline_heading_spans() {
        let vp = make_viewport(vec![
            make_node(
                1,
                "section",
                "section.hero",
                "Welcome Title Body paragraph",
                16.0,
                400,
                Rgba::BLACK,
            ),
            with_parent(
                make_node(2, "h1", "h1.title", "Welcome Title", 36.0, 700, Rgba::BLACK),
                1,
            ),
            with_parent(
                make_node(
                    3,
                    "span",
                    "h1.title > span",
                    "Welcome Title",
                    36.0,
                    700,
                    Rgba::BLACK,
                ),
                2,
            ),
            with_parent(
                make_node(4, "p", "p.lead", "Body paragraph", 16.0, 400, Rgba::BLACK),
                1,
            ),
        ]);

        let outcome = evaluate(&[vp], &TrenchConfig::default());
        assert!((outcome.score - 1.0).abs() < 1e-9);
        assert!(outcome.faults.is_empty());
    }

    #[test]
    fn score_decreases_monotonically_with_accumulating_violations_and_handles_empty() {
        let cfg = TrenchConfig::default();
        assert_eq!(evaluate(&[], &cfg), MetricOutcome::clean());
        assert_eq!(
            evaluate(&[make_viewport(vec![])], &cfg),
            MetricOutcome::clean()
        );

        let clean = make_viewport(vec![
            make_node(1, "h1", "h1", "Hero", 32.0, 700, Rgba::BLACK),
            make_node(2, "p", "p", "Body", 16.0, 400, Rgba::BLACK),
        ]);
        let flat_only = make_viewport(vec![
            make_node(1, "h1", "h1", "Hero", 16.0, 400, Rgba::BLACK),
            make_node(2, "p", "p", "Body", 16.0, 400, Rgba::BLACK),
        ]);
        let flat_and_inverted_and_scattered = make_viewport(vec![
            make_node(1, "h1", "h1", "Hero", 16.0, 400, Rgba::BLACK),
            make_node(2, "h2", "h2", "Sub", 26.0, 700, Rgba::BLACK),
            make_node(3, "p", "p.1", "Body 1", 16.0, 400, Rgba::BLACK),
            make_node(4, "p", "p.2", "Body 2", 15.0, 400, Rgba::BLACK),
            make_node(5, "p", "p.3", "Body 3", 14.0, 400, Rgba::BLACK),
            make_node(6, "p", "p.4", "Body 4", 13.0, 400, Rgba::BLACK),
            make_node(7, "p", "p.5", "Body 5", 12.0, 400, Rgba::BLACK),
            make_node(8, "p", "p.6", "Body 6", 11.0, 400, Rgba::BLACK),
            make_node(9, "p", "p.7", "Body 7", 19.0, 400, Rgba::BLACK),
        ]);

        let s_clean = evaluate(&[clean], &cfg).score;
        let s_flat = evaluate(&[flat_only], &cfg).score;
        let s_slop = evaluate(&[flat_and_inverted_and_scattered], &cfg).score;

        assert!((s_clean - 1.0).abs() < 1e-9);
        assert!(s_clean > s_flat, "expected {s_clean} > {s_flat}");
        assert!(s_flat > s_slop, "expected {s_flat} > {s_slop}");
        assert!((0.0..=1.0).contains(&s_slop));
    }
}
