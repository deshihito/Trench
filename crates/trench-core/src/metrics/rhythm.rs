use std::collections::HashMap;

use crate::config::TrenchConfig;
use crate::ir::{
    round2, DimensionKey, MetricOutcome, NormalizedNode, NormalizedViewport, PositionMode,
    Severity, SpatialFault,
};

const DEFAULT_BASE_GRID_PX: f64 = 4.0;
const GRID_TOLERANCE_PX: f64 = 0.75;
const MAX_RHYTHM_GAP_PX: f64 = 240.0;
const OVERLAP_TOLERANCE_PX: f64 = 1.0;

const SIBLING_GAP_CV_THRESHOLD: f64 = 0.18;
const SIBLING_GAP_MIN_RANGE_PX: f64 = 4.0;

const ASYMMETRY_MIN_DIFF_PX: f64 = 3.0;
const ASYMMETRY_MIN_RATIO: f64 = 0.15;
const ASYMMETRY_MAX_INTENTIONAL_RATIO: f64 = 4.0;
const MAX_GEOMETRIC_CARD_PADDING_PX: f64 = 80.0;
const MIN_CARD_WIDTH_PX: f64 = 60.0;
const MIN_CARD_HEIGHT_PX: f64 = 24.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Axis {
    Vertical,
    Horizontal,
}

#[derive(Debug)]
struct OffGridProp {
    name: &'static str,
    actual: f64,
    err: f64,
}

#[derive(Debug, Default)]
struct ViewportStats {
    grid_samples: usize,
    off_grid_badness_sum: f64,
    direct_fault_penalty: f64,
    evaluated_any: bool,
}

pub fn evaluate(viewports: &[NormalizedViewport], config: &TrenchConfig) -> MetricOutcome {
    if viewports.is_empty() {
        return MetricOutcome::clean();
    }

    let grid = sanitize_base_grid(config.base_grid_px);
    let mut all_faults = Vec::new();
    let mut vp_scores = Vec::with_capacity(viewports.len());

    for vp in viewports {
        let (stats, mut vp_faults) = evaluate_viewport(vp, grid);
        if stats.evaluated_any {
            let ratio_penalty = if stats.grid_samples > 0 {
                (stats.off_grid_badness_sum / stats.grid_samples as f64) * 0.45
            } else {
                0.0
            };
            let score = (1.0 - ratio_penalty - stats.direct_fault_penalty).clamp(0.0, 1.0);
            vp_scores.push(score);
        }
        all_faults.append(&mut vp_faults);
    }

    if vp_scores.is_empty() && all_faults.is_empty() {
        return MetricOutcome::clean();
    }

    sort_faults(&mut all_faults);

    let mean_score = if vp_scores.is_empty() {
        1.0
    } else {
        vp_scores.iter().sum::<f64>() / vp_scores.len() as f64
    };

    MetricOutcome {
        score: round2(mean_score),
        faults: all_faults,
    }
}

fn sanitize_base_grid(raw: f64) -> f64 {
    if raw.is_finite() && raw > 0.0 {
        raw
    } else {
        DEFAULT_BASE_GRID_PX
    }
}

fn evaluate_viewport(vp: &NormalizedViewport, grid: f64) -> (ViewportStats, Vec<SpatialFault>) {
    let vp_label = vp.viewport.label();
    let mut stats = ViewportStats::default();
    let mut faults = Vec::new();

    let visible_nodes: Vec<&NormalizedNode> =
        vp.nodes.iter().filter(|n| is_visible_node(n)).collect();
    if visible_nodes.is_empty() {
        return (stats, faults);
    }

    let mut children_by_parent: HashMap<usize, Vec<&NormalizedNode>> = HashMap::new();
    for &node in &visible_nodes {
        if is_in_flow(node) {
            if let Some(pid) = node.parent_id {
                children_by_parent.entry(pid).or_default().push(node);
            }
        }
    }

    for &node in &visible_nodes {
        let children = children_by_parent
            .get(&node.node_id)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let has_children = !children.is_empty();

        if !is_layout_container(node, has_children) {
            continue;
        }

        // 1. Container CSS padding & gap_px grid alignment
        evaluate_container_style_grid(node, grid, &vp_label, &mut stats, &mut faults);

        // 2. Card / panel left-right padding symmetry
        if is_card_or_panel_container(node, has_children) {
            evaluate_card_padding_symmetry(
                node,
                children,
                grid,
                &vp_label,
                &mut stats,
                &mut faults,
            );
        }

        // 3. Sibling geometric gaps (grid compliance & single-axis gap variance)
        if children.len() >= 2 {
            evaluate_children_rhythm(node, children, grid, &vp_label, &mut stats, &mut faults);
        }
    }

    (stats, faults)
}

fn evaluate_container_style_grid(
    node: &NormalizedNode,
    grid: f64,
    vp_label: &str,
    stats: &mut ViewportStats,
    faults: &mut Vec<SpatialFault>,
) {
    let props = [
        ("padding-top", node.style.padding_top),
        ("padding-right", node.style.padding_right),
        ("padding-bottom", node.style.padding_bottom),
        ("padding-left", node.style.padding_left),
        ("gap", node.style.gap_px),
    ];

    let mut off_props: Vec<OffGridProp> = Vec::new();

    for (name, val) in props {
        if !val.is_finite() || val <= GRID_TOLERANCE_PX {
            continue;
        }
        stats.evaluated_any = true;
        stats.grid_samples += 1;

        let err = grid_remainder_error(val, grid);
        if err > GRID_TOLERANCE_PX {
            stats.off_grid_badness_sum += grid_sample_badness(err, grid);
            stats.direct_fault_penalty += grid_fault_penalty(err, grid);
            off_props.push(OffGridProp {
                name,
                actual: val,
                err,
            });
        }
    }

    if off_props.is_empty() {
        return;
    }

    let max_err = off_props.iter().map(|p| p.err).fold(0.0_f64, f64::max);

    let details: Vec<String> = off_props
        .iter()
        .map(|p| {
            let suggestion = format_grid_candidates(p.actual, grid);
            format!("{}: {:.1}px → 推奨 {}", p.name, p.actual, suggestion)
        })
        .collect();

    let hint = format!(
        "コンテナ '{}' の余白設定が基準グリッド（{}）から最大 {:.1}px 外れています（{}）。基準グリッドの倍数に揃えてください。",
        node.selector,
        format_px(grid),
        max_err,
        details.join("、")
    );

    faults.push(SpatialFault {
        dim: DimensionKey::RhythmConsistency,
        viewport: vp_label.to_string(),
        severity: Severity::Warn,
        targets: vec![node.selector.clone()],
        metric: "grid_off_px".to_string(),
        actual: max_err,
        expected: 0.0,
        hint,
    });
}

fn evaluate_card_padding_symmetry(
    node: &NormalizedNode,
    children: &[&NormalizedNode],
    grid: f64,
    vp_label: &str,
    stats: &mut ViewportStats,
    faults: &mut Vec<SpatialFault>,
) {
    let Some((pad_l, pad_r, pad_t, pad_b)) = resolve_horizontal_paddings(node, children) else {
        return;
    };

    stats.evaluated_any = true;
    let diff = (pad_l - pad_r).abs();
    if diff < ASYMMETRY_MIN_DIFF_PX {
        return;
    }

    let min_pad = pad_l.min(pad_r);
    let max_pad = pad_l.max(pad_r);
    if max_pad <= GRID_TOLERANCE_PX {
        return;
    }

    let is_awkward_asymmetry = if min_pad > GRID_TOLERANCE_PX {
        let ratio = diff / max_pad;
        let scale = max_pad / min_pad;
        ratio >= ASYMMETRY_MIN_RATIO && scale < ASYMMETRY_MAX_INTENTIONAL_RATIO
    } else {
        // One horizontal side is zero while top, bottom, and the other side are padded like a card
        max_pad >= 8.0 && pad_t > GRID_TOLERANCE_PX && pad_b > GRID_TOLERANCE_PX
    };

    if !is_awkward_asymmetry {
        return;
    }

    let avg = 0.5 * (pad_l + pad_r);
    let primary_rec = snap_to_positive_grid(avg, grid);
    let alt_rec = if (snap_to_positive_grid(min_pad.max(grid), grid) - primary_rec).abs() > 0.5 {
        Some(snap_to_positive_grid(min_pad.max(grid), grid))
    } else if (snap_to_positive_grid(max_pad, grid) - primary_rec).abs() > 0.5 {
        Some(snap_to_positive_grid(max_pad, grid))
    } else {
        None
    };

    let rec_text = match alt_rec {
        Some(alt) => format!("{}（または {}）", format_px(primary_rec), format_px(alt)),
        None => format_px(primary_rec),
    };

    let severity = if diff >= 12.0 || (diff / max_pad) >= 0.40 {
        Severity::Error
    } else {
        Severity::Warn
    };

    let penalty = 0.12 + 0.16 * ((diff - ASYMMETRY_MIN_DIFF_PX) / 13.0).clamp(0.0, 1.0);
    stats.direct_fault_penalty += penalty;

    let hint = format!(
        "コンテナ '{}' の左右パディングが不自然に非対称です（左: {:.1}px、右: {:.1}px、差: {:.1}px）。基準グリッド（{}）に沿った左右とも {} の対称な余白に統一してください。",
        node.selector,
        pad_l,
        pad_r,
        diff,
        format_px(grid),
        rec_text
    );

    faults.push(SpatialFault {
        dim: DimensionKey::RhythmConsistency,
        viewport: vp_label.to_string(),
        severity,
        targets: vec![node.selector.clone()],
        metric: "padding_asymmetry_px".to_string(),
        actual: diff,
        expected: 0.0,
        hint,
    });
}

fn resolve_horizontal_paddings(
    node: &NormalizedNode,
    children: &[&NormalizedNode],
) -> Option<(f64, f64, f64, f64)> {
    let sl = node.style.padding_left.max(0.0);
    let sr = node.style.padding_right.max(0.0);
    let st = node.style.padding_top.max(0.0);
    let sb = node.style.padding_bottom.max(0.0);

    if sl > GRID_TOLERANCE_PX || sr > GRID_TOLERANCE_PX {
        return Some((sl, sr, st, sb));
    }

    if children.is_empty() || node.bounds.width <= 0.0 {
        return None;
    }

    let min_x = children
        .iter()
        .map(|c| c.bounds.x)
        .fold(f64::INFINITY, f64::min);
    let max_r = children
        .iter()
        .map(|c| c.bounds.right())
        .fold(f64::NEG_INFINITY, f64::max);
    let min_y = children
        .iter()
        .map(|c| c.bounds.y)
        .fold(f64::INFINITY, f64::min);
    let max_b = children
        .iter()
        .map(|c| c.bounds.bottom())
        .fold(f64::NEG_INFINITY, f64::max);

    let content_width = max_r - min_x;
    if content_width < node.bounds.width * 0.60 {
        return None;
    }

    let left_inset = min_x - node.bounds.x;
    let right_inset = node.bounds.right() - max_r;
    if left_inset < -0.5
        || right_inset < -0.5
        || left_inset > MAX_GEOMETRIC_CARD_PADDING_PX
        || right_inset > MAX_GEOMETRIC_CARD_PADDING_PX
    {
        return None;
    }

    let top_inset = (min_y - node.bounds.y).max(0.0);
    let bottom_inset = (node.bounds.bottom() - max_b).max(0.0);
    Some((
        left_inset.max(0.0),
        right_inset.max(0.0),
        top_inset,
        bottom_inset,
    ))
}

fn evaluate_children_rhythm(
    parent: &NormalizedNode,
    children: &[&NormalizedNode],
    grid: f64,
    vp_label: &str,
    stats: &mut ViewportStats,
    faults: &mut Vec<SpatialFault>,
) {
    if let Some((axis, ordered, gaps)) = detect_single_axis_sequence(children) {
        // Check each consecutive sibling gap against the base grid
        for (idx, &gap) in gaps.iter().enumerate() {
            check_sibling_pair_grid(
                parent,
                ordered[idx],
                ordered[idx + 1],
                gap,
                grid,
                vp_label,
                stats,
                faults,
            );
        }

        // Evaluate sibling gap variance when 3+ siblings align along a single axis
        if ordered.len() >= 3 && gaps.iter().all(|&g| g <= MAX_RHYTHM_GAP_PX) {
            evaluate_sibling_gap_variance(parent, axis, &gaps, grid, vp_label, stats, faults);
        }
        return;
    }

    // Fallback: multi-row wrapped 2D grid (e.g. card grid) — check intra-row and inter-row grid alignment
    let rows = group_into_wrapped_rows(children);
    if rows.len() >= 2 && rows.iter().any(|r| r.len() >= 2) {
        for row in &rows {
            for pair in row.windows(2) {
                let raw_gap = pair[1].bounds.x - pair[0].bounds.right();
                if raw_gap >= -OVERLAP_TOLERANCE_PX {
                    check_sibling_pair_grid(
                        parent,
                        pair[0],
                        pair[1],
                        raw_gap.max(0.0),
                        grid,
                        vp_label,
                        stats,
                        faults,
                    );
                }
            }
        }

        for row_pair in rows.windows(2) {
            let prev_bottom = row_pair[0]
                .iter()
                .map(|c| c.bounds.bottom())
                .fold(f64::NEG_INFINITY, f64::max);
            let next_top = row_pair[1]
                .iter()
                .map(|c| c.bounds.y)
                .fold(f64::INFINITY, f64::min);
            let raw_vgap = next_top - prev_bottom;
            if raw_vgap >= -OVERLAP_TOLERANCE_PX {
                check_sibling_pair_grid(
                    parent,
                    row_pair[0][0],
                    row_pair[1][0],
                    raw_vgap.max(0.0),
                    grid,
                    vp_label,
                    stats,
                    faults,
                );
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn check_sibling_pair_grid(
    parent: &NormalizedNode,
    first: &NormalizedNode,
    second: &NormalizedNode,
    gap: f64,
    grid: f64,
    vp_label: &str,
    stats: &mut ViewportStats,
    faults: &mut Vec<SpatialFault>,
) {
    if !gap.is_finite() || gap <= GRID_TOLERANCE_PX || gap > MAX_RHYTHM_GAP_PX {
        return;
    }

    // Avoid double-counting when geometric gap simply reflects parent's explicit CSS gap_px
    if parent.style.gap_px > GRID_TOLERANCE_PX
        && (gap - parent.style.gap_px).abs() <= GRID_TOLERANCE_PX
    {
        return;
    }

    stats.evaluated_any = true;
    stats.grid_samples += 1;

    let err = grid_remainder_error(gap, grid);
    if err <= GRID_TOLERANCE_PX {
        return;
    }

    stats.off_grid_badness_sum += grid_sample_badness(err, grid);
    stats.direct_fault_penalty += grid_fault_penalty(err, grid);

    let candidates = format_grid_candidates(gap, grid);
    let hint = format!(
        "コンテナ '{}' 内の隣接要素 '{}' と '{}' の実測ギャップ（{:.1}px）が基準グリッド（{}）から {:.1}px 外れています。推奨グリッド値である {} に調整してください。",
        parent.selector,
        first.selector,
        second.selector,
        gap,
        format_px(grid),
        err,
        candidates
    );

    faults.push(SpatialFault {
        dim: DimensionKey::RhythmConsistency,
        viewport: vp_label.to_string(),
        severity: Severity::Warn,
        targets: vec![first.selector.clone(), second.selector.clone()],
        metric: "grid_off_px".to_string(),
        actual: err,
        expected: 0.0,
        hint,
    });
}

fn evaluate_sibling_gap_variance(
    parent: &NormalizedNode,
    axis: Axis,
    gaps: &[f64],
    grid: f64,
    vp_label: &str,
    stats: &mut ViewportStats,
    faults: &mut Vec<SpatialFault>,
) {
    if gaps.len() < 2 {
        return;
    }

    stats.evaluated_any = true;
    let n = gaps.len() as f64;
    let mean = gaps.iter().sum::<f64>() / n;
    if mean <= GRID_TOLERANCE_PX {
        return;
    }

    let min_gap = gaps.iter().copied().fold(f64::INFINITY, f64::min);
    let max_gap = gaps.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let range = max_gap - min_gap;
    if range < SIBLING_GAP_MIN_RANGE_PX {
        return;
    }

    let variance = gaps.iter().map(|&g| (g - mean).powi(2)).sum::<f64>() / n;
    let std_dev = variance.sqrt();
    let cv = std_dev / mean;
    if cv <= SIBLING_GAP_CV_THRESHOLD {
        return;
    }

    let severity = if cv > 0.35 || range >= 12.0 {
        Severity::Error
    } else {
        Severity::Warn
    };

    let penalty = 0.18 + 0.22 * ((cv - SIBLING_GAP_CV_THRESHOLD) / 0.32).clamp(0.0, 1.0);
    stats.direct_fault_penalty += penalty;

    let recommended_gap = snap_to_positive_grid(mean, grid);
    let axis_label = match axis {
        Axis::Vertical => "縦方向",
        Axis::Horizontal => "横方向",
    };
    let formatted_gaps: Vec<String> = gaps.iter().map(|g| format!("{g:.1}px")).collect();

    let hint = format!(
        "コンテナ '{}' 内の{}兄弟要素間ギャップが不均一です（実測: [{}]、変動係数 CV={:.2}、最大最小差 {:.1}px）。基準グリッド（{}）に沿った推奨値 {}（例: gap: {}）に統一してください。",
        parent.selector,
        axis_label,
        formatted_gaps.join(", "),
        cv,
        range,
        format_px(grid),
        format_px(recommended_gap),
        format_px(recommended_gap)
    );

    faults.push(SpatialFault {
        dim: DimensionKey::RhythmConsistency,
        viewport: vp_label.to_string(),
        severity,
        targets: vec![parent.selector.clone()],
        metric: "sibling_gap_variance_px".to_string(),
        actual: std_dev,
        expected: 0.0,
        hint,
    });
}

fn detect_single_axis_sequence<'a>(
    children: &[&'a NormalizedNode],
) -> Option<(Axis, Vec<&'a NormalizedNode>, Vec<f64>)> {
    if children.len() < 2 {
        return None;
    }

    // Try vertical stack first
    let mut by_y = children.to_vec();
    by_y.sort_by(|a, b| {
        a.bounds
            .y
            .total_cmp(&b.bounds.y)
            .then_with(|| a.bounds.x.total_cmp(&b.bounds.x))
    });

    let mut vertical_ok = true;
    let mut v_gaps = Vec::with_capacity(by_y.len() - 1);
    for pair in by_y.windows(2) {
        let a = pair[0];
        let b = pair[1];
        let raw_gap = b.bounds.y - a.bounds.bottom();
        let x_overlap = a.bounds.right().min(b.bounds.right()) - a.bounds.x.max(b.bounds.x);
        if raw_gap < -OVERLAP_TOLERANCE_PX || x_overlap <= 0.0 {
            vertical_ok = false;
            break;
        }
        v_gaps.push(raw_gap.max(0.0));
    }
    if vertical_ok {
        return Some((Axis::Vertical, by_y, v_gaps));
    }

    // Try single horizontal row
    let mut by_x = children.to_vec();
    by_x.sort_by(|a, b| {
        a.bounds
            .x
            .total_cmp(&b.bounds.x)
            .then_with(|| a.bounds.y.total_cmp(&b.bounds.y))
    });

    let min_cy = by_x
        .iter()
        .map(|c| c.bounds.center_y())
        .fold(f64::INFINITY, f64::min);
    let max_cy = by_x
        .iter()
        .map(|c| c.bounds.center_y())
        .fold(f64::NEG_INFINITY, f64::max);
    let max_h = by_x.iter().map(|c| c.bounds.height).fold(0.0_f64, f64::max);

    if (max_cy - min_cy) > max_h * 0.75 {
        return None;
    }

    let mut horizontal_ok = true;
    let mut h_gaps = Vec::with_capacity(by_x.len() - 1);
    for pair in by_x.windows(2) {
        let raw_gap = pair[1].bounds.x - pair[0].bounds.right();
        if raw_gap < -OVERLAP_TOLERANCE_PX {
            horizontal_ok = false;
            break;
        }
        h_gaps.push(raw_gap.max(0.0));
    }

    if horizontal_ok {
        Some((Axis::Horizontal, by_x, h_gaps))
    } else {
        None
    }
}

fn group_into_wrapped_rows<'a>(children: &[&'a NormalizedNode]) -> Vec<Vec<&'a NormalizedNode>> {
    let mut sorted = children.to_vec();
    sorted.sort_by(|a, b| {
        a.bounds
            .y
            .total_cmp(&b.bounds.y)
            .then_with(|| a.bounds.x.total_cmp(&b.bounds.x))
    });

    let mut rows: Vec<(f64, f64, Vec<&'a NormalizedNode>)> = Vec::new();

    for child in sorted {
        let cy_top = child.bounds.y;
        let cy_bot = child.bounds.bottom();
        let ch = child.bounds.height.max(1.0);

        let mut placed = false;
        if let Some((row_top, row_bot, items)) = rows.last_mut() {
            let row_h = (*row_bot - *row_top).max(1.0);
            let overlap = (*row_bot).min(cy_bot) - (*row_top).max(cy_top);
            if overlap >= 0.5 * ch.min(row_h) {
                *row_top = row_top.min(cy_top);
                *row_bot = row_bot.max(cy_bot);
                items.push(child);
                placed = true;
            }
        }
        if !placed {
            rows.push((cy_top, cy_bot, vec![child]));
        }
    }

    let mut out = Vec::with_capacity(rows.len());
    for (_, _, mut items) in rows {
        items.sort_by(|a, b| a.bounds.x.total_cmp(&b.bounds.x));
        // Reject row grouping if items overlap horizontally within the row
        let non_overlapping = items
            .windows(2)
            .all(|p| p[1].bounds.x >= p[0].bounds.right() - OVERLAP_TOLERANCE_PX);
        if !non_overlapping {
            return Vec::new();
        }
        out.push(items);
    }
    out
}

fn is_visible_node(node: &NormalizedNode) -> bool {
    if node.bounds.width <= 0.0 || node.bounds.height <= 0.0 || node.style.opacity <= 0.01 {
        return false;
    }
    let display = node.style.display.trim();
    if display.eq_ignore_ascii_case("none") || display.eq_ignore_ascii_case("contents") {
        return false;
    }
    !node.style.visibility.trim().eq_ignore_ascii_case("hidden")
}

fn is_in_flow(node: &NormalizedNode) -> bool {
    !matches!(
        node.style.position,
        PositionMode::Absolute | PositionMode::Fixed
    )
}

fn is_layout_container(node: &NormalizedNode, has_children: bool) -> bool {
    let tag = node.tag_name.as_str();
    if matches!(
        tag,
        "html"
            | "button"
            | "input"
            | "select"
            | "textarea"
            | "label"
            | "img"
            | "svg"
            | "path"
            | "br"
            | "hr"
    ) {
        return false;
    }
    if has_children {
        return true;
    }
    if node.is_interactive {
        return false;
    }
    matches!(
        tag,
        "div"
            | "section"
            | "article"
            | "main"
            | "aside"
            | "header"
            | "footer"
            | "nav"
            | "ul"
            | "ol"
            | "dl"
            | "form"
            | "fieldset"
            | "dialog"
            | "figure"
    )
}

fn is_card_or_panel_container(node: &NormalizedNode, has_children: bool) -> bool {
    if !is_layout_container(node, has_children) {
        return false;
    }
    if node.bounds.width < MIN_CARD_WIDTH_PX || node.bounds.height < MIN_CARD_HEIGHT_PX {
        return false;
    }
    !matches!(
        node.tag_name.as_str(),
        "body" | "ul" | "ol" | "dl" | "dd" | "blockquote"
    )
}

fn grid_remainder_error(value: f64, grid: f64) -> f64 {
    let nearest = (value / grid).round() * grid;
    (value - nearest).abs()
}

fn snap_to_positive_grid(value: f64, grid: f64) -> f64 {
    ((value / grid).round().max(1.0)) * grid
}

fn format_grid_candidates(value: f64, grid: f64) -> String {
    let nearest = snap_to_positive_grid(value, grid);
    let lower = ((value / grid).floor().max(1.0)) * grid;
    let upper = ((value / grid).ceil().max(1.0)) * grid;

    let alt = if (nearest - lower).abs() > 0.5 {
        Some(lower)
    } else if (nearest - upper).abs() > 0.5 {
        Some(upper)
    } else if value < grid * 0.75 {
        Some(0.0)
    } else {
        None
    };

    match alt {
        Some(other) => format!("{}（または {}）", format_px(nearest), format_px(other)),
        None => format_px(nearest),
    }
}

fn format_px(val: f64) -> String {
    if (val - val.round()).abs() < 0.05 {
        format!("{}px", val.round() as i64)
    } else {
        format!("{val:.1}px")
    }
}

fn grid_sample_badness(err: f64, grid: f64) -> f64 {
    let half_grid = (grid * 0.5).max(1.0);
    (0.5 + 0.5 * (err / half_grid).clamp(0.0, 1.0)).clamp(0.5, 1.0)
}

fn grid_fault_penalty(err: f64, grid: f64) -> f64 {
    let half_grid = (grid * 0.5).max(1.0);
    0.06 + 0.04 * (err / half_grid).clamp(0.0, 1.0)
}

fn sort_faults(faults: &mut [SpatialFault]) {
    faults.sort_by(|a, b| {
        a.severity
            .cmp(&b.severity)
            .then_with(|| b.actual.total_cmp(&a.actual))
            .then_with(|| a.viewport.cmp(&b.viewport))
            .then_with(|| a.metric.cmp(&b.metric))
            .then_with(|| a.targets.cmp(&b.targets))
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::ViewportSpec;
    use crate::ir::{ComputedStyleSubset, RectF64, Rgba};

    fn make_node(
        node_id: usize,
        parent_id: Option<usize>,
        tag: &str,
        selector: &str,
        bounds: RectF64,
    ) -> NormalizedNode {
        let lower = tag.to_ascii_lowercase();
        let is_interactive = matches!(
            lower.as_str(),
            "button" | "a" | "input" | "select" | "textarea"
        );
        NormalizedNode {
            node_id,
            parent_id,
            selector: selector.to_string(),
            tag_name: lower,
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
    fn clean_8px_grid_layout_scores_perfect_one() {
        let mut container = make_node(
            1,
            None,
            "section",
            "section.cards",
            RectF64::new(40.0, 40.0, 800.0, 320.0),
        );
        container.style.padding_top = 24.0;
        container.style.padding_right = 24.0;
        container.style.padding_bottom = 24.0;
        container.style.padding_left = 24.0;
        container.style.gap_px = 16.0;

        // 4 horizontal cards spaced evenly by 16px
        let mut nodes = vec![container];
        for i in 0..4 {
            let x = 64.0 + (i as f64) * (176.0 + 16.0);
            let mut card = make_node(
                10 + i,
                Some(1),
                "article",
                &format!("article.card-{}", i + 1),
                RectF64::new(x, 64.0, 176.0, 240.0),
            );
            card.style.padding_top = 16.0;
            card.style.padding_right = 16.0;
            card.style.padding_bottom = 16.0;
            card.style.padding_left = 16.0;
            nodes.push(card);
        }

        let vp = make_viewport(nodes);
        let outcome_4 = evaluate(std::slice::from_ref(&vp), &TrenchConfig::default());
        assert_eq!(outcome_4.score, 1.0);
        assert!(outcome_4.faults.is_empty());

        let cfg_8 = TrenchConfig {
            base_grid_px: 8.0,
            ..TrenchConfig::default()
        };
        let outcome_8 = evaluate(&[vp], &cfg_8);
        assert_eq!(outcome_8.score, 1.0);
        assert!(outcome_8.faults.is_empty());
    }

    #[test]
    fn detects_off_grid_container_padding_and_gap_with_grid_hint() {
        let mut panel = make_node(
            1,
            None,
            "div",
            "div.panel",
            RectF64::new(0.0, 0.0, 400.0, 200.0),
        );
        panel.style.padding_top = 15.0; // 1.0px off 16px
        panel.style.padding_right = 16.0;
        panel.style.padding_bottom = 16.0;
        panel.style.padding_left = 16.0;
        panel.style.gap_px = 14.0; // 2.0px off 16px (and 12px)

        let vp = make_viewport(vec![panel]);
        let outcome = evaluate(&[vp], &TrenchConfig::default());

        assert!(outcome.score < 1.0);
        assert_eq!(outcome.faults.len(), 1);
        let fault = &outcome.faults[0];
        assert_eq!(fault.dim, DimensionKey::RhythmConsistency);
        assert_eq!(fault.metric, "grid_off_px");
        assert!((fault.actual - 2.0).abs() < 1e-6);
        assert_eq!(fault.expected, 0.0);
        assert!(fault.hint.contains("16px"));
    }

    #[test]
    fn subpixel_jitter_within_0_75px_tolerance_passes_cleanly() {
        let mut box_node = make_node(
            1,
            None,
            "div",
            "div.subpixel-box",
            RectF64::new(0.0, 0.0, 360.0, 300.0),
        );
        box_node.style.padding_top = 16.4;
        box_node.style.padding_right = 23.5;
        box_node.style.padding_bottom = 15.4;
        box_node.style.padding_left = 24.3;

        let c1 = make_node(
            2,
            Some(1),
            "div",
            "div.row-1",
            RectF64::new(24.0, 16.0, 312.0, 40.0),
        );
        // Gap = 68.6 - 56.0 = 12.6px (0.6px off 12px <= 0.75px)
        let c2 = make_node(
            3,
            Some(1),
            "div",
            "div.row-2",
            RectF64::new(24.0, 68.6, 312.0, 40.0),
        );

        let vp = make_viewport(vec![box_node, c1, c2]);
        let outcome = evaluate(&[vp], &TrenchConfig::default());
        assert_eq!(outcome.score, 1.0);
        assert!(outcome.faults.is_empty());
    }

    #[test]
    fn detects_uneven_vertical_sibling_gaps_12_19_15_from_issue_spec() {
        let list = make_node(
            1,
            None,
            "ul",
            "ul.form-stack",
            RectF64::new(20.0, 20.0, 320.0, 300.0),
        );
        // 4 items with vertical gaps [12px, 19px, 15px]
        let item1 = make_node(
            2,
            Some(1),
            "li",
            "li.field-1",
            RectF64::new(20.0, 20.0, 320.0, 40.0),
        );
        let item2 = make_node(
            3,
            Some(1),
            "li",
            "li.field-2",
            RectF64::new(20.0, 72.0, 320.0, 40.0), // gap = 12px
        );
        let item3 = make_node(
            4,
            Some(1),
            "li",
            "li.field-3",
            RectF64::new(20.0, 131.0, 320.0, 40.0), // gap = 19px
        );
        let item4 = make_node(
            5,
            Some(1),
            "li",
            "li.field-4",
            RectF64::new(20.0, 186.0, 320.0, 40.0), // gap = 15px
        );

        let vp = make_viewport(vec![list, item1, item2, item3, item4]);
        let outcome = evaluate(&[vp], &TrenchConfig::default());

        assert!(outcome.score < 0.75);
        let variance_fault = outcome
            .faults
            .iter()
            .find(|f| f.metric == "sibling_gap_variance_px")
            .expect("must detect sibling_gap_variance_px");
        assert_eq!(variance_fault.targets, vec!["ul.form-stack"]);
        assert!(variance_fault.hint.contains("16px"));

        let grid_faults: Vec<_> = outcome
            .faults
            .iter()
            .filter(|f| f.metric == "grid_off_px")
            .collect();
        assert_eq!(grid_faults.len(), 2, "19px and 15px gaps must be flagged");
    }

    #[test]
    fn detects_uneven_horizontal_nav_gaps_even_when_each_gap_is_on_grid() {
        let nav = make_node(
            1,
            None,
            "nav",
            "nav.top-links",
            RectF64::new(0.0, 0.0, 600.0, 48.0),
        );
        // Horizontal gaps [8px, 24px, 12px]: all multiples of 4px, but CV > 0.18 and range = 16px >= 4px
        let a1 = make_node(
            2,
            Some(1),
            "a",
            "a.link-1",
            RectF64::new(16.0, 12.0, 60.0, 24.0),
        );
        let a2 = make_node(
            3,
            Some(1),
            "a",
            "a.link-2",
            RectF64::new(84.0, 12.0, 60.0, 24.0), // gap = 8px
        );
        let a3 = make_node(
            4,
            Some(1),
            "a",
            "a.link-3",
            RectF64::new(168.0, 12.0, 60.0, 24.0), // gap = 24px
        );
        let a4 = make_node(
            5,
            Some(1),
            "a",
            "a.link-4",
            RectF64::new(240.0, 12.0, 60.0, 24.0), // gap = 12px
        );

        let vp = make_viewport(vec![nav, a1, a2, a3, a4]);
        let outcome = evaluate(&[vp], &TrenchConfig::default());

        assert!(outcome.score < 1.0);
        assert!(outcome.faults.iter().all(|f| f.metric != "grid_off_px"));
        let var_fault = outcome
            .faults
            .iter()
            .find(|f| f.metric == "sibling_gap_variance_px")
            .expect("must detect uneven horizontal sibling gaps");
        assert_eq!(var_fault.severity, Severity::Error);
        assert!(var_fault.hint.contains("横方向"));
    }

    #[test]
    fn ignores_mild_sibling_gap_variation_below_cv_or_range_thresholds() {
        let stack = make_node(
            1,
            None,
            "div",
            "div.stack",
            RectF64::new(0.0, 0.0, 300.0, 300.0),
        );
        // Gaps [24px, 28px, 24px] -> range = 4px, mean = 25.33, std = 1.89, CV = 0.074 <= 0.18
        let c1 = make_node(
            2,
            Some(1),
            "div",
            "div.s1",
            RectF64::new(0.0, 0.0, 300.0, 40.0),
        );
        let c2 = make_node(
            3,
            Some(1),
            "div",
            "div.s2",
            RectF64::new(0.0, 64.0, 300.0, 40.0),
        );
        let c3 = make_node(
            4,
            Some(1),
            "div",
            "div.s3",
            RectF64::new(0.0, 132.0, 300.0, 40.0),
        );
        let c4 = make_node(
            5,
            Some(1),
            "div",
            "div.s4",
            RectF64::new(0.0, 196.0, 300.0, 40.0),
        );

        let vp = make_viewport(vec![stack, c1, c2, c3, c4]);
        let outcome = evaluate(&[vp], &TrenchConfig::default());
        assert_eq!(outcome.score, 1.0);
        assert!(outcome.faults.is_empty());
    }

    #[test]
    fn detects_card_horizontal_padding_asymmetry_but_allows_vertical_vs_horizontal_diff() {
        // Asymmetric card: left 16px, right 24px -> flagged
        let mut bad_card = make_node(
            1,
            None,
            "article",
            "article.sloppy-card",
            RectF64::new(0.0, 0.0, 320.0, 180.0),
        );
        bad_card.style.padding_top = 16.0;
        bad_card.style.padding_bottom = 16.0;
        bad_card.style.padding_left = 16.0;
        bad_card.style.padding_right = 24.0;

        // Clean card: top/bottom 16px, left/right 24px -> symmetric horizontally, NOT flagged
        let mut good_card = make_node(
            2,
            None,
            "article",
            "article.clean-card",
            RectF64::new(340.0, 0.0, 320.0, 180.0),
        );
        good_card.style.padding_top = 16.0;
        good_card.style.padding_bottom = 16.0;
        good_card.style.padding_left = 24.0;
        good_card.style.padding_right = 24.0;

        let vp = make_viewport(vec![bad_card, good_card]);
        let outcome = evaluate(&[vp], &TrenchConfig::default());

        assert!(outcome.score < 1.0);
        assert_eq!(outcome.faults.len(), 1);
        let fault = &outcome.faults[0];
        assert_eq!(fault.metric, "padding_asymmetry_px");
        assert_eq!(fault.targets, vec!["article.sloppy-card"]);
        assert!((fault.actual - 8.0).abs() < 1e-6);
        assert_eq!(fault.expected, 0.0);
        assert!(fault.hint.contains("20px"));
    }

    #[test]
    fn ignores_list_left_indentation_and_compact_leaf_button_padding() {
        let mut list = make_node(
            1,
            None,
            "ul",
            "ul.bullets",
            RectF64::new(0.0, 0.0, 300.0, 120.0),
        );
        list.style.padding_left = 24.0;
        list.style.padding_right = 0.0;

        let li = make_node(
            2,
            Some(1),
            "li",
            "li.bullet-1",
            RectF64::new(24.0, 0.0, 276.0, 24.0),
        );

        let mut button = make_node(
            3,
            None,
            "button",
            "button.cta",
            RectF64::new(0.0, 140.0, 120.0, 32.0),
        );
        // py-1.5 px-3 (6px / 12px) on leaf button to hit 32px height
        button.style.padding_top = 6.0;
        button.style.padding_bottom = 6.0;
        button.style.padding_left = 12.0;
        button.style.padding_right = 12.0;

        let vp = make_viewport(vec![list, li, button]);
        let outcome = evaluate(&[vp], &TrenchConfig::default());
        assert_eq!(outcome.score, 1.0);
        assert!(outcome.faults.is_empty());
    }

    #[test]
    fn respects_custom_8px_base_grid_setting() {
        let mut card = make_node(
            1,
            None,
            "div",
            "div.card-4px-only",
            RectF64::new(0.0, 0.0, 320.0, 200.0),
        );
        // 12px and 20px fit 4px grid, but are 4px off an 8px grid
        card.style.padding_top = 12.0;
        card.style.padding_right = 20.0;
        card.style.padding_bottom = 12.0;
        card.style.padding_left = 20.0;

        let vp = make_viewport(vec![card]);

        let default_outcome = evaluate(std::slice::from_ref(&vp), &TrenchConfig::default());
        assert_eq!(default_outcome.score, 1.0);
        assert!(default_outcome.faults.is_empty());

        let strict_8px = TrenchConfig {
            base_grid_px: 8.0,
            ..TrenchConfig::default()
        };
        let strict_outcome = evaluate(&[vp], &strict_8px);
        assert!(strict_outcome.score < 1.0);
        assert_eq!(strict_outcome.faults.len(), 1);
        assert_eq!(strict_outcome.faults[0].metric, "grid_off_px");
        assert!((strict_outcome.faults[0].actual - 4.0).abs() < 1e-6);
        assert!(strict_outcome.faults[0].hint.contains("8px"));
    }

    #[test]
    fn wrapped_2d_card_grid_avoids_false_variance_and_catches_off_grid_cell_gap() {
        let grid_box = make_node(
            1,
            None,
            "div",
            "div.card-grid",
            RectF64::new(0.0, 0.0, 440.0, 280.0),
        );
        // Clean 2x2 grid with 16px horizontal and vertical gaps
        let c1 = make_node(
            2,
            Some(1),
            "div",
            "div.c1",
            RectF64::new(0.0, 0.0, 200.0, 120.0),
        );
        let c2 = make_node(
            3,
            Some(1),
            "div",
            "div.c2",
            RectF64::new(216.0, 0.0, 200.0, 120.0),
        );
        let c3 = make_node(
            4,
            Some(1),
            "div",
            "div.c3",
            RectF64::new(0.0, 136.0, 200.0, 120.0),
        );
        let c4 = make_node(
            5,
            Some(1),
            "div",
            "div.c4",
            RectF64::new(216.0, 136.0, 200.0, 120.0),
        );

        let clean_vp = make_viewport(vec![
            grid_box.clone(),
            c1.clone(),
            c2,
            c3.clone(),
            c4.clone(),
        ]);
        let clean_res = evaluate(&[clean_vp], &TrenchConfig::default());
        assert_eq!(clean_res.score, 1.0);
        assert!(clean_res.faults.is_empty());

        // Shift c2 to x = 219.0 (19px horizontal gap on row 1 -> 1px off 20px)
        let c2_off = make_node(
            3,
            Some(1),
            "div",
            "div.c2",
            RectF64::new(219.0, 0.0, 200.0, 120.0),
        );
        let off_vp = make_viewport(vec![grid_box, c1, c2_off, c3, c4]);
        let off_res = evaluate(&[off_vp], &TrenchConfig::default());
        assert!(off_res.score < 1.0);
        assert_eq!(off_res.faults.len(), 1);
        assert_eq!(off_res.faults[0].metric, "grid_off_px");
        assert_eq!(off_res.faults[0].targets, vec!["div.c1", "div.c2"]);
    }

    #[test]
    fn detects_geometric_card_padding_asymmetry_without_css_padding() {
        let card = make_node(
            1,
            None,
            "div",
            "div.margin-inset-card",
            RectF64::new(100.0, 50.0, 320.0, 160.0),
        );
        // Inner body spans 276px (>= 60% of 320px), left inset = 16px, right inset = 28px (diff = 12px)
        let body = make_node(
            2,
            Some(1),
            "p",
            "p.card-body",
            RectF64::new(116.0, 66.0, 276.0, 128.0),
        );

        let vp = make_viewport(vec![card, body]);
        let outcome = evaluate(&[vp], &TrenchConfig::default());
        assert!(outcome.score < 1.0);
        let asym = outcome
            .faults
            .iter()
            .find(|f| f.metric == "padding_asymmetry_px")
            .expect("must detect geometric horizontal inset asymmetry");
        assert_eq!(asym.severity, Severity::Error);
        assert!((asym.actual - 12.0).abs() < 1e-6);
        assert!(asym.hint.contains("24px") || asym.hint.contains("20px"));
    }
}
