use std::collections::{HashMap, HashSet};

use crate::config::TrenchConfig;
use crate::ir::{
    DimensionKey, MetricOutcome, NormalizedNode, NormalizedViewport, OverflowMode, PositionMode,
    Severity, SpatialFault,
};
use crate::spatial::index::SpatialIndex;

const SUBPIXEL_COLLISION_MIN_PX: f64 = 1.0;
const OVERFLOW_TOLERANCE_PX: f64 = 1.5;
const TEXT_CLIP_TOLERANCE_PX: f64 = 1.0;
const PENALTY_SATURATION: f64 = 5.0;

pub fn evaluate(viewports: &[NormalizedViewport], config: &TrenchConfig) -> MetricOutcome {
    let _ = config;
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

    all_faults.sort_by(|a, b| {
        a.severity
            .cmp(&b.severity)
            .then_with(|| b.actual.total_cmp(&a.actual))
            .then_with(|| a.viewport.cmp(&b.viewport))
            .then_with(|| a.metric.cmp(&b.metric))
            .then_with(|| a.targets.cmp(&b.targets))
    });

    let score = if all_faults.is_empty() {
        1.0
    } else {
        let min_score = vp_scores.iter().copied().fold(1.0_f64, f64::min);
        let mean_score = vp_scores.iter().sum::<f64>() / (vp_scores.len() as f64);
        (0.5 * min_score + 0.5 * mean_score).clamp(0.0, 0.98)
    };

    MetricOutcome {
        score,
        faults: all_faults,
    }
}

struct ViewportTree<'a> {
    nodes: &'a [NormalizedNode],
    parent_idx: Vec<Option<usize>>,
    children: Vec<Vec<usize>>,
    own_content: Vec<bool>,
    subtree_has_content: Vec<bool>,
    fixed_or_sticky_root: Vec<Option<usize>>,
    modal_root: Vec<Option<usize>>,
}

impl<'a> ViewportTree<'a> {
    fn build(nodes: &'a [NormalizedNode]) -> Self {
        let n = nodes.len();
        let mut id_to_idx = HashMap::with_capacity(n);
        for (idx, node) in nodes.iter().enumerate() {
            id_to_idx.entry(node.node_id).or_insert(idx);
        }

        let mut parent_idx = vec![None; n];
        let mut children = vec![Vec::new(); n];
        for (idx, node) in nodes.iter().enumerate() {
            if let Some(pid) = node.parent_id {
                if let Some(&p_idx) = id_to_idx.get(&pid) {
                    if p_idx != idx {
                        parent_idx[idx] = Some(p_idx);
                        children[p_idx].push(idx);
                    }
                }
            }
        }

        let own_content: Vec<bool> = nodes
            .iter()
            .map(|node| is_renderable(node) && (is_interactive_node(node) || has_own_text(node)))
            .collect();

        let mut subtree_has_content = own_content.clone();
        for i in 0..n {
            if own_content[i] {
                let mut cur = parent_idx[i];
                let mut steps = 0;
                while let Some(p) = cur {
                    if subtree_has_content[p] || steps > n {
                        break;
                    }
                    subtree_has_content[p] = true;
                    cur = parent_idx[p];
                    steps += 1;
                }
            }
        }

        let mut fixed_or_sticky_root = vec![None; n];
        let mut modal_root = vec![None; n];
        for i in 0..n {
            let mut cur = Some(i);
            let mut steps = 0;
            let mut sticky_anc = None;
            let mut modal_anc = None;
            while let Some(k) = cur {
                if steps > n {
                    break;
                }
                if matches!(
                    nodes[k].style.position,
                    PositionMode::Fixed | PositionMode::Sticky
                ) {
                    sticky_anc = Some(k);
                }
                if is_modal_role(&nodes[k]) {
                    modal_anc = Some(k);
                }
                cur = parent_idx[k];
                steps += 1;
            }
            fixed_or_sticky_root[i] = sticky_anc;
            modal_root[i] = modal_anc;
        }

        Self {
            nodes,
            parent_idx,
            children,
            own_content,
            subtree_has_content,
            fixed_or_sticky_root,
            modal_root,
        }
    }

    fn ancestors_inclusive(&self, start: usize) -> Vec<usize> {
        let mut chain = Vec::new();
        let mut cur = Some(start);
        let mut steps = 0;
        while let Some(idx) = cur {
            if steps > self.nodes.len() {
                break;
            }
            chain.push(idx);
            cur = self.parent_idx[idx];
            steps += 1;
        }
        chain
    }

    fn is_ancestor(&self, anc: usize, desc: usize) -> bool {
        let mut cur = self.parent_idx[desc];
        let mut steps = 0;
        while let Some(p) = cur {
            if p == anc {
                return true;
            }
            if steps > self.nodes.len() {
                break;
            }
            cur = self.parent_idx[p];
            steps += 1;
        }
        false
    }

    fn is_ancestor_or_descendant(&self, a: usize, b: usize) -> bool {
        a == b || self.is_ancestor(a, b) || self.is_ancestor(b, a)
    }

    fn is_excluded_overlay_pair(&self, a: usize, b: usize) -> bool {
        // (b) Fixed / Sticky 要素（およびその子孫）と通常フロー要素の重なりを除外
        if self.fixed_or_sticky_root[a].is_some() != self.fixed_or_sticky_root[b].is_some() {
            return true;
        }
        // モーダルダイアログ層と背面コンテンツの重なりを除外
        if self.modal_root[a] != self.modal_root[b] {
            return true;
        }
        false
    }

    fn is_collision_participant(&self, idx: usize) -> bool {
        let node = &self.nodes[idx];
        if !is_renderable(node) || is_document_root(node) {
            return false;
        }
        // (d) テキストもインタラクティブ性も持たない純粋な背景装飾ラッパーを除外
        if !self.subtree_has_content[idx] {
            return false;
        }
        // 自身にテキスト・インタラクティブ性・背景塗りのいずれも持たない透明なレイアウトコンテナは、
        // 内部の実体ある子要素同士の衝突判定へ委譲して二重検出を防ぐ
        if !self.own_content[idx]
            && node.style.background_color.a <= 0.01
            && !self.children[idx].is_empty()
        {
            return false;
        }
        true
    }
}

fn evaluate_viewport(vp: &NormalizedViewport) -> (f64, Vec<SpatialFault>) {
    let nodes = &vp.nodes;
    if nodes.is_empty() {
        return (1.0, Vec::new());
    }

    let tree = ViewportTree::build(nodes);
    let spatial_index = SpatialIndex::build(nodes);
    let vp_label = vp.viewport.label();
    let vp_area = (vp.viewport.width.max(1) as f64) * (vp.viewport.height.max(1) as f64);

    let mut faults = Vec::new();
    let mut total_penalty = 0.0;

    // 1. 不正な要素間 AABB 衝突（overlap_area_px2）
    let mut raw_collisions = Vec::new();
    let mut raw_pair_set = HashSet::new();

    for (i, node_a) in nodes.iter().enumerate() {
        if !tree.is_collision_participant(i) {
            continue;
        }
        for j in spatial_index.query_intersecting(&node_a.bounds) {
            if j <= i || !tree.is_collision_participant(j) {
                continue;
            }
            if tree.is_ancestor_or_descendant(i, j) || tree.is_excluded_overlay_pair(i, j) {
                continue;
            }
            let Some(inter) = node_a.bounds.intersection(&nodes[j].bounds) else {
                continue;
            };
            // (c) 1.0px 未満のサブピクセル丸め接触を除外
            if inter.width < SUBPIXEL_COLLISION_MIN_PX || inter.height < SUBPIXEL_COLLISION_MIN_PX {
                continue;
            }
            raw_collisions.push((i, j, inter));
            raw_pair_set.insert((i, j));
            raw_pair_set.insert((j, i));
        }
    }

    for (i, j, inter) in raw_collisions {
        if has_ancestor_collision(i, j, &tree, &raw_pair_set) {
            continue;
        }
        let node_a = &nodes[i];
        let node_b = &nodes[j];
        let inter_area = inter.area();
        let smaller_area = node_a.bounds.area().min(node_b.bounds.area()).max(1.0);
        let local_ratio = (inter_area / smaller_area).clamp(0.0, 1.0);
        let vp_share = (inter_area / (vp_area * 0.02)).clamp(0.0, 2.0);

        total_penalty += 0.12 + 0.28 * local_ratio + 0.25 * vp_share;

        let severity = if is_interactive_node(node_a)
            || is_interactive_node(node_b)
            || inter_area >= 64.0
            || local_ratio >= 0.05
        {
            Severity::Error
        } else {
            Severity::Warn
        };

        faults.push(SpatialFault {
            dim: DimensionKey::CollisionFree,
            viewport: vp_label.clone(),
            severity,
            targets: vec![node_a.selector.clone(), node_b.selector.clone()],
            metric: "overlap_area_px2".to_string(),
            actual: inter_area,
            expected: 0.0,
            hint: format!(
                "要素 `{}` と `{}` が {:.1}px²（幅 {:.1}px × 高さ {:.1}px）重なっています。余白（gap / margin）を確保するか、配置・折り返し（flex-wrap / grid）を見直してください。",
                node_a.selector, node_b.selector, inter_area, inter.width, inter.height
            ),
        });
    }

    // ノードごとの軸別ペナルティ上限を管理し、同一切断事象での過剰な二重減点を抑止
    let mut axis_x_penalties: HashMap<usize, f64> = HashMap::new();
    let mut axis_y_penalties: HashMap<usize, f64> = HashMap::new();
    let mut parent_reported_over_x = vec![0.0_f64; nodes.len()];
    let mut parent_reported_over_y = vec![0.0_f64; nodes.len()];

    // 2A. 親コンテナ境界からの子テキストボックス／インタラクティブ要素のはみ出し
    for (child_idx, child) in nodes.iter().enumerate() {
        if !is_renderable(child) || child.style.position == PositionMode::Fixed {
            continue;
        }
        let Some(p_idx) = tree.parent_idx[child_idx] else {
            continue;
        };
        let parent = &nodes[p_idx];
        if !is_renderable(parent) || is_inline_non_box(parent) || is_floating_popup(child) {
            continue;
        }

        let check_x = !matches!(
            parent.style.overflow_x,
            OverflowMode::Scroll | OverflowMode::Auto
        ) && (matches!(
            parent.style.overflow_x,
            OverflowMode::Hidden | OverflowMode::Clip
        ) || child.style.position != PositionMode::Absolute);

        let check_y = !matches!(
            parent.style.overflow_y,
            OverflowMode::Scroll | OverflowMode::Auto
        ) && (matches!(
            parent.style.overflow_y,
            OverflowMode::Hidden | OverflowMode::Clip
        ) || child.style.position != PositionMode::Absolute);

        let (over_x, over_y) = measure_child_protrusion(parent, child);

        if check_x && over_x > OVERFLOW_TOLERANCE_PX {
            parent_reported_over_x[p_idx] = parent_reported_over_x[p_idx].max(over_x);
            let pen = compute_clip_penalty(over_x, parent.bounds.width);
            record_node_axis_penalty(&mut axis_x_penalties, child_idx, pen);

            let severity = if over_x >= 8.0
                || is_interactive_node(child)
                || matches!(
                    parent.style.overflow_x,
                    OverflowMode::Hidden | OverflowMode::Clip
                ) {
                Severity::Error
            } else {
                Severity::Warn
            };

            faults.push(SpatialFault {
                dim: DimensionKey::CollisionFree,
                viewport: vp_label.clone(),
                severity,
                targets: vec![parent.selector.clone(), child.selector.clone()],
                metric: "overflow_x_px".to_string(),
                actual: over_x,
                expected: 0.0,
                hint: format!(
                    "親コンテナ `{}` の横幅境界から子要素 `{}` が {:.1}px はみ出しています。`min-width: 0` や `overflow-wrap: anywhere`、またはコンテナ幅・折り返し設定を見直してください。",
                    parent.selector, child.selector, over_x
                ),
            });
        }

        if check_y && over_y > OVERFLOW_TOLERANCE_PX {
            parent_reported_over_y[p_idx] = parent_reported_over_y[p_idx].max(over_y);
            let pen = compute_clip_penalty(over_y, parent.bounds.height);
            record_node_axis_penalty(&mut axis_y_penalties, child_idx, pen);

            let severity = if over_y >= 8.0
                || is_interactive_node(child)
                || matches!(
                    parent.style.overflow_y,
                    OverflowMode::Hidden | OverflowMode::Clip
                ) {
                Severity::Error
            } else {
                Severity::Warn
            };

            faults.push(SpatialFault {
                dim: DimensionKey::CollisionFree,
                viewport: vp_label.clone(),
                severity,
                targets: vec![parent.selector.clone(), child.selector.clone()],
                metric: "overflow_y_px".to_string(),
                actual: over_y,
                expected: 0.0,
                hint: format!(
                    "親コンテナ `{}` の縦幅境界から子要素 `{}` が {:.1}px はみ出しています。固定高さ（height）を `min-height` に変更するか、内部余白を見直してください。",
                    parent.selector, child.selector, over_y
                ),
            });
        }
    }

    // 2B. スクロール不可（Hidden / Clip）コンテナの scroll_width / scroll_height 超過切断
    for (idx, node) in nodes.iter().enumerate() {
        if !is_renderable(node) {
            continue;
        }

        if matches!(
            node.style.overflow_x,
            OverflowMode::Hidden | OverflowMode::Clip
        ) {
            let client_w = if node.client_width > 0.0 {
                node.client_width
            } else {
                node.bounds.width
            };
            let scroll_excess_x = (node.scroll_width - client_w).max(0.0);
            let own_tb_excess_x = measure_own_textbox_protrusion_x(node);
            let excess_x = scroll_excess_x.max(own_tb_excess_x);

            if excess_x > OVERFLOW_TOLERANCE_PX
                && excess_x > parent_reported_over_x[idx] + OVERFLOW_TOLERANCE_PX
            {
                let pen = compute_clip_penalty(excess_x, client_w);
                record_node_axis_penalty(&mut axis_x_penalties, idx, pen);

                let severity = if excess_x >= 6.0 {
                    Severity::Error
                } else {
                    Severity::Warn
                };

                faults.push(SpatialFault {
                    dim: DimensionKey::CollisionFree,
                    viewport: vp_label.clone(),
                    severity,
                    targets: vec![node.selector.clone()],
                    metric: "overflow_x_px".to_string(),
                    actual: excess_x,
                    expected: 0.0,
                    hint: format!(
                        "スクロール不可コンテナ `{}`（overflow-x: {}）でコンテンツが横方向に {:.1}px 切断されています。幅の固定値を緩和するか、テキスト折り返しまたは `overflow-x: auto` を検討してください。",
                        node.selector,
                        overflow_css_name(node.style.overflow_x),
                        excess_x
                    ),
                });
            }
        }

        if matches!(
            node.style.overflow_y,
            OverflowMode::Hidden | OverflowMode::Clip
        ) {
            let client_h = if node.client_height > 0.0 {
                node.client_height
            } else {
                node.bounds.height
            };
            let scroll_excess_y = (node.scroll_height - client_h).max(0.0);
            let own_tb_excess_y = measure_own_textbox_protrusion_y(node);
            let excess_y = scroll_excess_y.max(own_tb_excess_y);

            if excess_y > OVERFLOW_TOLERANCE_PX
                && excess_y > parent_reported_over_y[idx] + OVERFLOW_TOLERANCE_PX
            {
                let pen = compute_clip_penalty(excess_y, client_h);
                record_node_axis_penalty(&mut axis_y_penalties, idx, pen);

                let severity = if excess_y >= 6.0 {
                    Severity::Error
                } else {
                    Severity::Warn
                };

                faults.push(SpatialFault {
                    dim: DimensionKey::CollisionFree,
                    viewport: vp_label.clone(),
                    severity,
                    targets: vec![node.selector.clone()],
                    metric: "overflow_y_px".to_string(),
                    actual: excess_y,
                    expected: 0.0,
                    hint: format!(
                        "スクロール不可コンテナ `{}`（overflow-y: {}）でコンテンツが縦方向に {:.1}px 切断されています。固定高さを解除して `min-height` を使用するか、`overflow-y: auto` を検討してください。",
                        node.selector,
                        overflow_css_name(node.style.overflow_y),
                        excess_y
                    ),
                });
            }
        }
    }

    // 3. 実効クリップ領域（node.clip_bounds）によるテキスト切れ（text_clip_px）
    for (idx, node) in nodes.iter().enumerate() {
        if !is_renderable(node) || node.text_boxes.is_empty() {
            continue;
        }
        let Some(clip) = node.clip_bounds else {
            continue;
        };

        let mut max_right_clip = 0.0_f64;
        let mut max_bottom_clip = 0.0_f64;
        for tb in &node.text_boxes {
            if tb.text.trim().is_empty() && (tb.bounds.width <= 0.0 || tb.bounds.height <= 0.0) {
                continue;
            }
            let right_clip = (tb.bounds.right() - clip.right()).max(0.0);
            let bottom_clip = (tb.bounds.bottom() - clip.bottom()).max(0.0);
            max_right_clip = max_right_clip.max(right_clip);
            max_bottom_clip = max_bottom_clip.max(bottom_clip);
        }

        let clip_px = max_right_clip.max(max_bottom_clip);
        if clip_px > TEXT_CLIP_TOLERANCE_PX {
            if max_right_clip > TEXT_CLIP_TOLERANCE_PX {
                let pen = compute_clip_penalty(max_right_clip, clip.width);
                record_node_axis_penalty(&mut axis_x_penalties, idx, pen);
            }
            if max_bottom_clip > TEXT_CLIP_TOLERANCE_PX {
                let pen = compute_clip_penalty(max_bottom_clip, clip.height);
                record_node_axis_penalty(&mut axis_y_penalties, idx, pen);
            }

            let edge_label = match (
                max_right_clip > TEXT_CLIP_TOLERANCE_PX,
                max_bottom_clip > TEXT_CLIP_TOLERANCE_PX,
            ) {
                (true, true) => "右端および下端",
                (true, false) => "右端",
                _ => "下端",
            };

            let severity = if clip_px >= 4.0 {
                Severity::Error
            } else {
                Severity::Warn
            };

            faults.push(SpatialFault {
                dim: DimensionKey::CollisionFree,
                viewport: vp_label.clone(),
                severity,
                targets: vec![node.selector.clone()],
                metric: "text_clip_px".to_string(),
                actual: clip_px,
                expected: 0.0,
                hint: format!(
                    "要素 `{}` のテキストが実効クリップ境界により{}で {:.1}px 切り落とされています。親コンテナのサイズ制約・`overflow: hidden`・`white-space: nowrap` の設定を見直してください。",
                    node.selector, edge_label, clip_px
                ),
            });
        }
    }

    total_penalty += axis_x_penalties.values().sum::<f64>();
    total_penalty += axis_y_penalties.values().sum::<f64>();

    let score = if faults.is_empty() {
        1.0
    } else {
        penalty_to_score(total_penalty)
    };

    (score, faults)
}

fn has_ancestor_collision(
    a: usize,
    b: usize,
    tree: &ViewportTree<'_>,
    raw_pair_set: &HashSet<(usize, usize)>,
) -> bool {
    let ancs_a = tree.ancestors_inclusive(a);
    let ancs_b = tree.ancestors_inclusive(b);
    for &ai in &ancs_a {
        for &bj in &ancs_b {
            if (ai, bj) != (a, b) && raw_pair_set.contains(&(ai, bj)) {
                return true;
            }
        }
    }
    false
}

fn measure_child_protrusion(parent: &NormalizedNode, child: &NormalizedNode) -> (f64, f64) {
    let p_rect = &parent.bounds;
    let mut over_x = 0.0_f64;
    let mut over_y = 0.0_f64;

    if !child.text_boxes.is_empty() {
        for tb in &child.text_boxes {
            let (tx, ty) = rect_protrusion(p_rect, &tb.bounds);
            over_x = over_x.max(tx);
            over_y = over_y.max(ty);
        }
    }

    if is_interactive_node(child)
        || (child.text_boxes.is_empty() && !child.text_content.trim().is_empty())
    {
        let (bx, by) = rect_protrusion(p_rect, &child.bounds);
        over_x = over_x.max(bx);
        over_y = over_y.max(by);
    }

    (over_x, over_y)
}

fn measure_own_textbox_protrusion_x(node: &NormalizedNode) -> f64 {
    node.text_boxes
        .iter()
        .map(|tb| rect_protrusion(&node.bounds, &tb.bounds).0)
        .fold(0.0_f64, f64::max)
}

fn measure_own_textbox_protrusion_y(node: &NormalizedNode) -> f64 {
    node.text_boxes
        .iter()
        .map(|tb| rect_protrusion(&node.bounds, &tb.bounds).1)
        .fold(0.0_f64, f64::max)
}

fn rect_protrusion(container: &crate::ir::RectF64, inner: &crate::ir::RectF64) -> (f64, f64) {
    let left = (container.x - inner.x).max(0.0);
    let right = (inner.right() - container.right()).max(0.0);
    let top = (container.y - inner.y).max(0.0);
    let bottom = (inner.bottom() - container.bottom()).max(0.0);
    (left + right, top + bottom)
}

fn compute_clip_penalty(excess_px: f64, reference_span: f64) -> f64 {
    let abs_term = (excess_px / 64.0).clamp(0.0, 1.5);
    let rel_term = (excess_px / reference_span.max(16.0)).clamp(0.0, 1.0);
    0.08 + 0.22 * abs_term + 0.12 * rel_term
}

fn record_node_axis_penalty(map: &mut HashMap<usize, f64>, idx: usize, penalty: f64) {
    let entry = map.entry(idx).or_insert(0.0);
    if penalty > *entry {
        *entry = penalty;
    }
}

fn penalty_to_score(penalty: f64) -> f64 {
    if penalty <= 0.0 {
        return 1.0;
    }
    let floor = (-PENALTY_SATURATION).exp();
    let raw = ((-penalty).exp() - floor) / (1.0 - floor);
    raw.clamp(0.0, 0.98)
}

fn is_renderable(node: &NormalizedNode) -> bool {
    node.bounds.width > 0.0
        && node.bounds.height > 0.0
        && node.style.opacity > 0.01
        && !node.style.display.eq_ignore_ascii_case("none")
        && !node.style.visibility.eq_ignore_ascii_case("hidden")
}

fn is_document_root(node: &NormalizedNode) -> bool {
    matches!(node.tag_name.as_str(), "html" | "body")
}

fn is_inline_non_box(node: &NormalizedNode) -> bool {
    let d = node.style.display.trim();
    d.eq_ignore_ascii_case("inline") || d.eq_ignore_ascii_case("contents")
}

fn is_modal_role(node: &NormalizedNode) -> bool {
    matches!(node.role.as_deref(), Some("dialog" | "alertdialog"))
}

fn is_floating_popup(node: &NormalizedNode) -> bool {
    matches!(
        node.role.as_deref(),
        Some("dialog" | "alertdialog" | "menu" | "listbox" | "tooltip")
    )
}

fn is_interactive_node(node: &NormalizedNode) -> bool {
    node.is_interactive
        || matches!(
            node.tag_name.as_str(),
            "button" | "a" | "input" | "select" | "textarea" | "summary"
        )
        || matches!(
            node.role.as_deref(),
            Some(
                "button"
                    | "link"
                    | "textbox"
                    | "checkbox"
                    | "radio"
                    | "switch"
                    | "combobox"
                    | "menuitem"
                    | "tab"
                    | "slider"
            )
        )
}

fn has_own_text(node: &NormalizedNode) -> bool {
    !node.text_content.trim().is_empty()
        || node.text_boxes.iter().any(|tb| {
            !tb.text.trim().is_empty() || (tb.bounds.width > 0.0 && tb.bounds.height > 0.0)
        })
}

fn overflow_css_name(mode: OverflowMode) -> &'static str {
    match mode {
        OverflowMode::Visible => "visible",
        OverflowMode::Hidden => "hidden",
        OverflowMode::Clip => "clip",
        OverflowMode::Scroll => "scroll",
        OverflowMode::Auto => "auto",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{TrenchConfig, ViewportSpec};
    use crate::ir::{ComputedStyleSubset, RectF64, Rgba, TextBoxRect};

    fn make_node(
        node_id: usize,
        parent_id: Option<usize>,
        selector: &str,
        tag_name: &str,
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
    fn clean_layout_scores_perfect_one() {
        let root = make_node(
            1,
            None,
            "main",
            "main",
            RectF64::new(0.0, 0.0, 1280.0, 800.0),
        );

        let mut heading = make_node(
            2,
            Some(1),
            "#title",
            "h1",
            RectF64::new(48.0, 40.0, 480.0, 44.0),
        );
        heading.text_content = "Trench Spatial Evaluation".to_string();

        let mut primary_btn = make_node(
            3,
            Some(1),
            "#btn-primary",
            "button",
            RectF64::new(48.0, 112.0, 140.0, 44.0),
        );
        primary_btn.text_content = "実行する".to_string();

        let mut secondary_btn = make_node(
            4,
            Some(1),
            "#btn-secondary",
            "button",
            RectF64::new(204.0, 112.0, 140.0, 44.0),
        );
        secondary_btn.text_content = "キャンセル".to_string();

        let vp = make_viewport(vec![root, heading, primary_btn, secondary_btn]);
        let outcome = evaluate(&[vp], &TrenchConfig::default());

        assert!((outcome.score - 1.0).abs() < 1e-9);
        assert!(outcome.faults.is_empty());
    }

    #[test]
    fn sibling_buttons_collision_deducts_score_and_reports_overlap_area() {
        let root = make_node(
            1,
            None,
            "#toolbar",
            "div",
            RectF64::new(0.0, 0.0, 600.0, 80.0),
        );

        let mut save_btn = make_node(
            2,
            Some(1),
            "#btn-save",
            "button",
            RectF64::new(20.0, 16.0, 120.0, 44.0),
        );
        save_btn.text_content = "保存".to_string();

        // x=110..230 のため #btn-save (x=20..140) と幅 30px × 高さ 44px = 1320px² 衝突
        let mut cancel_btn = make_node(
            3,
            Some(1),
            "#btn-cancel",
            "button",
            RectF64::new(110.0, 16.0, 120.0, 44.0),
        );
        cancel_btn.text_content = "キャンセル".to_string();

        let vp = make_viewport(vec![root, save_btn, cancel_btn]);
        let outcome = evaluate(&[vp], &TrenchConfig::default());

        assert!(
            outcome.score < 0.90,
            "expected penalty, got {}",
            outcome.score
        );
        assert_eq!(outcome.faults.len(), 1);
        let fault = &outcome.faults[0];
        assert_eq!(fault.dim, DimensionKey::CollisionFree);
        assert_eq!(fault.severity, Severity::Error);
        assert_eq!(fault.metric, "overlap_area_px2");
        assert!((fault.actual - 1320.0).abs() < 1e-6);
        assert!((fault.expected - 0.0).abs() < 1e-6);
        assert_eq!(fault.targets, vec!["#btn-save", "#btn-cancel"]);
    }

    #[test]
    fn parent_child_containment_is_not_flagged_as_collision() {
        let mut card = make_node(
            1,
            None,
            "#card",
            "section",
            RectF64::new(40.0, 40.0, 360.0, 220.0),
        );
        card.style.background_color = Rgba::WHITE;

        let mut body = make_node(
            2,
            Some(1),
            "#card-body",
            "div",
            RectF64::new(64.0, 64.0, 312.0, 172.0),
        );
        body.style.background_color = Rgba::WHITE;

        let mut title = make_node(
            3,
            Some(2),
            "#card-title",
            "h2",
            RectF64::new(64.0, 64.0, 280.0, 32.0),
        );
        title.text_content = "カード見出し".to_string();

        let mut cta = make_node(
            4,
            Some(2),
            "#card-cta",
            "button",
            RectF64::new(64.0, 180.0, 140.0, 44.0),
        );
        cta.text_content = "詳細を見る".to_string();

        let vp = make_viewport(vec![card, body, title, cta]);
        let outcome = evaluate(&[vp], &TrenchConfig::default());

        assert!((outcome.score - 1.0).abs() < 1e-9);
        assert!(outcome.faults.is_empty());
    }

    #[test]
    fn sticky_and_fixed_headers_overlapping_flow_content_are_not_false_positives() {
        let root = make_node(
            1,
            None,
            "#app",
            "div",
            RectF64::new(0.0, 0.0, 1280.0, 1200.0),
        );

        let mut sticky_header = make_node(
            2,
            Some(1),
            "#sticky-header",
            "header",
            RectF64::new(0.0, 0.0, 1280.0, 64.0),
        );
        sticky_header.style = ComputedStyleSubset {
            position: PositionMode::Sticky,
            z_index: 20,
            background_color: Rgba::WHITE,
            ..Default::default()
        };

        let mut nav_btn = make_node(
            3,
            Some(2),
            "#header-login",
            "button",
            RectF64::new(1120.0, 10.0, 120.0, 44.0),
        );
        nav_btn.text_content = "ログイン".to_string();

        // スクロール中を想定し通常フロー要素が sticky ヘッダ領域と座標上重なっているケース
        let mut hero_heading = make_node(
            4,
            Some(1),
            "#hero-heading",
            "h1",
            RectF64::new(80.0, 24.0, 1100.0, 56.0),
        );
        hero_heading.text_content = "空間幾何ベクトルによるUI品質検証".to_string();

        let vp = make_viewport(vec![root, sticky_header, nav_btn, hero_heading]);
        let outcome = evaluate(&[vp], &TrenchConfig::default());

        assert!((outcome.score - 1.0).abs() < 1e-9);
        assert!(outcome.faults.is_empty());
    }

    #[test]
    fn subpixel_rounding_contact_under_one_px_is_ignored() {
        let root = make_node(1, None, "#row", "div", RectF64::new(0.0, 0.0, 400.0, 60.0));

        let mut left_btn = make_node(
            2,
            Some(1),
            "#btn-left",
            "button",
            RectF64::new(0.0, 8.0, 100.4, 40.0),
        );
        left_btn.text_content = "左".to_string();

        // 0.4px だけサブピクセル丸めで交差
        let mut right_btn = make_node(
            3,
            Some(1),
            "#btn-right",
            "button",
            RectF64::new(100.0, 8.0, 100.0, 40.0),
        );
        right_btn.text_content = "右".to_string();

        let vp = make_viewport(vec![root, left_btn, right_btn]);
        let outcome = evaluate(&[vp], &TrenchConfig::default());

        assert!((outcome.score - 1.0).abs() < 1e-9);
        assert!(outcome.faults.is_empty());
    }

    #[test]
    fn pure_decorative_background_wrapper_is_excluded_from_collision() {
        let hero = make_node(
            1,
            None,
            "#hero",
            "section",
            RectF64::new(0.0, 0.0, 1280.0, 420.0),
        );

        // テキストもインタラクティブ性も持たない背景装飾レイヤ
        let mut bg_layer = make_node(
            2,
            Some(1),
            "#hero-backdrop",
            "div",
            RectF64::new(0.0, 0.0, 1280.0, 420.0),
        );
        bg_layer.style = ComputedStyleSubset {
            position: PositionMode::Absolute,
            background_color: Rgba {
                r: 18,
                g: 28,
                b: 54,
                a: 1.0,
            },
            ..Default::default()
        };

        let mut hero_copy = make_node(
            3,
            Some(1),
            "#hero-copy",
            "h1",
            RectF64::new(96.0, 120.0, 640.0, 64.0),
        );
        hero_copy.text_content = "ヒーロー背景上の見出し".to_string();

        let mut hero_cta = make_node(
            4,
            Some(1),
            "#hero-cta",
            "button",
            RectF64::new(96.0, 212.0, 180.0, 48.0),
        );
        hero_cta.text_content = "はじめる".to_string();

        let vp = make_viewport(vec![hero, bg_layer, hero_copy, hero_cta]);
        let outcome = evaluate(&[vp], &TrenchConfig::default());

        assert!((outcome.score - 1.0).abs() < 1e-9);
        assert!(outcome.faults.is_empty());
    }

    #[test]
    fn overflow_hidden_container_detects_cutoff_while_auto_scroll_passes() {
        let root = make_node(
            1,
            None,
            "#grid",
            "div",
            RectF64::new(0.0, 0.0, 800.0, 400.0),
        );

        // overflow-x: hidden で scroll_width が client_width を 55px 超過
        let mut clipped_box = make_node(
            2,
            Some(1),
            "#clipped-card",
            "div",
            RectF64::new(20.0, 20.0, 160.0, 48.0),
        );
        clipped_box.style = ComputedStyleSubset {
            overflow_x: OverflowMode::Hidden,
            ..Default::default()
        };
        clipped_box.client_width = 160.0;
        clipped_box.scroll_width = 215.0;
        clipped_box.text_content = "長いカードタイトル文字列が途中で切れる".to_string();

        // overflow-x: auto の正当な横スクロール領域は誤検知しない
        let mut scroll_box = make_node(
            3,
            Some(1),
            "#code-scroll",
            "pre",
            RectF64::new(20.0, 100.0, 320.0, 80.0),
        );
        scroll_box.style = ComputedStyleSubset {
            overflow_x: OverflowMode::Auto,
            ..Default::default()
        };
        scroll_box.client_width = 320.0;
        scroll_box.scroll_width = 640.0;
        scroll_box.text_content = "cargo test --all-targets".to_string();

        let vp = make_viewport(vec![root, clipped_box, scroll_box]);
        let outcome = evaluate(&[vp], &TrenchConfig::default());

        assert!(outcome.score < 0.90);
        assert_eq!(outcome.faults.len(), 1);
        let fault = &outcome.faults[0];
        assert_eq!(fault.metric, "overflow_x_px");
        assert_eq!(fault.severity, Severity::Error);
        assert_eq!(fault.targets, vec!["#clipped-card"]);
        assert!((fault.actual - 55.0).abs() < 1e-6);
    }

    #[test]
    fn child_text_or_interactive_protruding_outside_parent_container_is_detected() {
        let mut card = make_node(
            1,
            None,
            "#plan-card",
            "div",
            RectF64::new(40.0, 40.0, 200.0, 140.0),
        );
        card.style.background_color = Rgba::WHITE;

        // 親カード右端 (240.0) を 46.0px 超過して x=286.0 まで飛び出しているテキスト要素
        let mut long_badge = make_node(
            2,
            Some(1),
            "#plan-email",
            "span",
            RectF64::new(56.0, 64.0, 230.0, 22.0),
        );
        long_badge.text_content = "enterprise-architecture-support@example.com".to_string();
        long_badge.text_boxes.push(TextBoxRect {
            bounds: RectF64::new(56.0, 64.0, 230.0, 22.0),
            text: long_badge.text_content.clone(),
        });

        let vp = make_viewport(vec![card, long_badge]);
        let outcome = evaluate(&[vp], &TrenchConfig::default());

        assert!(outcome.score < 0.90);
        assert_eq!(outcome.faults.len(), 1);
        let fault = &outcome.faults[0];
        assert_eq!(fault.metric, "overflow_x_px");
        assert_eq!(fault.targets, vec!["#plan-card", "#plan-email"]);
        assert!((fault.actual - 46.0).abs() < 1e-6);
    }

    #[test]
    fn effective_clip_bounds_detects_right_and_bottom_text_clipping() {
        let root = make_node(
            1,
            None,
            "#panel",
            "div",
            RectF64::new(0.0, 0.0, 400.0, 300.0),
        );

        // 右端クリップ: clip.right() = 110.0 に対して text_box.right() = 142.0 (32.0px 切断)
        let mut right_clipped = make_node(
            2,
            Some(1),
            "#chip-label",
            "span",
            RectF64::new(20.0, 20.0, 90.0, 28.0),
        );
        right_clipped.clip_bounds = Some(RectF64::new(20.0, 20.0, 90.0, 28.0));
        right_clipped.text_content = "ステータスタグ文字列".to_string();
        right_clipped.text_boxes.push(TextBoxRect {
            bounds: RectF64::new(24.0, 24.0, 118.0, 20.0),
            text: right_clipped.text_content.clone(),
        });

        // 下端クリップ: clip.bottom() = 120.0 に対して text_box.bottom() = 134.0 (14.0px 切断)
        let mut bottom_clipped = make_node(
            3,
            Some(1),
            "#summary-copy",
            "p",
            RectF64::new(20.0, 80.0, 240.0, 40.0),
        );
        bottom_clipped.clip_bounds = Some(RectF64::new(20.0, 80.0, 240.0, 40.0));
        bottom_clipped.text_content = "2行目が高さ不足で下端クリップされる説明文".to_string();
        bottom_clipped.text_boxes.push(TextBoxRect {
            bounds: RectF64::new(20.0, 110.0, 220.0, 24.0),
            text: bottom_clipped.text_content.clone(),
        });

        let vp = make_viewport(vec![root, right_clipped, bottom_clipped]);
        let outcome = evaluate(&[vp], &TrenchConfig::default());

        assert!(outcome.score < 0.85);
        let clip_faults: Vec<&SpatialFault> = outcome
            .faults
            .iter()
            .filter(|f| f.metric == "text_clip_px")
            .collect();
        assert_eq!(clip_faults.len(), 2);
        assert_eq!(clip_faults[0].targets, vec!["#chip-label"]);
        assert!((clip_faults[0].actual - 32.0).abs() < 1e-6);
        assert_eq!(clip_faults[1].targets, vec!["#summary-copy"]);
        assert!((clip_faults[1].actual - 14.0).abs() < 1e-6);
    }

    #[test]
    fn vertical_overflow_clip_and_minor_warn_severity_are_classified() {
        let root = make_node(1, None, "#col", "div", RectF64::new(0.0, 0.0, 400.0, 400.0));

        // overflow-y: clip で 42px 縦方向切断 (Error)
        let mut y_clipped = make_node(
            2,
            Some(1),
            "#fixed-height-card",
            "div",
            RectF64::new(20.0, 20.0, 300.0, 80.0),
        );
        y_clipped.style = ComputedStyleSubset {
            overflow_y: OverflowMode::Clip,
            ..Default::default()
        };
        y_clipped.client_height = 80.0;
        y_clipped.scroll_height = 122.0;
        y_clipped.text_content = "固定高さコンテナで下端が切れる本文".to_string();

        // overflow-x: visible の親コンテナに対する 4px の軽微なテキストはみ出し (Warn)
        let mut minor_card = make_node(
            3,
            Some(1),
            "#minor-card",
            "div",
            RectF64::new(20.0, 140.0, 200.0, 60.0),
        );
        minor_card.style.background_color = Rgba::WHITE;
        let mut minor_text = make_node(
            4,
            Some(3),
            "#minor-label",
            "span",
            RectF64::new(24.0, 156.0, 200.0, 20.0),
        );
        minor_text.text_content = "わずかに右端を超えるラベル".to_string();

        let vp = make_viewport(vec![root, y_clipped, minor_card, minor_text]);
        let outcome = evaluate(&[vp], &TrenchConfig::default());

        assert!(outcome.score < 0.92);
        assert_eq!(outcome.faults.len(), 2);
        assert_eq!(outcome.faults[0].metric, "overflow_y_px");
        assert_eq!(outcome.faults[0].severity, Severity::Error);
        assert!((outcome.faults[0].actual - 42.0).abs() < 1e-6);
        assert_eq!(outcome.faults[1].metric, "overflow_x_px");
        assert_eq!(outcome.faults[1].severity, Severity::Warn);
        assert!((outcome.faults[1].actual - 4.0).abs() < 1e-6);
    }

    #[test]
    fn score_degrades_smoothly_and_stays_within_unit_interval() {
        let build_overlap_case = |overlap_w: f64| -> f64 {
            let root = make_node(1, None, "#bar", "div", RectF64::new(0.0, 0.0, 500.0, 80.0));
            let mut a = make_node(
                2,
                Some(1),
                "#a",
                "button",
                RectF64::new(0.0, 10.0, 120.0, 44.0),
            );
            a.text_content = "A".to_string();
            let mut b = make_node(
                3,
                Some(1),
                "#b",
                "button",
                RectF64::new(120.0 - overlap_w, 10.0, 120.0, 44.0),
            );
            b.text_content = "B".to_string();
            evaluate(&[make_viewport(vec![root, a, b])], &TrenchConfig::default()).score
        };

        let clean = build_overlap_case(0.0);
        let minor = build_overlap_case(8.0);
        let medium = build_overlap_case(40.0);
        let severe = build_overlap_case(120.0);

        assert!((clean - 1.0).abs() < 1e-9);
        assert!(clean > minor && minor > medium && medium > severe);
        assert!((0.0..=1.0).contains(&severe));
    }
}
