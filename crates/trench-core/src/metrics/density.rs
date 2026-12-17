use crate::config::TrenchConfig;
use crate::ir::{
    round2, DimensionKey, MetricOutcome, NormalizedNode, NormalizedViewport, RectF64, Rgba,
    Severity, SpatialFault,
};

const DESKTOP_TABLET_MIN_WIDTH_PX: f64 = 600.0;
const X_OFFSET_SOFT_DEADZONE: f64 = 0.08;
const X_OFFSET_WARN_THRESHOLD: f64 = 0.14;
const X_OFFSET_ERROR_THRESHOLD: f64 = 0.24;

const OCCUPANCY_MIN_THRESHOLD: f64 = 0.04;
const OCCUPANCY_SOFT_LOW: f64 = 0.06;
const OCCUPANCY_SOFT_HIGH: f64 = 0.75;
const OCCUPANCY_MAX_THRESHOLD: f64 = 0.85;

const QUADRANT_CONCENTRATION_THRESHOLD: f64 = 0.85;

#[derive(Debug, Clone)]
struct WeightedItem {
    node_idx: usize,
    rect: RectF64,
    mass: f64,
}

#[derive(Debug)]
struct ViewportDensityEval {
    score: f64,
    faults: Vec<SpatialFault>,
}

pub fn evaluate(viewports: &[NormalizedViewport], config: &TrenchConfig) -> MetricOutcome {
    if viewports.is_empty() {
        return MetricOutcome::clean();
    }

    let mut vp_scores: Vec<f64> = Vec::with_capacity(viewports.len());
    let mut faults: Vec<SpatialFault> = Vec::new();

    for vp in viewports {
        if let Some(eval) = evaluate_single_viewport(vp, config) {
            vp_scores.push(eval.score);
            faults.extend(eval.faults);
        }
    }

    if vp_scores.is_empty() {
        return MetricOutcome::clean();
    }

    let min_score = vp_scores.iter().copied().fold(1.0_f64, f64::min);
    let mean_score = vp_scores.iter().sum::<f64>() / (vp_scores.len() as f64);
    let combined = if vp_scores.len() == 1 {
        min_score
    } else {
        0.55 * min_score + 0.45 * mean_score
    };

    faults.sort_by_key(|f| f.severity);

    MetricOutcome {
        score: round2(combined),
        faults,
    }
}

fn evaluate_single_viewport(
    vp: &NormalizedViewport,
    config: &TrenchConfig,
) -> Option<ViewportDensityEval> {
    let vw = f64::from(vp.viewport.width);
    let vh = f64::from(vp.viewport.height);
    if vw <= 1.0 || vh <= 1.0 || vp.nodes.is_empty() {
        return None;
    }

    let fv_rect = RectF64::new(0.0, 0.0, vw, vh);
    let viewport_area = vw * vh;
    let canvas_bg = detect_canvas_background(&vp.nodes);

    let visible_rects: Vec<Option<RectF64>> = vp
        .nodes
        .iter()
        .map(|node| visible_first_view_rect(node, &fv_rect))
        .collect();

    let has_visible_children = compute_visible_children_flags(&vp.nodes, &visible_rects);

    let mut items: Vec<WeightedItem> = Vec::new();
    for (idx, node) in vp.nodes.iter().enumerate() {
        let Some(vis) = visible_rects[idx] else {
            continue;
        };
        if !is_semantic_content_node(node, &vis, has_visible_children[idx], vw, vh, &canvas_bg) {
            continue;
        }
        let area = vis.area();
        if area <= 0.5 {
            continue;
        }
        let weight = compute_contrast_weight(node, &canvas_bg);
        items.push(WeightedItem {
            node_idx: idx,
            rect: vis,
            mass: area * weight,
        });
    }

    if items.is_empty() {
        return None;
    }

    let total_mass: f64 = items.iter().map(|it| it.mass).sum();
    if total_mass <= 1e-9 {
        return None;
    }

    let weighted_cx: f64 = items.iter().map(|it| it.mass * it.rect.center_x()).sum();
    let weighted_cy: f64 = items.iter().map(|it| it.mass * it.rect.center_y()).sum();
    let com_x = (weighted_cx / (total_mass * vw)).clamp(0.0, 1.0);
    let com_y = (weighted_cy / (total_mass * vh)).clamp(0.0, 1.0);
    let x_offset = (com_x - 0.5).abs();

    let item_rects: Vec<RectF64> = items.iter().map(|it| it.rect).collect();
    let occupied_area = exact_rectangles_union_area(&item_rects);
    let occupancy_ratio = (occupied_area / viewport_area).clamp(0.0, 1.0);

    let quad_masses = compute_quadrant_masses(&items, vw, vh);
    let quad_sum: f64 = quad_masses.iter().sum();
    let (dominant_quad_idx, max_quad_mass) = quad_masses
        .iter()
        .copied()
        .enumerate()
        .max_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal))
        .unwrap_or((0, 0.0));
    let max_quad_share = if quad_sum > 1e-9 {
        (max_quad_mass / quad_sum).clamp(0.0, 1.0)
    } else {
        0.25
    };

    let mut faults = Vec::new();
    let vp_label = vp.viewport.label();

    let penalty_x = if vw >= DESKTOP_TABLET_MIN_WIDTH_PX {
        if x_offset >= X_OFFSET_WARN_THRESHOLD {
            let severity = if x_offset >= X_OFFSET_ERROR_THRESHOLD {
                Severity::Error
            } else {
                Severity::Warn
            };
            let side_ja = if com_x < 0.5 { "左側" } else { "右側" };
            let opposite_ja = if com_x < 0.5 {
                "右半分"
            } else {
                "左半分"
            };
            let targets = select_skew_targets(vp, &visible_rects, &items, com_x < 0.5, vw);

            faults.push(SpatialFault {
                dim: DimensionKey::DensityBalance,
                viewport: vp_label.clone(),
                severity,
                targets,
                metric: "center_of_mass_x_offset".to_string(),
                actual: round3(x_offset),
                expected: 0.0,
                hint: format!(
                    "ファーストビューの視覚重心が{side_ja}に大きく偏っており（重心 (X, Y) = ({com_x:.2}, {com_y:.2})）、画面の{opposite_ja}が空洞化しています。max-width を指定したコンテナに margin: 0 auto（margin-inline: auto）または親要素に justify-content: center を設定して水平バランスを整えてください。"
                ),
            });

            (0.36 + ((x_offset - X_OFFSET_WARN_THRESHOLD) / 0.21) * 0.39).clamp(0.36, 0.75)
        } else if x_offset > X_OFFSET_SOFT_DEADZONE {
            ((x_offset - X_OFFSET_SOFT_DEADZONE)
                / (X_OFFSET_WARN_THRESHOLD - X_OFFSET_SOFT_DEADZONE))
                * 0.08
        } else {
            0.0
        }
    } else {
        0.0
    };

    let grid_unit = config.base_grid_px.max(4.0).round() as u32;
    let recommended_gap = grid_unit.saturating_mul(4).max(16);
    let penalty_occ = if occupancy_ratio > OCCUPANCY_MAX_THRESHOLD {
        let severity = if occupancy_ratio > 0.92 {
            Severity::Error
        } else {
            Severity::Warn
        };
        let targets = top_targets_by_area(&vp.nodes, &items, 3);
        faults.push(SpatialFault {
            dim: DimensionKey::DensityBalance,
            viewport: vp_label.clone(),
            severity,
            targets,
            metric: "content_occupancy_ratio".to_string(),
            actual: round3(occupancy_ratio),
            expected: OCCUPANCY_MAX_THRESHOLD,
            hint: format!(
                "ファーストビューの葉要素占有率が {:.1}% と過密状態です（上限目安 85.0%）。セクション間の余白やカード内 padding・gap を {recommended_gap}px（{grid_unit}px グリッド基準）以上確保し、情報密度を緩和してください。",
                occupancy_ratio * 100.0
            ),
        });
        (0.42 + ((occupancy_ratio - OCCUPANCY_MAX_THRESHOLD) / 0.15) * 0.43).clamp(0.42, 0.85)
    } else if occupancy_ratio < OCCUPANCY_MIN_THRESHOLD {
        let severity = if occupancy_ratio < 0.015 {
            Severity::Error
        } else {
            Severity::Warn
        };
        let targets = top_targets_by_area(&vp.nodes, &items, 3);
        faults.push(SpatialFault {
            dim: DimensionKey::DensityBalance,
            viewport: vp_label.clone(),
            severity,
            targets,
            metric: "content_occupancy_ratio".to_string(),
            actual: round3(occupancy_ratio),
            expected: OCCUPANCY_MIN_THRESHOLD,
            hint: format!(
                "ファーストビューの葉要素占有率が {:.1}% と極端に低く、画面の大半が不自然な空白になっています（下限目安 4.0%）。主要コンテンツやタイポグラフィ・カード領域のサイズと配置を見直してください。",
                occupancy_ratio * 100.0
            ),
        });
        (0.38 + ((OCCUPANCY_MIN_THRESHOLD - occupancy_ratio) / OCCUPANCY_MIN_THRESHOLD) * 0.37)
            .clamp(0.38, 0.75)
    } else if occupancy_ratio < OCCUPANCY_SOFT_LOW {
        ((OCCUPANCY_SOFT_LOW - occupancy_ratio) / (OCCUPANCY_SOFT_LOW - OCCUPANCY_MIN_THRESHOLD))
            * 0.05
    } else if occupancy_ratio > OCCUPANCY_SOFT_HIGH {
        ((occupancy_ratio - OCCUPANCY_SOFT_HIGH) / (OCCUPANCY_MAX_THRESHOLD - OCCUPANCY_SOFT_HIGH))
            * 0.06
    } else {
        0.0
    };

    let penalty_quad = if vw >= DESKTOP_TABLET_MIN_WIDTH_PX
        && items.len() >= 2
        && max_quad_share > QUADRANT_CONCENTRATION_THRESHOLD
    {
        let quad_name = match dominant_quad_idx {
            0 => "左上象限",
            1 => "右上象限",
            2 => "左下象限",
            _ => "右下象限",
        };
        let targets = select_quadrant_targets(&vp.nodes, &items, dominant_quad_idx, vw, vh, 3);
        faults.push(SpatialFault {
            dim: DimensionKey::DensityBalance,
            viewport: vp_label,
            severity: Severity::Warn,
            targets,
            metric: "quadrant_mass_concentration".to_string(),
            actual: round3(max_quad_share),
            expected: QUADRANT_CONCENTRATION_THRESHOLD,
            hint: format!(
                "視覚重みの {:.1}% が{quad_name}の1箇所に集中しており、他の3象限が空疎になっています。コンテナの水平・垂直配置およびセクション余白を見直して画面全体へバランスよく展開してください。",
                max_quad_share * 100.0
            ),
        });
        (0.18 + ((max_quad_share - QUADRANT_CONCENTRATION_THRESHOLD) / 0.15) * 0.22)
            .clamp(0.18, 0.40)
    } else {
        0.0
    };

    let vp_score = (1.0 - (penalty_x + penalty_occ + penalty_quad)).clamp(0.0, 1.0);
    Some(ViewportDensityEval {
        score: vp_score,
        faults,
    })
}

fn round3(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}

fn detect_canvas_background(nodes: &[NormalizedNode]) -> Rgba {
    for tag in ["body", "html"] {
        if let Some(root) = nodes.iter().find(|n| n.tag_name.eq_ignore_ascii_case(tag)) {
            if root.style.background_color.a > 0.05 {
                return root.style.background_color.composite_over(&Rgba::WHITE);
            }
            if root.effective_bg.a > 0.05 {
                return root.effective_bg;
            }
        }
    }
    Rgba::WHITE
}

fn visible_first_view_rect(node: &NormalizedNode, fv_rect: &RectF64) -> Option<RectF64> {
    if node.bounds.width <= 0.0 || node.bounds.height <= 0.0 {
        return None;
    }
    if node.style.opacity <= 0.01
        || node.style.display.eq_ignore_ascii_case("none")
        || node.style.visibility.eq_ignore_ascii_case("hidden")
    {
        return None;
    }
    let clipped = match node.clip_bounds {
        Some(clip) => node.bounds.intersection(&clip)?,
        None => node.bounds,
    };
    clipped.intersection(fv_rect)
}

fn compute_visible_children_flags(
    nodes: &[NormalizedNode],
    visible_rects: &[Option<RectF64>],
) -> Vec<bool> {
    let mut flags = vec![false; nodes.len()];
    for (idx, node) in nodes.iter().enumerate() {
        if visible_rects[idx].is_none() {
            continue;
        }
        let Some(pid) = node.parent_id else {
            continue;
        };
        if nodes.get(pid).map(|p| p.node_id) == Some(pid) {
            flags[pid] = true;
        } else if let Some(pos) = nodes.iter().position(|n| n.node_id == pid) {
            flags[pos] = true;
        }
    }
    flags
}

fn is_root_or_metadata_tag(tag: &str) -> bool {
    matches!(
        tag,
        "html" | "body" | "head" | "script" | "style" | "meta" | "link" | "noscript" | "template"
    )
}

fn is_media_tag(tag: &str) -> bool {
    matches!(
        tag,
        "img" | "svg" | "canvas" | "video" | "picture" | "iframe"
    )
}

fn is_interactive_element(node: &NormalizedNode) -> bool {
    if node.is_interactive {
        return true;
    }
    matches!(
        node.role.as_deref(),
        Some("button" | "link" | "textbox" | "checkbox" | "radio" | "switch" | "tab" | "menuitem")
    )
}

fn is_semantic_content_node(
    node: &NormalizedNode,
    vis: &RectF64,
    has_visible_children: bool,
    vw: f64,
    vh: f64,
    canvas_bg: &Rgba,
) -> bool {
    let tag = node.tag_name.to_ascii_lowercase();
    if is_root_or_metadata_tag(&tag) {
        return false;
    }

    if is_interactive_element(node) {
        return true;
    }

    let has_direct_text = !node.text_content.trim().is_empty() || !node.text_boxes.is_empty();
    let is_near_full_viewport = vis.width >= 0.90 * vw && vis.height >= 0.85 * vh;

    if has_direct_text && !(has_visible_children && is_near_full_viewport) {
        return true;
    }

    if !has_visible_children {
        if is_media_tag(&tag) {
            return true;
        }
        let is_empty_transparent_backdrop = node.style.background_color.a <= 0.01
            && vis.width >= 0.98 * vw
            && vis.height >= 0.95 * vh;
        return !is_empty_transparent_backdrop;
    }

    if vis.width < 0.85 * vw && vis.height < 0.85 * vh && node.style.background_color.a > 0.05 {
        let painted = node.style.background_color.composite_over(canvas_bg);
        if painted.contrast_ratio(canvas_bg) > 1.03 {
            return true;
        }
    }

    false
}

fn compute_contrast_weight(node: &NormalizedNode, canvas_bg: &Rgba) -> f64 {
    let bg_contrast = if node.style.background_color.a > 0.01 {
        let painted = node.style.background_color.composite_over(canvas_bg);
        painted.contrast_ratio(canvas_bg)
    } else {
        1.0
    };

    let has_text_or_affordance = !node.text_content.trim().is_empty()
        || !node.text_boxes.is_empty()
        || is_interactive_element(node);
    let fg_weighted = if has_text_or_affordance {
        let surface = if node.style.background_color.a > 0.01 {
            node.style
                .background_color
                .composite_over(&node.effective_bg)
        } else {
            node.effective_bg
        };
        1.0 + 0.35 * (node.style.color.contrast_ratio(&surface) - 1.0)
    } else {
        1.0
    };

    let effective_contrast = bg_contrast.max(fg_weighted).clamp(1.0, 21.0);
    let normalized = 0.5 + (effective_contrast.ln() / 21.0_f64.ln()) * 2.0;
    normalized * node.style.opacity.clamp(0.05, 1.0)
}

fn exact_rectangles_union_area(rects: &[RectF64]) -> f64 {
    if rects.is_empty() {
        return 0.0;
    }

    let mut xs: Vec<f64> = Vec::with_capacity(rects.len() * 2);
    for r in rects {
        if r.width > 0.0 && r.height > 0.0 {
            xs.push(r.x);
            xs.push(r.right());
        }
    }
    if xs.len() < 2 {
        return 0.0;
    }
    xs.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    xs.dedup_by(|a, b| (*a - *b).abs() < 1e-6);

    let mut total_area = 0.0;
    let mut intervals: Vec<(f64, f64)> = Vec::with_capacity(rects.len());

    for strip in xs.windows(2) {
        let x0 = strip[0];
        let x1 = strip[1];
        let dx = x1 - x0;
        if dx <= 1e-6 {
            continue;
        }
        let mid_x = (x0 + x1) * 0.5;
        intervals.clear();
        for r in rects {
            if r.x <= mid_x && r.right() >= mid_x && r.height > 0.0 {
                intervals.push((r.y, r.bottom()));
            }
        }
        if intervals.is_empty() {
            continue;
        }
        intervals.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));

        let mut covered_y = 0.0;
        let (mut cur_start, mut cur_end) = intervals[0];
        for &(y_start, y_end) in &intervals[1..] {
            if y_start <= cur_end {
                cur_end = cur_end.max(y_end);
            } else {
                covered_y += (cur_end - cur_start).max(0.0);
                cur_start = y_start;
                cur_end = y_end;
            }
        }
        covered_y += (cur_end - cur_start).max(0.0);
        total_area += dx * covered_y;
    }

    total_area
}

fn compute_quadrant_masses(items: &[WeightedItem], vw: f64, vh: f64) -> [f64; 4] {
    let mid_x = vw * 0.5;
    let mid_y = vh * 0.5;
    let quads = [
        RectF64::new(0.0, 0.0, mid_x, mid_y),
        RectF64::new(mid_x, 0.0, vw - mid_x, mid_y),
        RectF64::new(0.0, mid_y, mid_x, vh - mid_y),
        RectF64::new(mid_x, mid_y, vw - mid_x, vh - mid_y),
    ];

    let mut masses = [0.0_f64; 4];
    for item in items {
        let total_area = item.rect.area();
        if total_area <= 1e-9 {
            continue;
        }
        for (q_idx, q_rect) in quads.iter().enumerate() {
            if let Some(inter) = item.rect.intersection(q_rect) {
                masses[q_idx] += item.mass * (inter.area() / total_area);
            }
        }
    }
    masses
}

fn select_skew_targets(
    vp: &NormalizedViewport,
    visible_rects: &[Option<RectF64>],
    items: &[WeightedItem],
    skewed_left: bool,
    vw: f64,
) -> Vec<String> {
    let mut targets: Vec<String> = Vec::new();

    let mut best_container: Option<(f64, &str)> = None;
    for (idx, node) in vp.nodes.iter().enumerate() {
        if is_root_or_metadata_tag(&node.tag_name.to_ascii_lowercase()) {
            continue;
        }
        let Some(vis) = visible_rects[idx] else {
            continue;
        };
        if vis.width >= 0.88 * vw || vis.width < 120.0 {
            continue;
        }
        let pinned_to_skew_side = if skewed_left {
            vis.x < 0.08 * vw && (vw - vis.right()) > 0.20 * vw
        } else {
            (vw - vis.right()) < 0.08 * vw && vis.x > 0.20 * vw
        };
        if pinned_to_skew_side {
            let enclosed_mass: f64 = items
                .iter()
                .filter(|it| vis.contains_rect(&it.rect))
                .map(|it| it.mass)
                .sum();
            if enclosed_mass > 0.0
                && best_container
                    .map(|(best_m, _)| enclosed_mass > best_m)
                    .unwrap_or(true)
            {
                best_container = Some((enclosed_mass, node.selector.as_str()));
            }
        }
    }

    if let Some((_, sel)) = best_container {
        push_unique_selector(&mut targets, sel);
    }

    let mut sorted: Vec<&WeightedItem> = items
        .iter()
        .filter(|it| {
            if skewed_left {
                it.rect.center_x() < vw * 0.5
            } else {
                it.rect.center_x() > vw * 0.5
            }
        })
        .collect();
    sorted.sort_by(|a, b| {
        b.mass
            .partial_cmp(&a.mass)
            .unwrap_or(std::cmp::Ordering::Equal)
    });

    for it in sorted {
        if targets.len() >= 3 {
            break;
        }
        push_unique_selector(&mut targets, &vp.nodes[it.node_idx].selector);
    }

    if targets.is_empty() {
        targets = top_targets_by_area(&vp.nodes, items, 2);
    }
    targets
}

fn select_quadrant_targets(
    nodes: &[NormalizedNode],
    items: &[WeightedItem],
    quad_idx: usize,
    vw: f64,
    vh: f64,
    limit: usize,
) -> Vec<String> {
    let mid_x = vw * 0.5;
    let mid_y = vh * 0.5;
    let q_rect = match quad_idx {
        0 => RectF64::new(0.0, 0.0, mid_x, mid_y),
        1 => RectF64::new(mid_x, 0.0, vw - mid_x, mid_y),
        2 => RectF64::new(0.0, mid_y, mid_x, vh - mid_y),
        _ => RectF64::new(mid_x, mid_y, vw - mid_x, vh - mid_y),
    };

    let mut ranked: Vec<(f64, &str)> = items
        .iter()
        .filter_map(|it| {
            let inter = it.rect.intersection(&q_rect)?;
            let frac = inter.area() / it.rect.area().max(1.0);
            Some((it.mass * frac, nodes[it.node_idx].selector.as_str()))
        })
        .collect();
    ranked.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));

    let mut targets = Vec::new();
    for (_, sel) in ranked {
        if targets.len() >= limit {
            break;
        }
        push_unique_selector(&mut targets, sel);
    }
    targets
}

fn top_targets_by_area(
    nodes: &[NormalizedNode],
    items: &[WeightedItem],
    limit: usize,
) -> Vec<String> {
    let mut ranked: Vec<&WeightedItem> = items.iter().collect();
    ranked.sort_by(|a, b| {
        b.rect
            .area()
            .partial_cmp(&a.rect.area())
            .unwrap_or(std::cmp::Ordering::Equal)
    });

    let mut targets = Vec::new();
    for it in ranked {
        if targets.len() >= limit {
            break;
        }
        push_unique_selector(&mut targets, &nodes[it.node_idx].selector);
    }
    targets
}

fn push_unique_selector(targets: &mut Vec<String>, selector: &str) {
    let trimmed = selector.trim();
    if !trimmed.is_empty() && !targets.iter().any(|existing| existing == trimmed) {
        targets.push(trimmed.to_string());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::ViewportSpec;
    use crate::ir::ComputedStyleSubset;

    fn make_node(
        node_id: usize,
        parent_id: Option<usize>,
        tag: &str,
        selector: &str,
        bounds: RectF64,
        text: &str,
        bg: Rgba,
    ) -> NormalizedNode {
        let style = ComputedStyleSubset {
            background_color: bg,
            ..ComputedStyleSubset::default()
        };
        let effective_bg = if bg.a > 0.0 {
            bg.composite_over(&Rgba::WHITE)
        } else {
            Rgba::WHITE
        };
        NormalizedNode {
            node_id,
            parent_id,
            selector: selector.to_string(),
            tag_name: tag.to_string(),
            role: None,
            is_interactive: matches!(tag, "button" | "a" | "input" | "select" | "textarea"),
            text_content: text.to_string(),
            bounds,
            clip_bounds: None,
            scroll_width: bounds.width,
            scroll_height: bounds.height,
            client_width: bounds.width,
            client_height: bounds.height,
            paint_order: node_id,
            effective_bg,
            style,
            text_boxes: Vec::new(),
        }
    }

    fn make_viewport(name: &str, w: u32, h: u32, nodes: Vec<NormalizedNode>) -> NormalizedViewport {
        NormalizedViewport {
            viewport: ViewportSpec::new(name, w, h),
            doc_scroll_width: f64::from(w),
            doc_scroll_height: f64::from(h),
            nodes,
        }
    }

    #[test]
    fn balanced_centered_layout_scores_high_with_no_faults() {
        let card_bg = Rgba {
            r: 241,
            g: 245,
            b: 249,
            a: 1.0,
        };
        let cta_bg = Rgba {
            r: 15,
            g: 23,
            b: 42,
            a: 1.0,
        };

        let desktop = make_viewport(
            "desktop",
            1280,
            800,
            vec![
                make_node(
                    0,
                    None,
                    "html",
                    "html",
                    RectF64::new(0.0, 0.0, 1280.0, 800.0),
                    "",
                    Rgba::TRANSPARENT,
                ),
                make_node(
                    1,
                    Some(0),
                    "body",
                    "body",
                    RectF64::new(0.0, 0.0, 1280.0, 800.0),
                    "",
                    Rgba::WHITE,
                ),
                make_node(
                    2,
                    Some(1),
                    "div",
                    "#app-shell",
                    RectF64::new(0.0, 0.0, 1280.0, 800.0),
                    "",
                    Rgba::TRANSPARENT,
                ),
                make_node(
                    3,
                    Some(2),
                    "h1",
                    "h1.hero-title",
                    RectF64::new(320.0, 96.0, 640.0, 72.0),
                    "Deterministic Spatial UI Engine",
                    Rgba::TRANSPARENT,
                ),
                make_node(
                    4,
                    Some(2),
                    "p",
                    "p.hero-lead",
                    RectF64::new(350.0, 184.0, 580.0, 56.0),
                    "Eliminate layout slop across every viewport.",
                    Rgba::TRANSPARENT,
                ),
                make_node(
                    5,
                    Some(2),
                    "button",
                    "button.primary-cta",
                    RectF64::new(540.0, 264.0, 200.0, 48.0),
                    "Get Started",
                    cta_bg,
                ),
                make_node(
                    6,
                    Some(2),
                    "div",
                    ".feature-card-1",
                    RectF64::new(100.0, 380.0, 336.0, 240.0),
                    "Collision Free",
                    card_bg,
                ),
                make_node(
                    7,
                    Some(2),
                    "div",
                    ".feature-card-2",
                    RectF64::new(472.0, 380.0, 336.0, 240.0),
                    "Grid Rhythm",
                    card_bg,
                ),
                make_node(
                    8,
                    Some(2),
                    "div",
                    ".feature-card-3",
                    RectF64::new(844.0, 380.0, 336.0, 240.0),
                    "Density Balance",
                    card_bg,
                ),
            ],
        );

        let mobile = make_viewport(
            "mobile",
            390,
            844,
            vec![
                make_node(
                    0,
                    None,
                    "body",
                    "body",
                    RectF64::new(0.0, 0.0, 390.0, 844.0),
                    "",
                    Rgba::WHITE,
                ),
                make_node(
                    1,
                    Some(0),
                    "h1",
                    "h1.hero-title",
                    RectF64::new(20.0, 64.0, 350.0, 88.0),
                    "Deterministic Spatial UI Engine",
                    Rgba::TRANSPARENT,
                ),
                make_node(
                    2,
                    Some(0),
                    "button",
                    "button.primary-cta",
                    RectF64::new(20.0, 176.0, 180.0, 48.0),
                    "Get Started",
                    cta_bg,
                ),
                make_node(
                    3,
                    Some(0),
                    "div",
                    ".feature-card-1",
                    RectF64::new(20.0, 260.0, 350.0, 220.0),
                    "Collision Free",
                    card_bg,
                ),
            ],
        );

        let outcome = evaluate(&[desktop, mobile], &TrenchConfig::default());
        assert!(
            outcome.score >= 0.95,
            "expected clean balanced score >= 0.95, got {}",
            outcome.score
        );
        assert!(
            outcome.faults.is_empty(),
            "expected no faults: {:?}",
            outcome.faults
        );
    }

    #[test]
    fn detects_left_pinned_max_width_layout_missing_auto_margin() {
        let cta_bg = Rgba {
            r: 37,
            g: 99,
            b: 235,
            a: 1.0,
        };
        let card_bg = Rgba {
            r: 243,
            g: 244,
            b: 246,
            a: 1.0,
        };

        let desktop = make_viewport(
            "desktop",
            1280,
            800,
            vec![
                make_node(
                    0,
                    None,
                    "html",
                    "html",
                    RectF64::new(0.0, 0.0, 1280.0, 800.0),
                    "",
                    Rgba::TRANSPARENT,
                ),
                make_node(
                    1,
                    Some(0),
                    "body",
                    "body",
                    RectF64::new(0.0, 0.0, 1280.0, 800.0),
                    "",
                    Rgba::WHITE,
                ),
                make_node(
                    2,
                    Some(1),
                    "main",
                    "main.container",
                    RectF64::new(0.0, 40.0, 520.0, 680.0),
                    "",
                    Rgba::TRANSPARENT,
                ),
                make_node(
                    3,
                    Some(2),
                    "h1",
                    "h1.title",
                    RectF64::new(16.0, 64.0, 480.0, 64.0),
                    "Dashboard Overview",
                    Rgba::TRANSPARENT,
                ),
                make_node(
                    4,
                    Some(2),
                    "p",
                    "p.subtitle",
                    RectF64::new(16.0, 144.0, 480.0, 56.0),
                    "All content is stuck to the left half.",
                    Rgba::TRANSPARENT,
                ),
                make_node(
                    5,
                    Some(2),
                    "button",
                    "button.save",
                    RectF64::new(16.0, 220.0, 180.0, 44.0),
                    "Save Changes",
                    cta_bg,
                ),
                make_node(
                    6,
                    Some(2),
                    "div",
                    ".summary-card",
                    RectF64::new(16.0, 296.0, 488.0, 360.0),
                    "Metrics Summary",
                    card_bg,
                ),
            ],
        );

        let tablet = make_viewport(
            "tablet",
            768,
            1024,
            vec![
                make_node(
                    0,
                    None,
                    "body",
                    "body",
                    RectF64::new(0.0, 0.0, 768.0, 1024.0),
                    "",
                    Rgba::WHITE,
                ),
                make_node(
                    1,
                    Some(0),
                    "main",
                    "main.container",
                    RectF64::new(0.0, 40.0, 460.0, 680.0),
                    "",
                    Rgba::TRANSPARENT,
                ),
                make_node(
                    2,
                    Some(1),
                    "div",
                    ".summary-card",
                    RectF64::new(16.0, 80.0, 428.0, 520.0),
                    "Metrics Summary",
                    card_bg,
                ),
            ],
        );

        let outcome = evaluate(&[desktop, tablet], &TrenchConfig::default());
        assert!(
            outcome.score <= 0.65,
            "expected left-pinned slop score <= 0.65, got {}",
            outcome.score
        );

        let skew_fault = outcome
            .faults
            .iter()
            .find(|f| f.metric == "center_of_mass_x_offset" && f.viewport == "1280x800")
            .expect("expected center_of_mass_x_offset fault on desktop");
        assert_eq!(skew_fault.dim, DimensionKey::DensityBalance);
        assert_eq!(skew_fault.severity, Severity::Error);
        assert!(skew_fault.actual >= 0.24);
        assert!((skew_fault.expected - 0.0).abs() < 1e-9);
        assert!(skew_fault.targets.iter().any(|t| t == "main.container"));
        assert!(skew_fault.hint.contains("左側"));
        assert!(skew_fault.hint.contains("margin: 0 auto"));
    }

    #[test]
    fn detects_right_skewed_visual_mass_imbalance() {
        let dark_card = Rgba {
            r: 17,
            g: 24,
            b: 39,
            a: 1.0,
        };
        let desktop = make_viewport(
            "desktop",
            1280,
            800,
            vec![
                make_node(
                    0,
                    None,
                    "body",
                    "body",
                    RectF64::new(0.0, 0.0, 1280.0, 800.0),
                    "",
                    Rgba::WHITE,
                ),
                make_node(
                    1,
                    Some(0),
                    "aside",
                    "aside.right-drawer",
                    RectF64::new(780.0, 40.0, 460.0, 680.0),
                    "Account Settings",
                    dark_card,
                ),
            ],
        );

        let outcome = evaluate(&[desktop], &TrenchConfig::default());
        assert!(outcome.score <= 0.65);
        let fault = outcome
            .faults
            .iter()
            .find(|f| f.metric == "center_of_mass_x_offset")
            .expect("right-skewed center_of_mass_x_offset fault");
        assert!(fault.hint.contains("右側"));
        assert!(fault.targets.iter().any(|t| t == "aside.right-drawer"));
    }

    #[test]
    fn ignores_full_width_wrappers_when_computing_occupancy_and_mass() {
        let card_bg = Rgba {
            r: 226,
            g: 232,
            b: 240,
            a: 1.0,
        };
        let desktop = make_viewport(
            "desktop",
            1280,
            800,
            vec![
                make_node(
                    0,
                    None,
                    "html",
                    "html",
                    RectF64::new(0.0, 0.0, 1280.0, 800.0),
                    "",
                    Rgba::TRANSPARENT,
                ),
                make_node(
                    1,
                    Some(0),
                    "body",
                    "body",
                    RectF64::new(0.0, 0.0, 1280.0, 800.0),
                    "",
                    Rgba::WHITE,
                ),
                make_node(
                    2,
                    Some(1),
                    "div",
                    "div.full-wrapper",
                    RectF64::new(0.0, 0.0, 1280.0, 800.0),
                    "",
                    Rgba::TRANSPARENT,
                ),
                make_node(
                    3,
                    Some(2),
                    "div",
                    ".left-card-top",
                    RectF64::new(20.0, 40.0, 360.0, 300.0),
                    "Panel A",
                    card_bg,
                ),
                make_node(
                    4,
                    Some(2),
                    "div",
                    ".left-card-bottom",
                    RectF64::new(20.0, 380.0, 360.0, 320.0),
                    "Panel B",
                    card_bg,
                ),
            ],
        );

        let outcome = evaluate(&[desktop], &TrenchConfig::default());
        assert!(outcome
            .faults
            .iter()
            .any(|f| f.metric == "center_of_mass_x_offset"));
        assert!(!outcome
            .faults
            .iter()
            .any(|f| f.metric == "content_occupancy_ratio"));
    }

    #[test]
    fn detects_overcrowded_first_view_occupancy_above_85_percent() {
        let tile_bg = Rgba {
            r: 229,
            g: 231,
            b: 235,
            a: 1.0,
        };
        let mut nodes = vec![make_node(
            0,
            None,
            "body",
            "body",
            RectF64::new(0.0, 0.0, 1280.0, 800.0),
            "",
            Rgba::WHITE,
        )];

        let mut id = 1;
        for row in 0..4 {
            for col in 0..4 {
                let x = 10.0 + f64::from(col) * 318.0;
                let y = 10.0 + f64::from(row) * 198.0;
                nodes.push(make_node(
                    id,
                    Some(0),
                    "div",
                    &format!(".dense-tile-{id}"),
                    RectF64::new(x, y, 308.0, 188.0),
                    "Dense metric block",
                    tile_bg,
                ));
                id += 1;
            }
        }

        let desktop = make_viewport("desktop", 1280, 800, nodes);
        let outcome = evaluate(&[desktop], &TrenchConfig::default());

        assert!(
            outcome.score <= 0.65,
            "expected overcrowded score <= 0.65, got {}",
            outcome.score
        );
        let occ_fault = outcome
            .faults
            .iter()
            .find(|f| f.metric == "content_occupancy_ratio")
            .expect("expected overcrowded content_occupancy_ratio fault");
        assert!(occ_fault.actual > 0.85);
        assert!((occ_fault.expected - 0.85).abs() < 1e-9);
        assert!(occ_fault.hint.contains("過密"));
    }

    #[test]
    fn detects_extreme_dead_space_occupancy_below_4_percent() {
        let btn_bg = Rgba {
            r: 15,
            g: 23,
            b: 42,
            a: 1.0,
        };
        let desktop = make_viewport(
            "desktop",
            1280,
            800,
            vec![
                make_node(
                    0,
                    None,
                    "body",
                    "body",
                    RectF64::new(0.0, 0.0, 1280.0, 800.0),
                    "",
                    Rgba::WHITE,
                ),
                make_node(
                    1,
                    Some(0),
                    "button",
                    "button#tiny-action",
                    RectF64::new(590.0, 382.0, 100.0, 36.0),
                    "OK",
                    btn_bg,
                ),
            ],
        );

        let outcome = evaluate(&[desktop], &TrenchConfig::default());
        assert!(
            outcome.score <= 0.65,
            "expected extreme sparse score <= 0.65, got {}",
            outcome.score
        );
        let occ_fault = outcome
            .faults
            .iter()
            .find(|f| f.metric == "content_occupancy_ratio")
            .expect("expected sparse content_occupancy_ratio fault");
        assert!(occ_fault.actual < 0.04);
        assert!((occ_fault.expected - 0.04).abs() < 1e-9);
        assert_eq!(occ_fault.targets, vec!["button#tiny-action".to_string()]);
        assert!(occ_fault.hint.contains("空白"));
    }

    #[test]
    fn contrast_weight_shifts_center_of_mass_toward_high_contrast_cluster() {
        let high_contrast_dark = Rgba {
            r: 10,
            g: 15,
            b: 28,
            a: 1.0,
        };
        let faint_surface = Rgba {
            r: 252,
            g: 252,
            b: 253,
            a: 1.0,
        };

        let left_heavy = make_node(
            1,
            Some(0),
            "div",
            "#heavy-left-panel",
            RectF64::new(40.0, 100.0, 400.0, 500.0),
            "Primary Dark Surface",
            high_contrast_dark,
        );
        let mut right_faint = make_node(
            2,
            Some(0),
            "div",
            "#faint-right-watermark",
            RectF64::new(840.0, 100.0, 400.0, 500.0),
            "",
            faint_surface,
        );
        right_faint.style.opacity = 0.06;

        let desktop = make_viewport(
            "desktop",
            1280,
            800,
            vec![
                make_node(
                    0,
                    None,
                    "body",
                    "body",
                    RectF64::new(0.0, 0.0, 1280.0, 800.0),
                    "",
                    Rgba::WHITE,
                ),
                left_heavy,
                right_faint,
            ],
        );

        let outcome = evaluate(&[desktop], &TrenchConfig::default());
        assert!(
            outcome
                .faults
                .iter()
                .any(|f| f.metric == "center_of_mass_x_offset"),
            "high-contrast left mass should dominate faint right watermark and trigger x-offset fault"
        );
    }

    #[test]
    fn detects_single_quadrant_corner_mass_concentration() {
        let card_bg = Rgba {
            r: 30,
            g: 41,
            b: 59,
            a: 1.0,
        };
        let desktop = make_viewport(
            "desktop",
            1280,
            800,
            vec![
                make_node(
                    0,
                    None,
                    "body",
                    "body",
                    RectF64::new(0.0, 0.0, 1280.0, 800.0),
                    "",
                    Rgba::WHITE,
                ),
                make_node(
                    1,
                    Some(0),
                    "div",
                    ".corner-box-1",
                    RectF64::new(16.0, 16.0, 320.0, 140.0),
                    "Top-left widget A",
                    card_bg,
                ),
                make_node(
                    2,
                    Some(0),
                    "div",
                    ".corner-box-2",
                    RectF64::new(16.0, 172.0, 320.0, 140.0),
                    "Top-left widget B",
                    card_bg,
                ),
            ],
        );

        let outcome = evaluate(&[desktop], &TrenchConfig::default());
        assert!(outcome.score <= 0.50);
        let quad_fault = outcome
            .faults
            .iter()
            .find(|f| f.metric == "quadrant_mass_concentration")
            .expect("expected quadrant_mass_concentration fault");
        assert!(quad_fault.actual > 0.85);
        assert!(quad_fault.hint.contains("左上象限"));
    }

    #[test]
    fn handles_empty_viewports_below_fold_nodes_and_overlapping_union() {
        assert_eq!(
            evaluate(&[], &TrenchConfig::default()),
            MetricOutcome::clean()
        );

        let below_fold = make_viewport(
            "desktop",
            1280,
            800,
            vec![
                make_node(
                    0,
                    None,
                    "body",
                    "body",
                    RectF64::new(0.0, 0.0, 1280.0, 1600.0),
                    "",
                    Rgba::WHITE,
                ),
                make_node(
                    1,
                    Some(0),
                    "div",
                    ".footer-card",
                    RectF64::new(0.0, 920.0, 300.0, 200.0),
                    "Below fold",
                    Rgba::BLACK,
                ),
            ],
        );
        assert_eq!(
            evaluate(&[below_fold], &TrenchConfig::default()),
            MetricOutcome::clean()
        );

        let r1 = RectF64::new(100.0, 100.0, 200.0, 100.0);
        let r2 = RectF64::new(150.0, 100.0, 200.0, 100.0);
        let union = exact_rectangles_union_area(&[r1, r2]);
        assert!((union - 25_000.0).abs() < 1e-6);
    }
}
