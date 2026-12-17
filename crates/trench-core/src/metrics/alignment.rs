use std::collections::{HashMap, HashSet};

use crate::config::TrenchConfig;
use crate::ir::{
    DimensionKey, MetricOutcome, NormalizedNode, NormalizedViewport, PositionMode, Severity,
    SpatialFault,
};
use crate::spatial::index::SpatialIndex;

const ALIGN_TOL_PX: f64 = 1.0;
const NEAR_MISS_MIN_PX: f64 = 1.0;
const NEAR_MISS_MAX_PX: f64 = 8.0;
const INDENT_EXEMPT_PX: f64 = 16.0;
const EPS: f64 = 1e-6;
const CROSS_PARENT_MAX_GAP_PX: f64 = 120.0;
const BOX_RIGHT_CHECK_MIN_WIDTH_PX: f64 = 120.0;

pub fn evaluate(viewports: &[NormalizedViewport], config: &TrenchConfig) -> MetricOutcome {
    if viewports.is_empty() {
        return MetricOutcome::clean();
    }

    let mut all_faults = Vec::new();
    let mut vp_scores = Vec::with_capacity(viewports.len());

    for vp in viewports {
        let (score, faults) = evaluate_viewport(vp, config);
        vp_scores.push(score);
        all_faults.extend(faults);
    }

    all_faults.sort_by(|a, b| {
        a.severity.cmp(&b.severity).then_with(|| {
            b.actual
                .partial_cmp(&a.actual)
                .unwrap_or(std::cmp::Ordering::Equal)
        })
    });

    let mean_score = vp_scores.iter().sum::<f64>() / (vp_scores.len() as f64);
    MetricOutcome {
        score: mean_score.clamp(0.0, 1.0),
        faults: all_faults,
    }
}

fn evaluate_viewport(vp: &NormalizedViewport, config: &TrenchConfig) -> (f64, Vec<SpatialFault>) {
    let nodes = &vp.nodes;
    if nodes.len() < 2 {
        return (1.0, Vec::new());
    }

    let mut id_to_idx: HashMap<usize, usize> = HashMap::with_capacity(nodes.len());
    let mut has_children: HashSet<usize> = HashSet::new();
    for (idx, n) in nodes.iter().enumerate() {
        id_to_idx.insert(n.node_id, idx);
        if let Some(pid) = n.parent_id {
            has_children.insert(pid);
        }
    }

    let eligible: Vec<usize> = nodes
        .iter()
        .enumerate()
        .filter_map(|(idx, n)| {
            if is_candidate_node(n) {
                Some(idx)
            } else {
                None
            }
        })
        .collect();

    if eligible.len() < 2 {
        return (1.0, Vec::new());
    }

    let vp_label = vp.viewport.label();
    let grid_px = if config.base_grid_px > 0.0 {
        config.base_grid_px
    } else {
        4.0
    };

    let mut faults = Vec::new();
    let mut evaluated_pairs: usize = 0;

    // 1. Vertical stack alignment within each parent container.
    let mut by_parent: HashMap<Option<usize>, Vec<usize>> = HashMap::new();
    for &idx in &eligible {
        by_parent.entry(nodes[idx].parent_id).or_default().push(idx);
    }

    let mut parent_keys: Vec<Option<usize>> = by_parent.keys().copied().collect();
    parent_keys.sort();

    for pid in parent_keys {
        let Some(mut group) = by_parent.remove(&pid) else {
            continue;
        };
        if group.len() < 2 {
            continue;
        }
        group.sort_by(|&a, &b| {
            nodes[a]
                .bounds
                .y
                .partial_cmp(&nodes[b].bounds.y)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| {
                    nodes[a]
                        .bounds
                        .x
                        .partial_cmp(&nodes[b].bounds.x)
                        .unwrap_or(std::cmp::Ordering::Equal)
                })
        });

        let parent_node = pid.and_then(|id| id_to_idx.get(&id)).map(|&i| &nodes[i]);
        check_vertical_stack_group(
            &group,
            nodes,
            parent_node,
            &vp_label,
            grid_px,
            &mut evaluated_pairs,
            &mut faults,
        );
    }

    // 2. Horizontal row alignment across same-parent siblings and nearby Y-band visual peers.
    let spatial_index = SpatialIndex::build(nodes);
    check_horizontal_rows(
        &eligible,
        nodes,
        &id_to_idx,
        &has_children,
        &spatial_index,
        &vp_label,
        &mut evaluated_pairs,
        &mut faults,
    );

    if faults.is_empty() {
        return (1.0, faults);
    }

    let total_penalty: f64 = faults.iter().map(|f| fault_penalty(f.actual)).sum();
    let norm_scale = ((evaluated_pairs.max(4) as f64) / 4.0).sqrt();
    let score = (-total_penalty / norm_scale).exp().clamp(0.0, 1.0);
    (score, faults)
}

fn is_candidate_node(node: &NormalizedNode) -> bool {
    if node.bounds.width <= 1.0 || node.bounds.height <= 1.0 {
        return false;
    }
    if node.style.opacity <= 0.01 {
        return false;
    }
    let display = node.style.display.trim();
    if display.eq_ignore_ascii_case("none") || display.eq_ignore_ascii_case("contents") {
        return false;
    }
    if node.style.visibility.trim().eq_ignore_ascii_case("hidden") {
        return false;
    }
    if matches!(node.style.position, PositionMode::Fixed) {
        return false;
    }
    !matches!(
        node.tag_name.as_str(),
        "html" | "body" | "head" | "script" | "style" | "meta" | "link" | "noscript"
    )
}

fn is_transparent_wrapper(node: &NormalizedNode, has_children: &HashSet<usize>) -> bool {
    has_children.contains(&node.node_id)
        && !node.is_interactive
        && node.style.background_color.a <= 0.01
        && node.text_boxes.is_empty()
}

fn is_box_or_control(node: &NormalizedNode) -> bool {
    node.is_interactive
        || node.style.background_color.a > 0.01
        || matches!(
            node.tag_name.as_str(),
            "div"
                | "section"
                | "article"
                | "form"
                | "header"
                | "footer"
                | "aside"
                | "nav"
                | "table"
                | "fieldset"
        )
}

fn is_near_miss(delta: f64) -> bool {
    (NEAR_MISS_MIN_PX - EPS..=NEAR_MISS_MAX_PX + EPS).contains(&delta)
        && delta < INDENT_EXEMPT_PX - EPS
}

fn is_vertically_stacked(a: &NormalizedNode, b: &NormalizedNode) -> bool {
    let y_overlap =
        (a.bounds.bottom().min(b.bounds.bottom()) - a.bounds.y.max(b.bounds.y)).max(0.0);
    let min_h = a.bounds.height.min(b.bounds.height);
    if y_overlap >= 0.4 * min_h {
        return false;
    }
    let x_overlap = a.bounds.right().min(b.bounds.right()) - a.bounds.x.max(b.bounds.x);
    x_overlap > 0.0
        || (a.bounds.x - b.bounds.x).abs() <= NEAR_MISS_MAX_PX + EPS
        || (a.bounds.right() - b.bounds.right()).abs() <= NEAR_MISS_MAX_PX + EPS
        || (a.bounds.center_x() - b.bounds.center_x()).abs() <= NEAR_MISS_MAX_PX + EPS
}

fn is_center_aligned_x(a: &NormalizedNode, b: &NormalizedNode) -> bool {
    let dx_center = (a.bounds.center_x() - b.bounds.center_x()).abs();
    let dw = (a.bounds.width - b.bounds.width).abs();
    if dw > 0.5 {
        dx_center <= ALIGN_TOL_PX + EPS
    } else {
        dx_center < ALIGN_TOL_PX - EPS
    }
}

fn is_right_anchored_pair(
    a: &NormalizedNode,
    b: &NormalizedNode,
    parent: Option<&NormalizedNode>,
) -> bool {
    if let Some(p) = parent {
        let content_left = p.bounds.x + p.style.padding_left;
        let content_right = p.bounds.right() - p.style.padding_right;
        let min_x = a.bounds.x.min(b.bounds.x);
        let max_right = a.bounds.right().max(b.bounds.right());
        min_x > content_left + INDENT_EXEMPT_PX && max_right >= content_right - 32.0
    } else {
        a.bounds.x.min(b.bounds.x) > 80.0
    }
}

fn is_intentionally_right_aligned(
    a: &NormalizedNode,
    b: &NormalizedNode,
    parent: Option<&NormalizedNode>,
) -> bool {
    let dx_right = (a.bounds.right() - b.bounds.right()).abs();
    if dx_right >= ALIGN_TOL_PX - EPS {
        return false;
    }
    if let Some(p) = parent {
        let content_width =
            (p.bounds.width - p.style.padding_left - p.style.padding_right).max(1.0);
        let max_w = a.bounds.width.max(b.bounds.width);
        is_right_anchored_pair(a, b, parent) && max_w < 0.75 * content_width
    } else {
        false
    }
}

fn check_vertical_stack_group(
    group: &[usize],
    nodes: &[NormalizedNode],
    parent_node: Option<&NormalizedNode>,
    vp_label: &str,
    grid_px: f64,
    evaluated_pairs: &mut usize,
    faults: &mut Vec<SpatialFault>,
) {
    for j in 1..group.len() {
        let curr = &nodes[group[j]];
        let stacked_prevs: Vec<&NormalizedNode> = group[..j]
            .iter()
            .rev()
            .map(|&idx| &nodes[idx])
            .filter(|prev| is_vertically_stacked(prev, curr))
            .collect();

        if stacked_prevs.is_empty() {
            continue;
        }
        *evaluated_pairs += 1;

        // Exemption 1: Center-aligned (`center_x` delta <= 1.0px) with any stacked sibling.
        if stacked_prevs
            .iter()
            .any(|prev| is_center_aligned_x(prev, curr))
        {
            continue;
        }

        // Check primary horizontal alignment (left edge, or intentional right alignment).
        let left_or_right_anchored = stacked_prevs.iter().any(|prev| {
            let dx_left = (prev.bounds.x - curr.bounds.x).abs();
            dx_left < ALIGN_TOL_PX - EPS || is_intentionally_right_aligned(prev, curr, parent_node)
        });

        if !left_or_right_anchored {
            // Look for nearest preceding stacked sibling with a 1..=8px near-miss on left or right edge.
            if let Some((anchor, metric, delta)) = stacked_prevs.iter().find_map(|&prev| {
                let dx_left = (prev.bounds.x - curr.bounds.x).abs();
                let dx_right = (prev.bounds.right() - curr.bounds.right()).abs();
                if is_near_miss(dx_left) {
                    Some((prev, "left_edge_delta_px", dx_left))
                } else if dx_left > NEAR_MISS_MAX_PX + EPS
                    && is_near_miss(dx_right)
                    && is_right_anchored_pair(prev, curr, parent_node)
                {
                    Some((prev, "right_edge_delta_px", dx_right))
                } else {
                    None
                }
            }) {
                faults.push(make_vertical_fault(
                    vp_label, anchor, curr, metric, delta, grid_px,
                ));
            }
            continue;
        }

        // Left edge is aligned with at least one stacked sibling; check box-sizing / right-edge slip
        // on full-sized controls or container boxes sharing the same left edge.
        if curr.bounds.width >= BOX_RIGHT_CHECK_MIN_WIDTH_PX && is_box_or_control(curr) {
            let left_aligned_boxes: Vec<&NormalizedNode> = stacked_prevs
                .iter()
                .copied()
                .filter(|prev| {
                    (prev.bounds.x - curr.bounds.x).abs() < ALIGN_TOL_PX - EPS
                        && prev.bounds.width >= BOX_RIGHT_CHECK_MIN_WIDTH_PX
                        && is_box_or_control(prev)
                })
                .collect();

            let right_matched = left_aligned_boxes
                .iter()
                .any(|prev| (prev.bounds.right() - curr.bounds.right()).abs() < ALIGN_TOL_PX - EPS);

            if !right_matched {
                if let Some((anchor, delta)) = left_aligned_boxes.iter().find_map(|&prev| {
                    let dx_right = (prev.bounds.right() - curr.bounds.right()).abs();
                    if is_near_miss(dx_right) {
                        Some((prev, dx_right))
                    } else {
                        None
                    }
                }) {
                    faults.push(make_vertical_fault(
                        vp_label,
                        anchor,
                        curr,
                        "right_edge_delta_px",
                        delta,
                        grid_px,
                    ));
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn check_horizontal_rows(
    eligible: &[usize],
    nodes: &[NormalizedNode],
    id_to_idx: &HashMap<usize, usize>,
    has_children: &HashSet<usize>,
    spatial_index: &SpatialIndex,
    vp_label: &str,
    evaluated_pairs: &mut usize,
    faults: &mut Vec<SpatialFault>,
) {
    let eligible_set: HashSet<usize> = eligible.iter().copied().collect();
    let mut sorted = eligible.to_vec();
    sorted.sort_by(|&a, &b| {
        nodes[a]
            .bounds
            .x
            .partial_cmp(&nodes[b].bounds.x)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| {
                nodes[a]
                    .bounds
                    .y
                    .partial_cmp(&nodes[b].bounds.y)
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
    });

    // Pass 1: Same-parent horizontal row siblings.
    let mut flagged_pairs: Vec<(usize, usize)> = Vec::new();
    let mut has_same_parent_row_peer: HashSet<usize> = HashSet::new();

    for &curr_idx in &sorted {
        let curr = &nodes[curr_idx];
        let band_hits = spatial_index.query_band_y(curr.bounds.y, curr.bounds.bottom());

        let mut same_parent_prevs: Vec<usize> = band_hits
            .into_iter()
            .filter(|&p_idx| {
                p_idx != curr_idx
                    && eligible_set.contains(&p_idx)
                    && nodes[p_idx].parent_id == curr.parent_id
                    && is_horizontal_row_peer(&nodes[p_idx], curr, true)
            })
            .collect();

        if same_parent_prevs.is_empty() {
            continue;
        }
        has_same_parent_row_peer.insert(curr_idx);
        for &p_idx in &same_parent_prevs {
            has_same_parent_row_peer.insert(p_idx);
        }

        // Order closest-in-X first.
        same_parent_prevs.sort_by(|&a, &b| {
            nodes[b]
                .bounds
                .right()
                .partial_cmp(&nodes[a].bounds.right())
                .unwrap_or(std::cmp::Ordering::Equal)
        });

        *evaluated_pairs += 1;
        evaluate_horizontal_candidate(
            curr_idx,
            &same_parent_prevs,
            nodes,
            vp_label,
            &mut flagged_pairs,
            faults,
        );
    }

    // Pass 2: Cross-parent nearby visual atoms on the same Y band (when `curr` has no preceding
    // same-parent horizontal sibling, e.g., elements wrapped in separate column wrappers).
    for &curr_idx in &sorted {
        let curr = &nodes[curr_idx];
        if is_transparent_wrapper(curr, has_children) {
            continue;
        }

        let band_hits = spatial_index.query_band_y(curr.bounds.y, curr.bounds.bottom());
        let has_preceding_sibling = band_hits.iter().any(|&p_idx| {
            p_idx != curr_idx
                && eligible_set.contains(&p_idx)
                && nodes[p_idx].parent_id == curr.parent_id
                && is_horizontal_row_peer(&nodes[p_idx], curr, true)
        });
        if has_preceding_sibling {
            continue;
        }

        let mut cross_prevs: Vec<usize> = band_hits
            .iter()
            .copied()
            .filter(|&p_idx| {
                if p_idx == curr_idx || !eligible_set.contains(&p_idx) {
                    return false;
                }
                let prev = &nodes[p_idx];
                if prev.parent_id == curr.parent_id || is_transparent_wrapper(prev, has_children) {
                    return false;
                }
                if is_related_ancestor_descendant(p_idx, curr_idx, nodes, id_to_idx) {
                    return false;
                }
                if !is_horizontal_row_peer(prev, curr, false) {
                    return false;
                }
                let gap = curr.bounds.x - prev.bounds.right();
                if gap > CROSS_PARENT_MAX_GAP_PX {
                    return false;
                }
                // Ensure no intervening non-wrapper visual element sits horizontally between `prev` and `curr`.
                !band_hits.iter().any(|&mid_idx| {
                    if mid_idx == p_idx || mid_idx == curr_idx || !eligible_set.contains(&mid_idx) {
                        return false;
                    }
                    let mid = &nodes[mid_idx];
                    if is_transparent_wrapper(mid, has_children) {
                        return false;
                    }
                    if is_related_ancestor_descendant(mid_idx, p_idx, nodes, id_to_idx)
                        || is_related_ancestor_descendant(mid_idx, curr_idx, nodes, id_to_idx)
                    {
                        return false;
                    }
                    mid.bounds.x >= prev.bounds.right() - 0.5
                        && mid.bounds.right() <= curr.bounds.x + 0.5
                })
            })
            .collect();

        if cross_prevs.is_empty() {
            continue;
        }

        cross_prevs.sort_by(|&a, &b| {
            nodes[b]
                .bounds
                .right()
                .partial_cmp(&nodes[a].bounds.right())
                .unwrap_or(std::cmp::Ordering::Equal)
        });

        // Filter out cross-parent pairs already accounted for by an ancestor horizontal fault.
        cross_prevs.retain(|&p_idx| {
            !ancestor_pair_already_flagged(p_idx, curr_idx, &flagged_pairs, nodes, id_to_idx)
        });

        if cross_prevs.is_empty() {
            continue;
        }

        *evaluated_pairs += 1;
        evaluate_horizontal_candidate(
            curr_idx,
            &cross_prevs,
            nodes,
            vp_label,
            &mut flagged_pairs,
            faults,
        );
    }
}

fn is_horizontal_row_peer(
    left: &NormalizedNode,
    right: &NormalizedNode,
    same_parent: bool,
) -> bool {
    // `left` must lie strictly to the left of `right` without horizontal overlap.
    if left.bounds.right() > right.bounds.x + 0.5 {
        return false;
    }
    let y_overlap =
        left.bounds.bottom().min(right.bounds.bottom()) - left.bounds.y.max(right.bounds.y);
    let min_h = left.bounds.height.min(right.bounds.height);
    let max_h = left.bounds.height.max(right.bounds.height);
    if y_overlap < 0.25 * min_h {
        return false;
    }
    let max_ratio = if same_parent { 6.0 } else { 3.5 };
    max_h <= max_ratio * min_h
}

fn is_horizontally_aligned_y(a: &NormalizedNode, b: &NormalizedNode) -> bool {
    let dy_top = (a.bounds.y - b.bounds.y).abs();
    let dy_center = (a.bounds.center_y() - b.bounds.center_y()).abs();
    let dy_bottom = (a.bounds.bottom() - b.bounds.bottom()).abs();
    let dh = (a.bounds.height - b.bounds.height).abs();

    if dy_top < ALIGN_TOL_PX - EPS || dy_bottom < ALIGN_TOL_PX - EPS {
        return true;
    }
    let max_h = a.bounds.height.max(b.bounds.height);
    let min_h = a.bounds.height.min(b.bounds.height);
    if max_h <= 3.5 * min_h {
        if dh > 0.5 && dy_center <= ALIGN_TOL_PX + EPS {
            return true;
        }
        if dh <= 0.5 && dy_center < ALIGN_TOL_PX - EPS {
            return true;
        }
    }
    // CSS `align-items: baseline` check when font sizes meaningfully differ.
    if (a.style.font_size_px - b.style.font_size_px).abs() >= 2.0 {
        let base_a = estimate_baseline_y(a);
        let base_b = estimate_baseline_y(b);
        if (base_a - base_b).abs() <= 1.5 {
            return true;
        }
    }
    false
}

fn estimate_baseline_y(node: &NormalizedNode) -> f64 {
    let line_top = node
        .text_boxes
        .first()
        .map(|tb| tb.bounds.y)
        .unwrap_or(node.bounds.y + node.style.padding_top);
    let font_px = node.style.font_size_px.max(1.0);
    let line_h = if node.style.line_height_px > 0.0 {
        node.style.line_height_px
    } else {
        (node.bounds.height - node.style.padding_top - node.style.padding_bottom).max(font_px)
    };
    line_top + 0.5 * (line_h - font_px).max(0.0) + 0.8 * font_px
}

fn evaluate_horizontal_candidate(
    curr_idx: usize,
    prev_indices: &[usize],
    nodes: &[NormalizedNode],
    vp_label: &str,
    flagged_pairs: &mut Vec<(usize, usize)>,
    faults: &mut Vec<SpatialFault>,
) {
    let curr = &nodes[curr_idx];
    if prev_indices
        .iter()
        .any(|&p_idx| is_horizontally_aligned_y(&nodes[p_idx], curr))
    {
        return;
    }

    for &p_idx in prev_indices {
        let prev = &nodes[p_idx];
        if let Some((metric, delta)) = classify_horizontal_near_miss(prev, curr) {
            flagged_pairs.push((p_idx, curr_idx));
            faults.push(make_horizontal_fault(vp_label, prev, curr, metric, delta));
            break;
        }
    }
}

fn classify_horizontal_near_miss(
    a: &NormalizedNode,
    b: &NormalizedNode,
) -> Option<(&'static str, f64)> {
    let dy_top = (a.bounds.y - b.bounds.y).abs();
    let dy_bottom = (a.bounds.bottom() - b.bounds.bottom()).abs();
    let max_h = a.bounds.height.max(b.bounds.height);
    let min_h = a.bounds.height.min(b.bounds.height);
    let dy_center = if max_h <= 3.5 * min_h {
        (a.bounds.center_y() - b.bounds.center_y()).abs()
    } else {
        f64::INFINITY
    };

    let min_dy = dy_top.min(dy_center).min(dy_bottom);
    if !is_near_miss(min_dy) {
        return None;
    }

    let prefer_center_on_tie = a.is_interactive || b.is_interactive || max_h <= 64.0;
    if (dy_top - dy_center).abs() <= EPS && (dy_top - min_dy).abs() <= EPS {
        if prefer_center_on_tie {
            Some(("center_y_delta_px", dy_center))
        } else {
            Some(("top_edge_delta_px", dy_top))
        }
    } else if (dy_center - min_dy).abs() <= EPS {
        Some(("center_y_delta_px", dy_center))
    } else if (dy_top - min_dy).abs() <= EPS {
        Some(("top_edge_delta_px", dy_top))
    } else {
        Some(("bottom_edge_delta_px", dy_bottom))
    }
}

fn collect_ancestors_inclusive(
    start_idx: usize,
    nodes: &[NormalizedNode],
    id_to_idx: &HashMap<usize, usize>,
) -> HashSet<usize> {
    let mut set = HashSet::new();
    let mut cur_opt = Some(start_idx);
    let mut steps = 0usize;
    while let Some(idx) = cur_opt {
        if !set.insert(idx) || steps > 256 {
            break;
        }
        steps += 1;
        cur_opt = nodes[idx]
            .parent_id
            .and_then(|pid| id_to_idx.get(&pid).copied());
    }
    set
}

fn is_related_ancestor_descendant(
    a_idx: usize,
    b_idx: usize,
    nodes: &[NormalizedNode],
    id_to_idx: &HashMap<usize, usize>,
) -> bool {
    let anc_a = collect_ancestors_inclusive(a_idx, nodes, id_to_idx);
    if anc_a.contains(&b_idx) {
        return true;
    }
    let anc_b = collect_ancestors_inclusive(b_idx, nodes, id_to_idx);
    anc_b.contains(&a_idx)
}

fn ancestor_pair_already_flagged(
    a_idx: usize,
    b_idx: usize,
    flagged_pairs: &[(usize, usize)],
    nodes: &[NormalizedNode],
    id_to_idx: &HashMap<usize, usize>,
) -> bool {
    if flagged_pairs.is_empty() {
        return false;
    }
    let anc_a = collect_ancestors_inclusive(a_idx, nodes, id_to_idx);
    let anc_b = collect_ancestors_inclusive(b_idx, nodes, id_to_idx);
    flagged_pairs
        .iter()
        .any(|(fp_a, fp_b)| anc_a.contains(fp_a) && anc_b.contains(fp_b))
}

fn round_px(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

fn fmt_px(v: f64) -> String {
    let r = round_px(v);
    if (r - r.round()).abs() < 0.01 {
        format!("{}", r.round() as i64)
    } else {
        format!("{r}")
    }
}

fn severity_for_delta(delta: f64) -> Severity {
    if delta >= 5.0 - EPS {
        Severity::Error
    } else {
        Severity::Warn
    }
}

fn fault_penalty(delta: f64) -> f64 {
    0.22 + 0.075 * delta.clamp(NEAR_MISS_MIN_PX, NEAR_MISS_MAX_PX)
}

fn make_vertical_fault(
    vp_label: &str,
    anchor: &NormalizedNode,
    target: &NormalizedNode,
    metric: &str,
    delta: f64,
    grid_px: f64,
) -> SpatialFault {
    let actual = round_px(delta);
    let d_str = fmt_px(actual);
    let g_str = fmt_px(grid_px);
    let hint = match metric {
        "right_edge_delta_px" => format!(
            "{}（right={}px）と {}（right={}px）の右端が {}px ずれています。box-sizing: border-box や width・margin-right の指定を統一して右端を揃えてください。",
            anchor.selector,
            fmt_px(anchor.bounds.right()),
            target.selector,
            fmt_px(target.bounds.right()),
            d_str
        ),
        _ => format!(
            "{}（x={}px）と {}（x={}px）の左端が {}px ずれています。親コンテナの padding-left や対象要素の margin-left を統一し、基準グリッド（{}px）に沿って左端を揃えてください。",
            anchor.selector,
            fmt_px(anchor.bounds.x),
            target.selector,
            fmt_px(target.bounds.x),
            d_str,
            g_str
        ),
    };

    SpatialFault {
        dim: DimensionKey::Alignment,
        viewport: vp_label.to_string(),
        severity: severity_for_delta(actual),
        targets: vec![anchor.selector.clone(), target.selector.clone()],
        metric: metric.to_string(),
        actual,
        expected: 0.0,
        hint,
    }
}

fn make_horizontal_fault(
    vp_label: &str,
    anchor: &NormalizedNode,
    target: &NormalizedNode,
    metric: &str,
    delta: f64,
) -> SpatialFault {
    let actual = round_px(delta);
    let d_str = fmt_px(actual);
    let hint = match metric {
        "top_edge_delta_px" => format!(
            "{}（y={}px）と {}（y={}px）の上端が {}px ずれています。横並びコンテナの align-items: flex-start や要素の margin-top を確認して上端を揃えてください。",
            anchor.selector,
            fmt_px(anchor.bounds.y),
            target.selector,
            fmt_px(target.bounds.y),
            d_str
        ),
        "bottom_edge_delta_px" => format!(
            "{}（bottom={}px）と {}（bottom={}px）の下端が {}px ずれています。横並びコンテナの align-items: flex-end または baseline 指定を確認して下端を揃えてください。",
            anchor.selector,
            fmt_px(anchor.bounds.bottom()),
            target.selector,
            fmt_px(target.bounds.bottom()),
            d_str
        ),
        _ => format!(
            "{}（center_y={}px）と {}（center_y={}px）の垂直中央が {}px ずれています。親コンテナに display: flex; align-items: center を指定するか、line-height・padding を調整して上下中心を揃えてください。",
            anchor.selector,
            fmt_px(anchor.bounds.center_y()),
            target.selector,
            fmt_px(target.bounds.center_y()),
            d_str
        ),
    };

    SpatialFault {
        dim: DimensionKey::Alignment,
        viewport: vp_label.to_string(),
        severity: severity_for_delta(actual),
        targets: vec![anchor.selector.clone(), target.selector.clone()],
        metric: metric.to_string(),
        actual,
        expected: 0.0,
        hint,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{TrenchConfig, ViewportSpec};
    use crate::ir::{ComputedStyleSubset, RectF64, Rgba};

    fn make_node(
        node_id: usize,
        parent_id: Option<usize>,
        tag_name: &str,
        selector: &str,
        bounds: RectF64,
    ) -> NormalizedNode {
        let is_interactive = matches!(tag_name, "button" | "a" | "input" | "select" | "textarea");
        NormalizedNode {
            node_id,
            parent_id,
            selector: selector.to_string(),
            tag_name: tag_name.to_string(),
            role: None,
            is_interactive,
            text_content: String::new(),
            bounds,
            clip_bounds: None,
            scroll_width: bounds.width,
            scroll_height: bounds.height,
            client_width: bounds.width,
            client_height: bounds.height,
            paint_order: node_id,
            effective_bg: Rgba::WHITE,
            style: ComputedStyleSubset::default(),
            text_boxes: Vec::new(),
        }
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
    fn clean_aligned_layout_scores_one() {
        let vp = make_viewport(vec![
            make_node(
                1,
                None,
                "div",
                ".card",
                RectF64::new(40.0, 40.0, 400.0, 240.0),
            ),
            make_node(
                2,
                Some(1),
                "h2",
                ".card-title",
                RectF64::new(64.0, 64.0, 240.0, 32.0),
            ),
            make_node(
                3,
                Some(1),
                "p",
                ".card-body",
                RectF64::new(64.0, 108.0, 320.0, 48.0),
            ),
            make_node(
                4,
                Some(1),
                "div",
                ".card-actions",
                RectF64::new(64.0, 176.0, 240.0, 40.0),
            ),
            make_node(
                5,
                Some(4),
                "button",
                ".btn-save",
                RectF64::new(64.0, 176.0, 104.0, 40.0),
            ),
            make_node(
                6,
                Some(4),
                "button",
                ".btn-cancel",
                RectF64::new(184.0, 176.0, 104.0, 40.0),
            ),
        ]);

        let outcome = evaluate(&[vp], &TrenchConfig::default());
        assert_eq!(outcome.score, 1.0);
        assert!(outcome.faults.is_empty());
    }

    #[test]
    fn detects_4px_left_edge_near_miss_in_vertical_stack() {
        let vp = make_viewport(vec![
            make_node(
                1,
                None,
                "div",
                ".card",
                RectF64::new(0.0, 0.0, 360.0, 200.0),
            ),
            make_node(
                2,
                Some(1),
                "h2",
                ".title",
                RectF64::new(24.0, 24.0, 220.0, 28.0),
            ),
            make_node(
                3,
                Some(1),
                "p",
                ".body",
                RectF64::new(28.0, 64.0, 280.0, 48.0),
            ),
        ]);

        let outcome = evaluate(&[vp], &TrenchConfig::default());
        assert!(outcome.score < 1.0);
        assert_eq!(outcome.faults.len(), 1);
        let fault = &outcome.faults[0];
        assert_eq!(fault.dim, DimensionKey::Alignment);
        assert_eq!(fault.metric, "left_edge_delta_px");
        assert_eq!(fault.targets, vec![".title", ".body"]);
        assert!((fault.actual - 4.0).abs() < 1e-6);
        assert!((fault.expected - 0.0).abs() < 1e-6);
        assert!(fault.hint.contains("4px"));
    }

    #[test]
    fn centered_vertical_stack_with_varying_widths_is_not_flagged() {
        // Widths differ by 8px (so left and right edges differ by 4px!),
        // and the 3rd element has odd width causing a 0.5px center_x rounding offset (<= 1.0px).
        let vp = make_viewport(vec![
            make_node(
                1,
                None,
                "section",
                ".hero",
                RectF64::new(0.0, 0.0, 480.0, 240.0),
            ),
            make_node(
                2,
                Some(1),
                "h1",
                ".hero-title",
                RectF64::new(140.0, 32.0, 200.0, 40.0),
            ),
            make_node(
                3,
                Some(1),
                "p",
                ".hero-sub",
                RectF64::new(136.0, 84.0, 208.0, 24.0),
            ),
            make_node(
                4,
                Some(1),
                "button",
                ".hero-cta",
                RectF64::new(140.0, 128.0, 201.0, 44.0),
            ),
        ]);

        let outcome = evaluate(&[vp], &TrenchConfig::default());
        assert_eq!(outcome.score, 1.0);
        assert!(outcome.faults.is_empty());
    }

    #[test]
    fn hierarchy_indentation_16px_or_more_is_not_flagged() {
        let vp = make_viewport(vec![
            make_node(
                1,
                None,
                "div",
                ".tree",
                RectF64::new(0.0, 0.0, 320.0, 240.0),
            ),
            make_node(
                2,
                Some(1),
                "div",
                ".tree-root",
                RectF64::new(24.0, 20.0, 240.0, 24.0),
            ),
            make_node(
                3,
                Some(1),
                "div",
                ".tree-child-1",
                RectF64::new(40.0, 52.0, 224.0, 24.0),
            ),
            make_node(
                4,
                Some(1),
                "div",
                ".tree-child-2",
                RectF64::new(40.0, 84.0, 224.0, 24.0),
            ),
            make_node(
                5,
                Some(1),
                "div",
                ".tree-grand",
                RectF64::new(64.0, 116.0, 200.0, 24.0),
            ),
            make_node(
                6,
                Some(1),
                "div",
                ".tree-footer",
                RectF64::new(24.0, 156.0, 240.0, 24.0),
            ),
        ]);

        let outcome = evaluate(&[vp], &TrenchConfig::default());
        assert_eq!(outcome.score, 1.0);
        assert!(outcome.faults.is_empty());
    }

    #[test]
    fn detects_horizontal_row_3px_vertical_center_misalignment() {
        let vp = make_viewport(vec![
            make_node(
                1,
                None,
                "header",
                ".toolbar",
                RectF64::new(0.0, 0.0, 800.0, 68.0),
            ),
            make_node(
                2,
                Some(1),
                "button",
                ".btn-primary",
                RectF64::new(24.0, 16.0, 112.0, 36.0),
            ),
            make_node(
                3,
                Some(1),
                "button",
                ".btn-secondary",
                RectF64::new(148.0, 19.0, 112.0, 36.0),
            ),
        ]);

        let outcome = evaluate(&[vp], &TrenchConfig::default());
        assert!(outcome.score < 1.0);
        assert_eq!(outcome.faults.len(), 1);
        let fault = &outcome.faults[0];
        assert_eq!(fault.dim, DimensionKey::Alignment);
        assert_eq!(fault.metric, "center_y_delta_px");
        assert_eq!(fault.targets, vec![".btn-primary", ".btn-secondary"]);
        assert!((fault.actual - 3.0).abs() < 1e-6);
    }

    #[test]
    fn detects_horizontal_cards_top_edge_near_miss() {
        // Unequal-height sibling cards where top edges differ by 4px (center_y differs by 24px).
        let vp = make_viewport(vec![
            make_node(
                1,
                None,
                "div",
                ".grid",
                RectF64::new(0.0, 0.0, 900.0, 300.0),
            ),
            make_node(
                2,
                Some(1),
                "div",
                ".card-left",
                RectF64::new(24.0, 32.0, 280.0, 140.0),
            ),
            make_node(
                3,
                Some(1),
                "div",
                ".card-right",
                RectF64::new(328.0, 36.0, 280.0, 180.0),
            ),
        ]);

        let outcome = evaluate(&[vp], &TrenchConfig::default());
        assert!(outcome.score < 1.0);
        assert_eq!(outcome.faults.len(), 1);
        assert_eq!(outcome.faults[0].metric, "top_edge_delta_px");
        assert!((outcome.faults[0].actual - 4.0).abs() < 1e-6);
    }

    #[test]
    fn detects_right_edge_near_miss_on_form_controls_and_right_aligned_items() {
        // Stacked form inputs sharing left edge x=24, but second input is 4px wider (box-sizing slop).
        let vp = make_viewport(vec![
            make_node(
                1,
                None,
                "form",
                ".form",
                RectF64::new(0.0, 0.0, 400.0, 200.0),
            ),
            make_node(
                2,
                Some(1),
                "input",
                "#email",
                RectF64::new(24.0, 24.0, 300.0, 40.0),
            ),
            make_node(
                3,
                Some(1),
                "select",
                "#role",
                RectF64::new(24.0, 80.0, 296.0, 40.0),
            ),
        ]);

        let outcome = evaluate(&[vp], &TrenchConfig::default());
        assert!(outcome.score < 1.0);
        assert_eq!(outcome.faults.len(), 1);
        assert_eq!(outcome.faults[0].metric, "right_edge_delta_px");
        assert_eq!(outcome.faults[0].targets, vec!["#email", "#role"]);
        assert!((outcome.faults[0].actual - 4.0).abs() < 1e-6);

        // Right-aligned stat column where second item's right edge slips by 5px.
        let vp_right_col = make_viewport(vec![
            make_node(
                1,
                None,
                "div",
                ".stat-card",
                RectF64::new(0.0, 0.0, 320.0, 160.0),
            ),
            make_node(
                2,
                Some(1),
                "span",
                ".amount",
                RectF64::new(200.0, 24.0, 96.0, 28.0),
            ),
            make_node(
                3,
                Some(1),
                "span",
                ".caption",
                RectF64::new(176.0, 60.0, 125.0, 20.0),
            ),
        ]);
        let out_col = evaluate(&[vp_right_col], &TrenchConfig::default());
        assert_eq!(out_col.faults.len(), 1);
        assert_eq!(out_col.faults[0].metric, "right_edge_delta_px");
        assert!((out_col.faults[0].actual - 5.0).abs() < 1e-6);
    }

    #[test]
    fn horizontal_top_bottom_and_baseline_alignments_are_clean() {
        let mut h1 = make_node(
            2,
            Some(1),
            "h1",
            ".heading",
            RectF64::new(24.0, 20.0, 180.0, 32.0),
        );
        h1.style.font_size_px = 24.0;
        h1.style.line_height_px = 32.0;

        // Baseline-aligned subtitle (font 14px, line-height 20px, y=29 -> baseline ~43.2 == h1 baseline ~43.2).
        let mut sub = make_node(
            3,
            Some(1),
            "span",
            ".badge",
            RectF64::new(216.0, 29.0, 80.0, 20.0),
        );
        sub.style.font_size_px = 14.0;
        sub.style.line_height_px = 20.0;

        // Bottom-aligned action link (bottom = 52.0 == h1.bottom).
        let link = make_node(
            4,
            Some(1),
            "a",
            ".more",
            RectF64::new(312.0, 32.0, 64.0, 20.0),
        );

        let vp = make_viewport(vec![
            make_node(
                1,
                None,
                "div",
                ".header-row",
                RectF64::new(0.0, 0.0, 600.0, 72.0),
            ),
            h1,
            sub,
            link,
        ]);

        let outcome = evaluate(&[vp], &TrenchConfig::default());
        assert_eq!(outcome.score, 1.0);
        assert!(outcome.faults.is_empty());
    }

    #[test]
    fn detects_cross_wrapper_nearby_horizontal_misalignment_without_duplicates() {
        // `.col-left` and `.col-right` wrappers are top-aligned at y=16..56,
        // while `.cta-btn` inside `.col-right` sits 2px lower in center_y than `.search-input` inside `.col-left`.
        let vp = make_viewport(vec![
            make_node(1, None, "div", ".bar", RectF64::new(0.0, 0.0, 600.0, 72.0)),
            make_node(
                2,
                Some(1),
                "div",
                ".col-left",
                RectF64::new(20.0, 16.0, 220.0, 40.0),
            ),
            make_node(
                3,
                Some(1),
                "div",
                ".col-right",
                RectF64::new(256.0, 16.0, 120.0, 40.0),
            ),
            make_node(
                4,
                Some(2),
                "input",
                ".search-input",
                RectF64::new(20.0, 18.0, 220.0, 36.0),
            ),
            make_node(
                5,
                Some(3),
                "button",
                ".cta-btn",
                RectF64::new(256.0, 20.0, 120.0, 36.0),
            ),
        ]);

        let outcome = evaluate(&[vp], &TrenchConfig::default());
        assert!(outcome.score < 1.0);
        assert_eq!(outcome.faults.len(), 1);
        assert_eq!(outcome.faults[0].targets, vec![".search-input", ".cta-btn"]);
        assert_eq!(outcome.faults[0].metric, "center_y_delta_px");
        assert!((outcome.faults[0].actual - 2.0).abs() < 1e-6);
    }

    #[test]
    fn subpixel_offset_ignored_while_1px_and_8px_bounds_detected() {
        let vp_subpixel = make_viewport(vec![
            make_node(1, None, "div", ".box", RectF64::new(0.0, 0.0, 300.0, 160.0)),
            make_node(
                2,
                Some(1),
                "h3",
                ".a",
                RectF64::new(20.0, 20.0, 160.0, 24.0),
            ),
            make_node(3, Some(1), "p", ".b", RectF64::new(20.5, 56.0, 180.0, 24.0)),
        ]);
        assert_eq!(
            evaluate(&[vp_subpixel], &TrenchConfig::default()).score,
            1.0
        );

        let vp_1px = make_viewport(vec![
            make_node(1, None, "div", ".box", RectF64::new(0.0, 0.0, 300.0, 160.0)),
            make_node(
                2,
                Some(1),
                "h3",
                ".a",
                RectF64::new(20.0, 20.0, 160.0, 24.0),
            ),
            make_node(3, Some(1), "p", ".b", RectF64::new(21.0, 56.0, 180.0, 24.0)),
        ]);
        assert_eq!(
            evaluate(&[vp_1px], &TrenchConfig::default()).faults.len(),
            1
        );

        let vp_8px = make_viewport(vec![
            make_node(1, None, "div", ".box", RectF64::new(0.0, 0.0, 300.0, 160.0)),
            make_node(
                2,
                Some(1),
                "h3",
                ".a",
                RectF64::new(20.0, 20.0, 160.0, 24.0),
            ),
            make_node(3, Some(1), "p", ".b", RectF64::new(28.0, 56.0, 180.0, 24.0)),
        ]);
        assert_eq!(
            evaluate(&[vp_8px], &TrenchConfig::default()).faults.len(),
            1
        );
    }

    #[test]
    fn score_decreases_monotonically_with_delta_and_fault_count() {
        let cfg = TrenchConfig::default();

        let make_card = |dx1: f64, dx2: f64| {
            make_viewport(vec![
                make_node(
                    1,
                    None,
                    "div",
                    ".card",
                    RectF64::new(0.0, 0.0, 400.0, 240.0),
                ),
                make_node(
                    2,
                    Some(1),
                    "h2",
                    ".t1",
                    RectF64::new(24.0, 20.0, 200.0, 28.0),
                ),
                make_node(
                    3,
                    Some(1),
                    "p",
                    ".t2",
                    RectF64::new(24.0 + dx1, 60.0, 240.0, 28.0),
                ),
                make_node(
                    4,
                    Some(1),
                    "p",
                    ".t3",
                    RectF64::new(24.0 + dx2, 100.0, 260.0, 28.0),
                ),
            ])
        };

        let s_clean = evaluate(&[make_card(0.0, 0.0)], &cfg).score;
        let s_2px = evaluate(&[make_card(2.0, 0.0)], &cfg).score;
        let s_6px = evaluate(&[make_card(6.0, 0.0)], &cfg).score;
        let s_two_faults = evaluate(&[make_card(4.0, 7.0)], &cfg).score;

        assert_eq!(s_clean, 1.0);
        assert!(s_2px < s_clean);
        assert!(s_6px < s_2px);
        assert!(s_two_faults < s_6px);
        assert!(s_two_faults >= 0.0);
    }
}
