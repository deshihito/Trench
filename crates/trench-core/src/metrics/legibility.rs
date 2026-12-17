use crate::config::TrenchConfig;
use crate::ir::{
    DimensionKey, MetricOutcome, NormalizedNode, NormalizedViewport, PositionMode, RectF64, Rgba,
    Severity, SpatialFault,
};
use crate::spatial::index::SpatialIndex;
use std::collections::{HashMap, HashSet};

const WCAG_NORMAL_CONTRAST_MIN: f64 = 4.5;
const WCAG_LARGE_CONTRAST_MIN: f64 = 3.0;
const LARGE_TEXT_SIZE_PX: f64 = 24.0;
const LARGE_BOLD_TEXT_SIZE_PX: f64 = 18.66;
const LARGE_BOLD_WEIGHT_MIN: u16 = 700;

const MAX_READABLE_LINE_WIDTH_PX: f64 = 820.0;
const MIN_WRAPPED_LINE_WIDTH_PX: f64 = 56.0;

const MOBILE_VIEWPORT_MAX_WIDTH: u32 = 500;
const MOBILE_HIT_TARGET_MIN_PX: f64 = 40.0;
const DESKTOP_HIT_TARGET_MIN_PX: f64 = 24.0;
const MIN_INTERACTIVE_GAP_PX: f64 = 4.0;

const EPS: f64 = 1e-6;

#[derive(Clone)]
struct WeightedFault {
    fault: SpatialFault,
    deficit_rank: f64,
}

#[derive(Clone, Copy)]
struct VisualLine {
    min_x: f64,
    max_right: f64,
    min_y: f64,
    max_bottom: f64,
    center_y: f64,
}

impl VisualLine {
    fn width(&self) -> f64 {
        (self.max_right - self.min_x).max(0.0)
    }

    fn height(&self) -> f64 {
        (self.max_bottom - self.min_y).max(0.0)
    }
}

/// Trench Vector 第6次元 `legibility_affordance`（WCAG 2.1 実効コントラスト比・最適行長・操作ヒット領域と隣接クリアランス）を評価します。
pub fn evaluate(viewports: &[NormalizedViewport], _config: &TrenchConfig) -> MetricOutcome {
    if viewports.is_empty() {
        return MetricOutcome::clean();
    }

    let mut all_weighted_faults: Vec<WeightedFault> = Vec::new();
    let mut vp_score_sum = 0.0;

    for vp in viewports {
        let (vp_score, vp_faults) = evaluate_viewport(vp);
        vp_score_sum += vp_score;
        all_weighted_faults.extend(vp_faults);
    }

    all_weighted_faults.sort_by(|a, b| {
        a.fault
            .severity
            .cmp(&b.fault.severity)
            .then_with(|| b.deficit_rank.total_cmp(&a.deficit_rank))
            .then_with(|| a.fault.viewport.cmp(&b.fault.viewport))
            .then_with(|| a.fault.metric.cmp(&b.fault.metric))
            .then_with(|| a.fault.targets.cmp(&b.fault.targets))
    });

    let score = if all_weighted_faults.is_empty() {
        1.0
    } else {
        (vp_score_sum / viewports.len() as f64).clamp(0.0, 1.0)
    };

    let faults = all_weighted_faults.into_iter().map(|wf| wf.fault).collect();
    MetricOutcome { score, faults }
}

fn evaluate_viewport(vp: &NormalizedViewport) -> (f64, Vec<WeightedFault>) {
    let vp_label = vp.viewport.label();
    let by_id: HashMap<usize, &NormalizedNode> = vp.nodes.iter().map(|n| (n.node_id, n)).collect();
    let parents_with_text_children = collect_parents_with_text_children(&vp.nodes);

    let mut faults: Vec<WeightedFault> = Vec::new();
    let mut penalty_sum = 0.0;

    // 1. テキストノードの WCAG 2.1 実効コントラスト比 & 行長・潰れ幅検証
    for node in &vp.nodes {
        if !is_evaluatable_text_node(node, &parents_with_text_children) {
            continue;
        }

        if let Some((wf, pen)) = check_wcag_contrast(node, &vp_label) {
            penalty_sum += pen;
            faults.push(wf);
        }

        if let Some((wf, pen)) = check_line_width(node, &vp_label) {
            penalty_sum += pen;
            faults.push(wf);
        }
    }

    // 2. インタラクティブ要素の最小ヒット領域 & 隣接クリアランス検証
    let min_hit_px = if vp.viewport.width < MOBILE_VIEWPORT_MAX_WIDTH {
        MOBILE_HIT_TARGET_MIN_PX
    } else {
        DESKTOP_HIT_TARGET_MIN_PX
    };

    let interactive_nodes: Vec<NormalizedNode> = vp
        .nodes
        .iter()
        .filter(|n| is_interactive_node(n))
        .cloned()
        .collect();

    for node in &interactive_nodes {
        if let Some((wf, pen)) = check_hit_target_size(node, min_hit_px, &vp_label) {
            penalty_sum += pen;
            faults.push(wf);
        }
    }

    if interactive_nodes.len() >= 2 {
        let index = SpatialIndex::build(&interactive_nodes);
        for (idx_a, node_a) in interactive_nodes.iter().enumerate() {
            let expanded = RectF64::new(
                node_a.bounds.x - MIN_INTERACTIVE_GAP_PX,
                node_a.bounds.y - MIN_INTERACTIVE_GAP_PX,
                node_a.bounds.width + MIN_INTERACTIVE_GAP_PX * 2.0,
                node_a.bounds.height + MIN_INTERACTIVE_GAP_PX * 2.0,
            );

            for idx_b in index.query_intersecting(&expanded) {
                if idx_b <= idx_a {
                    continue;
                }
                let node_b = &interactive_nodes[idx_b];
                if is_ancestor_or_descendant(node_a, node_b, &by_id) {
                    continue;
                }
                if is_in_fixed_or_sticky_layer(node_a, &by_id)
                    != is_in_fixed_or_sticky_layer(node_b, &by_id)
                {
                    continue;
                }

                let gap_px = rect_edge_distance(&node_a.bounds, &node_b.bounds);
                if gap_px + EPS < MIN_INTERACTIVE_GAP_PX {
                    let deficit_ratio = ((MIN_INTERACTIVE_GAP_PX - gap_px)
                        / MIN_INTERACTIVE_GAP_PX)
                        .clamp(0.0, 1.0);
                    let penalty = 0.06 + 0.14 * deficit_ratio;
                    let severity = if gap_px < 2.0 {
                        Severity::Error
                    } else {
                        Severity::Warn
                    };

                    penalty_sum += penalty;
                    faults.push(WeightedFault {
                        fault: SpatialFault {
                            dim: DimensionKey::LegibilityAffordance,
                            viewport: vp_label.clone(),
                            severity,
                            targets: vec![node_a.selector.clone(), node_b.selector.clone()],
                            metric: "target_gap_px".to_string(),
                            actual: gap_px,
                            expected: MIN_INTERACTIVE_GAP_PX,
                            hint: format!(
                                "隣接する操作要素 `{}` と `{}` の間隔が {:.1}px しかなく、誤操作防止の推奨クリアランス（{:.0}px 以上）を下回っています。親コンテナに `gap: 8px` を設定するかマージンを確保してください。",
                                node_a.selector, node_b.selector, gap_px, MIN_INTERACTIVE_GAP_PX
                            ),
                        },
                        deficit_rank: deficit_ratio,
                    });
                }
            }
        }
    }

    let vp_score = if faults.is_empty() {
        1.0
    } else {
        (-penalty_sum).exp().clamp(0.0, 1.0)
    };
    (vp_score, faults)
}

fn check_wcag_contrast(node: &NormalizedNode, vp_label: &str) -> Option<(WeightedFault, f64)> {
    if node.style.color.a <= 0.01 {
        return None;
    }

    let effective_fg: Rgba = if node.style.color.a >= 1.0 - EPS {
        node.style.color
    } else {
        node.style.color.composite_over(&node.effective_bg)
    };

    let ratio = effective_fg.contrast_ratio(&node.effective_bg);
    let is_large = is_large_text(node.style.font_size_px, node.style.font_weight);
    let min_ratio = if is_large {
        WCAG_LARGE_CONTRAST_MIN
    } else {
        WCAG_NORMAL_CONTRAST_MIN
    };

    if ratio + EPS >= min_ratio {
        return None;
    }

    let deficit_ratio = ((min_ratio - ratio) / min_ratio).clamp(0.0, 1.0);
    let penalty = 0.12 + 0.28 * deficit_ratio;
    let severity = if ratio < min_ratio * 0.67 {
        Severity::Error
    } else {
        Severity::Warn
    };
    let text_category = if is_large {
        "大型テキスト"
    } else {
        "通常テキスト"
    };

    Some((
        WeightedFault {
            fault: SpatialFault {
                dim: DimensionKey::LegibilityAffordance,
                viewport: vp_label.to_string(),
                severity,
                targets: vec![node.selector.clone()],
                metric: "contrast_ratio".to_string(),
                actual: ratio,
                expected: min_ratio,
                hint: format!(
                    "`{}` の実効コントラスト比が {:.2}:1 であり、WCAG 2.1 AA 基準（{} {:.1}:1 以上）を満たしていません。`color` または `background-color` の明度差を拡大してください。",
                    node.selector, ratio, text_category, min_ratio
                ),
            },
            deficit_rank: deficit_ratio,
        },
        penalty,
    ))
}

fn check_line_width(node: &NormalizedNode, vp_label: &str) -> Option<(WeightedFault, f64)> {
    let lines = collect_visual_lines(node);
    let line_h = node
        .style
        .line_height_px
        .max(node.style.font_size_px * 1.15)
        .max(10.0);
    let content_width =
        (node.bounds.width - node.style.padding_left - node.style.padding_right).max(0.0);
    let effective_box_width = if content_width > 0.0 {
        content_width
    } else {
        node.bounds.width.max(0.0)
    };

    if !lines.is_empty() {
        let max_line_width = lines.iter().map(VisualLine::width).fold(0.0_f64, f64::max);

        // 1行幅が 820px を超える過長行の検出
        if max_line_width > MAX_READABLE_LINE_WIDTH_PX + EPS {
            return Some(build_overwide_line_fault(node, vp_label, max_line_width));
        }

        // 複数行折り返しで横幅が 56px 未満に潰れて縦落ちしている異常の検出
        let is_multiline = lines.len() >= 2 || lines.iter().any(|l| l.height() >= line_h * 1.65);
        let constrained_narrow =
            effective_box_width < MIN_WRAPPED_LINE_WIDTH_PX || !node.text_content.contains('\n');

        if is_multiline
            && constrained_narrow
            && max_line_width > 0.0
            && max_line_width + EPS < MIN_WRAPPED_LINE_WIDTH_PX
        {
            return Some(build_crushed_line_fault(node, vp_label, max_line_width));
        }
        return None;
    }

    // text_boxes が未設定のスナップショットに対するフォールバック検証
    let est_advance = estimate_text_advance_px(&node.text_content, node.style.font_size_px);
    let single_line_width = effective_box_width.min(est_advance);
    if single_line_width > MAX_READABLE_LINE_WIDTH_PX + EPS {
        return Some(build_overwide_line_fault(node, vp_label, single_line_width));
    }

    let content_height = (node.bounds.height - node.style.padding_top - node.style.padding_bottom)
        .max(node.bounds.height.min(line_h));
    let char_count = node.text_content.trim().chars().count();
    let wraps_multiline = char_count >= 2
        && content_height >= line_h * 1.6
        && (est_advance > effective_box_width * 1.15 || content_height >= line_h * 2.0);

    if wraps_multiline
        && effective_box_width > 0.0
        && effective_box_width + EPS < MIN_WRAPPED_LINE_WIDTH_PX
    {
        return Some(build_crushed_line_fault(
            node,
            vp_label,
            effective_box_width,
        ));
    }

    None
}

fn build_overwide_line_fault(
    node: &NormalizedNode,
    vp_label: &str,
    actual_width: f64,
) -> (WeightedFault, f64) {
    let excess_ratio = ((actual_width - MAX_READABLE_LINE_WIDTH_PX) / 460.0).clamp(0.0, 1.0);
    let penalty = 0.08 + 0.16 * excess_ratio;
    let severity = if actual_width > 1050.0 {
        Severity::Error
    } else {
        Severity::Warn
    };

    (
        WeightedFault {
            fault: SpatialFault {
                dim: DimensionKey::LegibilityAffordance,
                viewport: vp_label.to_string(),
                severity,
                targets: vec![node.selector.clone()],
                metric: "line_width_px".to_string(),
                actual: actual_width,
                expected: MAX_READABLE_LINE_WIDTH_PX,
                hint: format!(
                    "`{}` の1行あたりのテキスト幅が {:.1}px に達しており、可読上限（{:.0}px）を超過しています。視線移動の負荷を抑えるため `max-width: 65ch`（または `720px` 程度）を設定してください。",
                    node.selector, actual_width, MAX_READABLE_LINE_WIDTH_PX
                ),
            },
            deficit_rank: excess_ratio,
        },
        penalty,
    )
}

fn build_crushed_line_fault(
    node: &NormalizedNode,
    vp_label: &str,
    actual_width: f64,
) -> (WeightedFault, f64) {
    let crush_ratio =
        ((MIN_WRAPPED_LINE_WIDTH_PX - actual_width) / MIN_WRAPPED_LINE_WIDTH_PX).clamp(0.0, 1.0);
    let penalty = 0.10 + 0.20 * crush_ratio;
    let severity = if actual_width < 32.0 {
        Severity::Error
    } else {
        Severity::Warn
    };

    (
        WeightedFault {
            fault: SpatialFault {
                dim: DimensionKey::LegibilityAffordance,
                viewport: vp_label.to_string(),
                severity,
                targets: vec![node.selector.clone()],
                metric: "line_width_px".to_string(),
                actual: actual_width,
                expected: MIN_WRAPPED_LINE_WIDTH_PX,
                hint: format!(
                    "`{}` のテキストが横幅 {:.1}px（下限 {:.0}px 未満）に潰れて複数行に縦落ちしています。`min-width` の確保、`flex-shrink: 0`、または `white-space: nowrap` を検討してください。",
                    node.selector, actual_width, MIN_WRAPPED_LINE_WIDTH_PX
                ),
            },
            deficit_rank: crush_ratio,
        },
        penalty,
    )
}

fn check_hit_target_size(
    node: &NormalizedNode,
    min_hit_px: f64,
    vp_label: &str,
) -> Option<(WeightedFault, f64)> {
    if node.bounds.width <= 0.0 || node.bounds.height <= 0.0 {
        return None;
    }
    let min_side = node.bounds.width.min(node.bounds.height);
    if min_side + EPS >= min_hit_px {
        return None;
    }

    let shortfall_ratio = ((min_hit_px - min_side) / min_hit_px).clamp(0.0, 1.0);
    let penalty = 0.08 + 0.20 * shortfall_ratio;
    let severity = if min_side < min_hit_px * 0.65 {
        Severity::Error
    } else {
        Severity::Warn
    };

    Some((
        WeightedFault {
            fault: SpatialFault {
                dim: DimensionKey::LegibilityAffordance,
                viewport: vp_label.to_string(),
                severity,
                targets: vec![node.selector.clone()],
                metric: "hit_target_min_px".to_string(),
                actual: min_side,
                expected: min_hit_px,
                hint: format!(
                    "操作要素 `{}` のヒット領域が {:.1}x{:.1}px（最小辺 {:.1}px）であり、ビューポート `{}` における推奨最小サイズ（{:.0}px）を下回っています。`min-width` / `min-height` または `padding` を拡大してください。",
                    node.selector,
                    node.bounds.width,
                    node.bounds.height,
                    min_side,
                    vp_label,
                    min_hit_px
                ),
            },
            deficit_rank: shortfall_ratio,
        },
        penalty,
    ))
}

fn collect_visual_lines(node: &NormalizedNode) -> Vec<VisualLine> {
    let mut boxes: Vec<RectF64> = node
        .text_boxes
        .iter()
        .filter(|tb| !tb.text.trim().is_empty() && tb.bounds.width > 0.0 && tb.bounds.height > 0.0)
        .map(|tb| tb.bounds)
        .collect();

    if boxes.is_empty() {
        return Vec::new();
    }

    boxes.sort_by(|a, b| a.center_y().total_cmp(&b.center_y()));
    let y_tol = node
        .style
        .line_height_px
        .max(node.style.font_size_px)
        .max(10.0)
        * 0.45;

    let mut lines: Vec<VisualLine> = Vec::new();
    for b in boxes {
        let cy = b.center_y();
        if let Some(last) = lines.last_mut() {
            if (cy - last.center_y).abs() <= y_tol {
                last.min_x = last.min_x.min(b.x);
                last.max_right = last.max_right.max(b.right());
                last.min_y = last.min_y.min(b.y);
                last.max_bottom = last.max_bottom.max(b.bottom());
                last.center_y = (last.min_y + last.max_bottom) * 0.5;
                continue;
            }
        }
        lines.push(VisualLine {
            min_x: b.x,
            max_right: b.right(),
            min_y: b.y,
            max_bottom: b.bottom(),
            center_y: cy,
        });
    }
    lines
}

fn collect_parents_with_text_children(nodes: &[NormalizedNode]) -> HashSet<usize> {
    let mut set = HashSet::new();
    for n in nodes {
        if node_carries_any_text(n) {
            if let Some(pid) = n.parent_id {
                set.insert(pid);
            }
        }
    }
    set
}

fn node_carries_any_text(node: &NormalizedNode) -> bool {
    !node.text_content.trim().is_empty()
        || node
            .text_boxes
            .iter()
            .any(|tb| !tb.text.trim().is_empty() && tb.bounds.width > 0.0 && tb.bounds.height > 0.0)
}

fn is_evaluatable_text_node(
    node: &NormalizedNode,
    parents_with_text_children: &HashSet<usize>,
) -> bool {
    if node.style.opacity <= 0.01
        || node.style.display.eq_ignore_ascii_case("none")
        || node.style.visibility.eq_ignore_ascii_case("hidden")
    {
        return false;
    }

    if matches!(
        node.tag_name.as_str(),
        "html" | "body" | "script" | "style" | "noscript" | "head"
    ) {
        return false;
    }

    let has_own_text_boxes = node
        .text_boxes
        .iter()
        .any(|tb| !tb.text.trim().is_empty() && tb.bounds.width > 0.0 && tb.bounds.height > 0.0);
    if has_own_text_boxes {
        return true;
    }

    !node.text_content.trim().is_empty() && !parents_with_text_children.contains(&node.node_id)
}

fn is_large_text(font_size_px: f64, font_weight: u16) -> bool {
    font_size_px + EPS >= LARGE_TEXT_SIZE_PX
        || (font_size_px + EPS >= LARGE_BOLD_TEXT_SIZE_PX && font_weight >= LARGE_BOLD_WEIGHT_MIN)
}

fn is_interactive_node(node: &NormalizedNode) -> bool {
    if node.style.opacity <= 0.01
        || node.style.display.eq_ignore_ascii_case("none")
        || node.style.visibility.eq_ignore_ascii_case("hidden")
    {
        return false;
    }
    if node.is_interactive {
        return true;
    }
    node.role.as_deref().is_some_and(|r| {
        matches!(
            r.trim().to_ascii_lowercase().as_str(),
            "button"
                | "link"
                | "checkbox"
                | "radio"
                | "switch"
                | "tab"
                | "menuitem"
                | "option"
                | "combobox"
                | "slider"
        )
    })
}

fn estimate_text_advance_px(text: &str, font_size_px: f64) -> f64 {
    let size = font_size_px.max(10.0);
    let mut max_para_px = 0.0_f64;
    for line in text.lines() {
        let trimmed = line.trim();
        let mut width_em = 0.0;
        for ch in trimmed.chars() {
            if ch.is_whitespace() {
                width_em += 0.30;
            } else if ch.is_ascii() {
                width_em += 0.56;
            } else {
                // CJK 全角文字等
                width_em += 1.00;
            }
        }
        max_para_px = max_para_px.max(width_em * size);
    }
    max_para_px
}

fn rect_edge_distance(a: &RectF64, b: &RectF64) -> f64 {
    let dx = (a.x - b.right()).max(b.x - a.right()).max(0.0);
    let dy = (a.y - b.bottom()).max(b.y - a.bottom()).max(0.0);
    (dx * dx + dy * dy).sqrt()
}

fn is_ancestor_or_descendant(
    a: &NormalizedNode,
    b: &NormalizedNode,
    by_id: &HashMap<usize, &NormalizedNode>,
) -> bool {
    is_ancestor_of(a.node_id, b, by_id) || is_ancestor_of(b.node_id, a, by_id)
}

fn is_ancestor_of(
    ancestor_id: usize,
    start: &NormalizedNode,
    by_id: &HashMap<usize, &NormalizedNode>,
) -> bool {
    let mut cur_pid = start.parent_id;
    let mut hops = 0usize;
    let max_hops = by_id.len().saturating_add(1);

    while let Some(pid) = cur_pid {
        if pid == ancestor_id {
            return true;
        }
        hops += 1;
        if hops > max_hops {
            break;
        }
        cur_pid = by_id.get(&pid).and_then(|n| n.parent_id);
    }
    false
}

fn is_in_fixed_or_sticky_layer(
    node: &NormalizedNode,
    by_id: &HashMap<usize, &NormalizedNode>,
) -> bool {
    if matches!(
        node.style.position,
        PositionMode::Fixed | PositionMode::Sticky
    ) {
        return true;
    }
    let mut cur_pid = node.parent_id;
    let mut hops = 0usize;
    let max_hops = by_id.len().saturating_add(1);

    while let Some(pid) = cur_pid {
        hops += 1;
        if hops > max_hops {
            break;
        }
        let Some(anc) = by_id.get(&pid) else {
            break;
        };
        if matches!(
            anc.style.position,
            PositionMode::Fixed | PositionMode::Sticky
        ) {
            return true;
        }
        cur_pid = anc.parent_id;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::ViewportSpec;
    use crate::ir::{ComputedStyleSubset, TextBoxRect};

    fn make_viewport(
        name: &str,
        width: u32,
        height: u32,
        nodes: Vec<NormalizedNode>,
    ) -> NormalizedViewport {
        NormalizedViewport {
            viewport: ViewportSpec::new(name, width, height),
            doc_scroll_width: width as f64,
            doc_scroll_height: height as f64,
            nodes,
        }
    }

    fn make_text_node(
        node_id: usize,
        selector: &str,
        text: &str,
        bounds: RectF64,
        colors: (Rgba, Rgba),
        typography: (f64, u16),
    ) -> NormalizedNode {
        let (fg, bg) = colors;
        let (font_size_px, font_weight) = typography;
        NormalizedNode {
            node_id,
            parent_id: None,
            selector: selector.to_string(),
            tag_name: "p".to_string(),
            role: None,
            is_interactive: false,
            text_content: text.to_string(),
            bounds,
            clip_bounds: None,
            scroll_width: bounds.width,
            scroll_height: bounds.height,
            client_width: bounds.width,
            client_height: bounds.height,
            paint_order: node_id,
            effective_bg: bg,
            style: ComputedStyleSubset {
                font_size_px,
                font_weight,
                line_height_px: font_size_px * 1.5,
                color: fg,
                background_color: bg,
                ..ComputedStyleSubset::default()
            },
            text_boxes: vec![TextBoxRect {
                bounds,
                text: text.to_string(),
            }],
        }
    }

    fn make_button_node(node_id: usize, selector: &str, bounds: RectF64) -> NormalizedNode {
        NormalizedNode {
            node_id,
            parent_id: None,
            selector: selector.to_string(),
            tag_name: "button".to_string(),
            role: None,
            is_interactive: true,
            text_content: "操作".to_string(),
            bounds,
            clip_bounds: None,
            scroll_width: bounds.width,
            scroll_height: bounds.height,
            client_width: bounds.width,
            client_height: bounds.height,
            paint_order: node_id,
            effective_bg: Rgba::from_css_str("#1d4ed8").unwrap(),
            style: ComputedStyleSubset {
                font_size_px: 16.0,
                font_weight: 600,
                line_height_px: 24.0,
                color: Rgba::WHITE,
                background_color: Rgba::from_css_str("#1d4ed8").unwrap(),
                ..ComputedStyleSubset::default()
            },
            text_boxes: Vec::new(),
        }
    }

    #[test]
    fn clean_accessible_layout_scores_perfect_one() {
        let cfg = TrenchConfig::default();
        let dark_fg = Rgba::from_css_str("#111827").unwrap();
        let heading = make_text_node(
            1,
            "h1.hero-title",
            "空間レイアウト評価エンジン",
            RectF64::new(40.0, 40.0, 480.0, 42.0),
            (dark_fg, Rgba::WHITE),
            (28.0, 700),
        );
        let body = make_text_node(
            2,
            "p.hero-lead",
            "十分なコントラストと適切な行幅を備えた読みやすい本文段落です。",
            RectF64::new(40.0, 96.0, 620.0, 24.0),
            (dark_fg, Rgba::WHITE),
            (16.0, 400),
        );
        let btn_primary = make_button_node(3, "#cta-start", RectF64::new(40.0, 144.0, 140.0, 44.0));
        let btn_docs = make_button_node(4, "#cta-docs", RectF64::new(192.0, 144.0, 140.0, 44.0));

        let desktop = make_viewport(
            "desktop",
            1280,
            800,
            vec![heading, body, btn_primary.clone(), btn_docs.clone()],
        );
        let mobile = make_viewport("mobile", 390, 844, vec![btn_primary, btn_docs]);

        let outcome = evaluate(&[desktop, mobile], &cfg);
        assert!((outcome.score - 1.0).abs() < 1e-9);
        assert!(outcome.faults.is_empty());
    }

    #[test]
    fn detects_low_wcag_contrast_on_normal_text() {
        let cfg = TrenchConfig::default();
        let light_gray_fg = Rgba::from_css_str("#9ca3af").unwrap();
        let light_gray_bg = Rgba::from_css_str("#f3f4f6").unwrap();

        let low_contrast_p = make_text_node(
            1,
            "p.muted-caption",
            "薄灰背景に薄灰文字の低コントラストテキスト",
            RectF64::new(24.0, 24.0, 320.0, 24.0),
            (light_gray_fg, light_gray_bg),
            (15.0, 400),
        );
        let vp = make_viewport("desktop", 1280, 800, vec![low_contrast_p]);
        let outcome = evaluate(&[vp], &cfg);

        assert!(outcome.score < 0.85);
        assert_eq!(outcome.faults.len(), 1);
        let fault = &outcome.faults[0];
        assert_eq!(fault.dim, DimensionKey::LegibilityAffordance);
        assert_eq!(fault.metric, "contrast_ratio");
        assert_eq!(fault.expected, 4.5);
        assert!(fault.actual < 3.0);
        assert_eq!(fault.severity, Severity::Error);
        assert_eq!(fault.targets, vec!["p.muted-caption"]);
    }

    #[test]
    fn applies_3_to_1_threshold_for_large_or_bold_text_and_4_5_for_normal() {
        let cfg = TrenchConfig::default();
        // #8a8a8a on #ffffff はコントラスト比 約 3.54:1（3.0 以上 4.5 未満）
        let mid_gray = Rgba::from_css_str("#8a8a8a").unwrap();

        let large_24 = make_text_node(
            1,
            "h2.large-regular",
            "24px 大型見出し",
            RectF64::new(20.0, 20.0, 300.0, 36.0),
            (mid_gray, Rgba::WHITE),
            (24.0, 400),
        );
        let bold_19 = make_text_node(
            2,
            "h3.bold-subhead",
            "19px 太字見出し",
            RectF64::new(20.0, 70.0, 300.0, 28.0),
            (mid_gray, Rgba::WHITE),
            (19.0, 700),
        );
        let semibold_19 = make_text_node(
            3,
            "p.semibold-body",
            "19px weight 600 は通常テキスト基準 4.5:1",
            RectF64::new(20.0, 110.0, 420.0, 28.0),
            (mid_gray, Rgba::WHITE),
            (19.0, 600),
        );
        let low_large = make_text_node(
            4,
            "h1.washed-hero",
            "3.0 未満の大型見出し",
            RectF64::new(20.0, 150.0, 400.0, 40.0),
            (Rgba::from_css_str("#cbd5e1").unwrap(), Rgba::WHITE),
            (28.0, 700),
        );

        let vp = make_viewport(
            "desktop",
            1280,
            800,
            vec![large_24, bold_19, semibold_19, low_large],
        );
        let outcome = evaluate(&[vp], &cfg);

        assert_eq!(outcome.faults.len(), 2);
        assert!(outcome
            .faults
            .iter()
            .any(|f| f.targets == vec!["p.semibold-body"] && f.expected == 4.5));
        assert!(outcome
            .faults
            .iter()
            .any(|f| f.targets == vec!["h1.washed-hero"] && f.expected == 3.0));
    }

    #[test]
    fn composites_semitransparent_text_color_against_effective_background() {
        let cfg = TrenchConfig::default();
        let translucent_black = Rgba {
            r: 0,
            g: 0,
            b: 0,
            a: 0.22,
        };
        let node = make_text_node(
            1,
            "span.ghost-hint",
            "半透明の薄い文字",
            RectF64::new(16.0, 16.0, 200.0, 24.0),
            (translucent_black, Rgba::WHITE),
            (14.0, 400),
        );
        let vp = make_viewport("desktop", 1280, 800, vec![node]);
        let outcome = evaluate(&[vp], &cfg);

        assert_eq!(outcome.faults.len(), 1);
        assert_eq!(outcome.faults[0].metric, "contrast_ratio");
        assert!(outcome.faults[0].actual < 2.0);
    }

    #[test]
    fn detects_overly_wide_text_line_exceeding_820px() {
        let cfg = TrenchConfig::default();
        let wide_para = make_text_node(
            1,
            "p.unconstrained-article",
            "横幅制限のないコンテナ内でビューポート幅いっぱいに伸びた非常に長い本文テキスト行です。",
            RectF64::new(20.0, 40.0, 980.0, 24.0),
            (Rgba::BLACK, Rgba::WHITE),
            (16.0, 400),
        );
        let vp = make_viewport("desktop", 1280, 800, vec![wide_para]);
        let outcome = evaluate(&[vp], &cfg);

        assert_eq!(outcome.faults.len(), 1);
        let fault = &outcome.faults[0];
        assert_eq!(fault.metric, "line_width_px");
        assert!((fault.actual - 980.0).abs() < 1e-6);
        assert_eq!(fault.expected, 820.0);
        assert!(outcome.score < 1.0);
    }

    #[test]
    fn detects_crushed_multiline_vertical_text_under_56px_but_allows_single_line_badge() {
        let cfg = TrenchConfig::default();

        // 32px 幅に潰れて3行に縦落ちしている異常テキスト
        let mut crushed = make_text_node(
            1,
            "span.squeezed-label",
            "詳細設定を開く",
            RectF64::new(300.0, 20.0, 32.0, 72.0),
            (Rgba::BLACK, Rgba::WHITE),
            (16.0, 400),
        );
        crushed.text_boxes = vec![
            TextBoxRect {
                bounds: RectF64::new(300.0, 20.0, 32.0, 22.0),
                text: "詳細".to_string(),
            },
            TextBoxRect {
                bounds: RectF64::new(300.0, 44.0, 32.0, 22.0),
                text: "設定".to_string(),
            },
            TextBoxRect {
                bounds: RectF64::new(300.0, 68.0, 32.0, 22.0),
                text: "開く".to_string(),
            },
        ];

        // 36px 幅だが1行完結の正常な短文バッジ ("NEW")
        let badge = make_text_node(
            2,
            "span.badge-new",
            "NEW",
            RectF64::new(20.0, 20.0, 36.0, 20.0),
            (Rgba::BLACK, Rgba::WHITE),
            (12.0, 700),
        );

        let vp = make_viewport("mobile", 390, 844, vec![crushed, badge]);
        let outcome = evaluate(&[vp], &cfg);

        assert_eq!(outcome.faults.len(), 1);
        let fault = &outcome.faults[0];
        assert_eq!(fault.metric, "line_width_px");
        assert_eq!(fault.targets, vec!["span.squeezed-label"]);
        assert!((fault.actual - 32.0).abs() < 1e-6);
        assert_eq!(fault.expected, 56.0);
    }

    #[test]
    fn enforces_mobile_40px_and_desktop_24px_hit_target_minimums() {
        let cfg = TrenchConfig::default();
        // 30x30px のボタン: Desktop (>= 24px) では合格、Mobile (< 500px では 40px 必須) では不合格
        let medium_btn = make_button_node(
            1,
            "button.compact-action",
            RectF64::new(20.0, 20.0, 30.0, 30.0),
        );

        let desktop_ok = evaluate(
            &[make_viewport(
                "desktop",
                1280,
                800,
                vec![medium_btn.clone()],
            )],
            &cfg,
        );
        assert!(desktop_ok.faults.is_empty());
        assert!((desktop_ok.score - 1.0).abs() < 1e-9);

        let mobile_fail = evaluate(&[make_viewport("mobile", 390, 844, vec![medium_btn])], &cfg);
        assert_eq!(mobile_fail.faults.len(), 1);
        assert_eq!(mobile_fail.faults[0].metric, "hit_target_min_px");
        assert_eq!(mobile_fail.faults[0].actual, 30.0);
        assert_eq!(mobile_fail.faults[0].expected, 40.0);

        // 18x18px の極小ボタン: Desktop でも (< 24px) 不合格
        let tiny_desktop_btn =
            make_button_node(2, "button.tiny-close", RectF64::new(20.0, 20.0, 18.0, 18.0));
        let desktop_fail = evaluate(
            &[make_viewport("desktop", 1280, 800, vec![tiny_desktop_btn])],
            &cfg,
        );
        assert_eq!(desktop_fail.faults.len(), 1);
        assert_eq!(desktop_fail.faults[0].metric, "hit_target_min_px");
        assert_eq!(desktop_fail.faults[0].actual, 18.0);
        assert_eq!(desktop_fail.faults[0].expected, 24.0);
    }

    #[test]
    fn detects_crowded_adjacent_interactive_targets_under_4px_gap() {
        let cfg = TrenchConfig::default();
        let btn_a = make_button_node(1, "button.cancel", RectF64::new(40.0, 100.0, 96.0, 44.0));
        // 右端 136.0 に対して x = 138.0（間隔 2.0px < 4.0px）
        let btn_b = make_button_node(2, "button.confirm", RectF64::new(138.0, 100.0, 96.0, 44.0));
        // x = 242.0（btn_b 右端 234.0 から間隔 8.0px >= 4.0px で正常）
        let btn_c = make_button_node(3, "button.help", RectF64::new(242.0, 100.0, 96.0, 44.0));

        let vp = make_viewport("mobile", 390, 844, vec![btn_a, btn_b, btn_c]);
        let outcome = evaluate(&[vp], &cfg);

        assert_eq!(outcome.faults.len(), 1);
        let fault = &outcome.faults[0];
        assert_eq!(fault.metric, "target_gap_px");
        assert_eq!(fault.targets, vec!["button.cancel", "button.confirm"]);
        assert!((fault.actual - 2.0).abs() < 1e-6);
        assert_eq!(fault.expected, 4.0);
    }

    #[test]
    fn ignores_parent_child_and_sticky_vs_flow_interactive_pairs_and_supports_role_button() {
        let cfg = TrenchConfig::default();

        let outer = make_button_node(1, "a.card-link", RectF64::new(20.0, 20.0, 200.0, 80.0));
        let mut inner =
            make_button_node(2, "button.bookmark", RectF64::new(160.0, 30.0, 44.0, 44.0));
        inner.parent_id = Some(1);

        let mut sticky_nav_btn = make_button_node(
            3,
            "button.sticky-menu",
            RectF64::new(20.0, 21.0, 48.0, 44.0),
        );
        sticky_nav_btn.style.position = PositionMode::Sticky;

        let mut aria_btn =
            make_button_node(4, "div.custom-chip", RectF64::new(300.0, 20.0, 20.0, 20.0));
        aria_btn.tag_name = "div".to_string();
        aria_btn.is_interactive = false;
        aria_btn.role = Some("button".to_string());

        let vp = make_viewport(
            "desktop",
            1280,
            800,
            vec![outer, inner, sticky_nav_btn, aria_btn],
        );
        let outcome = evaluate(&[vp], &cfg);

        // target_gap_px の誤検知は 0 件であり、role="button" の 20x20px のみが hit_target_min_px として検出されること
        assert_eq!(outcome.faults.len(), 1);
        assert_eq!(outcome.faults[0].metric, "hit_target_min_px");
        assert_eq!(outcome.faults[0].targets, vec!["div.custom-chip"]);
    }

    #[test]
    fn score_decreases_monotonically_and_stays_clamped_in_zero_to_one() {
        let cfg = TrenchConfig::default();

        let clean_btn = make_button_node(1, "#ok", RectF64::new(20.0, 20.0, 100.0, 44.0));
        let s_clean = evaluate(&[make_viewport("mobile", 390, 844, vec![clean_btn])], &cfg).score;

        let small_btn = make_button_node(1, "#small", RectF64::new(20.0, 20.0, 28.0, 28.0));
        let s_one = evaluate(
            &[make_viewport("mobile", 390, 844, vec![small_btn.clone()])],
            &cfg,
        )
        .score;

        let crowded_btn = make_button_node(2, "#crowded", RectF64::new(49.0, 20.0, 28.0, 28.0));
        let bad_text = make_text_node(
            3,
            "p.bad",
            "低コントラストかつ過長行のテキスト",
            RectF64::new(0.0, 80.0, 960.0, 24.0),
            (Rgba::from_css_str("#d1d5db").unwrap(), Rgba::WHITE),
            (14.0, 400),
        );
        let s_many = evaluate(
            &[make_viewport(
                "mobile",
                390,
                844,
                vec![small_btn, crowded_btn, bad_text],
            )],
            &cfg,
        )
        .score;

        assert!((s_clean - 1.0).abs() < 1e-9);
        assert!(s_clean > s_one);
        assert!(s_one > s_many);
        assert!((0.0..=1.0).contains(&s_many));
    }

    #[test]
    fn deduplicates_parent_wrapper_text_and_handles_empty_text_boxes_fallback() {
        let cfg = TrenchConfig::default();
        let low_fg = Rgba::from_css_str("#94a3b8").unwrap();

        // 親 wrapper が子と同じ text_content を保持していても二重計上されないこと
        let mut wrapper = make_text_node(
            1,
            "div.card-body",
            "重複しない子テキスト",
            RectF64::new(20.0, 20.0, 400.0, 60.0),
            (low_fg, Rgba::WHITE),
            (16.0, 400),
        );
        wrapper.tag_name = "div".to_string();
        wrapper.text_boxes.clear();

        let mut child = make_text_node(
            2,
            "p.card-copy",
            "重複しない子テキスト",
            RectF64::new(20.0, 20.0, 360.0, 24.0),
            (low_fg, Rgba::WHITE),
            (16.0, 400),
        );
        child.parent_id = Some(1);
        child.text_boxes.clear();

        let vp = make_viewport("desktop", 1280, 800, vec![wrapper, child]);
        let outcome = evaluate(&[vp], &cfg);

        assert_eq!(outcome.faults.len(), 1);
        assert_eq!(outcome.faults[0].targets, vec!["p.card-copy"]);
        assert_eq!(outcome.faults[0].metric, "contrast_ratio");
    }
}
