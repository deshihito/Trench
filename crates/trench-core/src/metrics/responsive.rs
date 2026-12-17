use std::collections::{HashMap, HashSet};

use crate::config::TrenchConfig;
use crate::ir::{
    DimensionKey, MetricOutcome, NormalizedNode, NormalizedViewport, OverflowMode, PositionMode,
    RectF64, Severity, SpatialFault,
};

const ROOT_OVERFLOW_TOLERANCE_PX: f64 = 1.0;
const OFFSCREEN_TOLERANCE_PX: f64 = 1.0;
const MIN_RESPONSIVE_KEY_WIDTH_PX: f64 = 48.0;
const READING_INVERSION_GAP_TOL_PX: f64 = 4.0;
const READING_INVERSION_MIN_DELTA_PX: f64 = 8.0;

pub fn evaluate(viewports: &[NormalizedViewport], config: &TrenchConfig) -> MetricOutcome {
    let _ = config;
    if viewports.is_empty() {
        return MetricOutcome::clean();
    }

    let mut all_faults: Vec<SpatialFault> = Vec::new();
    let mut vp_penalties: Vec<f64> = vec![0.0; viewports.len()];

    let trees: Vec<ViewportGraph<'_>> = viewports.iter().map(ViewportGraph::build).collect();

    for (vp_idx, (vp, graph)) in viewports.iter().zip(trees.iter()).enumerate() {
        let (penalty, mut faults) = evaluate_single_viewport(vp, graph);
        vp_penalties[vp_idx] += penalty;
        all_faults.append(&mut faults);
    }

    if viewports.len() >= 2 {
        if let Some((ref_idx, _)) = viewports
            .iter()
            .enumerate()
            .max_by_key(|(_, vp)| vp.viewport.width)
        {
            let ref_vp = &viewports[ref_idx];
            let ref_graph = &trees[ref_idx];

            for (vp_idx, (vp, graph)) in viewports.iter().zip(trees.iter()).enumerate() {
                if vp_idx == ref_idx || vp.viewport.width >= ref_vp.viewport.width {
                    continue;
                }
                let (cross_penalty, mut cross_faults) =
                    evaluate_cross_viewport_collapse(ref_vp, ref_graph, vp, graph);
                vp_penalties[vp_idx] += cross_penalty;
                all_faults.append(&mut cross_faults);
            }
        }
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
        let vp_scores: Vec<f64> = vp_penalties
            .iter()
            .map(|p| (1.0 - *p).clamp(0.0, 1.0))
            .collect();
        let min_score = vp_scores.iter().copied().fold(1.0_f64, f64::min);
        let mean_score = vp_scores.iter().sum::<f64>() / (vp_scores.len() as f64);
        (0.65 * min_score + 0.35 * mean_score).clamp(0.0, 0.98)
    };

    MetricOutcome {
        score,
        faults: all_faults,
    }
}

struct ViewportGraph<'a> {
    nodes: &'a [NormalizedNode],
    children: Vec<Vec<usize>>,
    subtree_has_content: Vec<bool>,
    subtree_has_interactive: Vec<bool>,
    in_bounded_horiz_scroll: Vec<bool>,
    in_bounded_nonroot_clip: Vec<bool>,
    in_nav_or_aside: Vec<bool>,
    in_header: Vec<bool>,
    effective_clip: Vec<Option<RectF64>>,
}

impl<'a> ViewportGraph<'a> {
    fn build(vp: &'a NormalizedViewport) -> Self {
        let nodes = &vp.nodes;
        let n = nodes.len();
        let vp_w = vp.viewport.width as f64;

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

        let mut subtree_has_content: Vec<bool> = nodes
            .iter()
            .map(|node| has_positive_area(node) && (is_interactive_like(node) || has_text(node)))
            .collect();
        let mut subtree_has_interactive: Vec<bool> =
            nodes.iter().map(is_interactive_like).collect();

        for i in 0..n {
            if subtree_has_content[i] || subtree_has_interactive[i] {
                let has_c = subtree_has_content[i];
                let has_i = subtree_has_interactive[i];
                let mut cur = parent_idx[i];
                let mut steps = 0;
                while let Some(p) = cur {
                    if steps > n {
                        break;
                    }
                    let already = (!has_c || subtree_has_content[p])
                        && (!has_i || subtree_has_interactive[p]);
                    if already {
                        break;
                    }
                    if has_c {
                        subtree_has_content[p] = true;
                    }
                    if has_i {
                        subtree_has_interactive[p] = true;
                    }
                    cur = parent_idx[p];
                    steps += 1;
                }
            }
        }

        let mut in_bounded_horiz_scroll = vec![false; n];
        let mut in_bounded_nonroot_clip = vec![false; n];
        let mut in_nav_or_aside = vec![false; n];
        let mut in_header = vec![false; n];
        let mut effective_clip = vec![None; n];

        for i in 0..n {
            let chain = ancestor_chain_root_to_node(i, &parent_idx);
            let mut active_clip: Option<RectF64> = None;
            let mut horiz_scroll = false;
            let mut nonroot_clip = false;
            let mut nav_or_aside = false;
            let mut header_anc = false;

            for (pos, &anc_idx) in chain.iter().enumerate() {
                let anc = &nodes[anc_idx];
                let is_self = pos + 1 == chain.len();

                if anc.style.position == PositionMode::Fixed {
                    active_clip = None;
                    if !is_self {
                        horiz_scroll = false;
                        nonroot_clip = false;
                    }
                }

                let tag = anc.tag_name.as_str();
                let role = anc.role.as_deref().unwrap_or("");
                if matches!(tag, "nav" | "aside")
                    || role.eq_ignore_ascii_case("navigation")
                    || role.eq_ignore_ascii_case("complementary")
                {
                    nav_or_aside = true;
                }
                if tag == "header" || role.eq_ignore_ascii_case("banner") {
                    header_anc = true;
                }

                if is_self {
                    if let Some(explicit_clip) = anc.clip_bounds {
                        active_clip = Some(match active_clip {
                            Some(c) => intersect_or_zero(c, explicit_clip),
                            None => explicit_clip,
                        });
                    }
                    break;
                }

                if !is_root_tag(tag) {
                    let fits_vp = anc.bounds.x >= -OFFSCREEN_TOLERANCE_PX
                        && anc.bounds.right() <= vp_w + OFFSCREEN_TOLERANCE_PX;
                    if fits_vp
                        && matches!(
                            anc.style.overflow_x,
                            OverflowMode::Auto | OverflowMode::Scroll
                        )
                    {
                        horiz_scroll = true;
                    }
                    if fits_vp && anc.style.overflow_x.clips_content() {
                        nonroot_clip = true;
                    }
                }

                if !is_root_tag(tag)
                    && (anc.style.overflow_x.clips_content()
                        || anc.style.overflow_y.clips_content())
                {
                    let c_rect = container_client_rect(anc);
                    active_clip = Some(match active_clip {
                        Some(c) => intersect_or_zero(c, c_rect),
                        None => c_rect,
                    });
                }
            }

            in_bounded_horiz_scroll[i] = horiz_scroll;
            in_bounded_nonroot_clip[i] = nonroot_clip;
            in_nav_or_aside[i] = nav_or_aside;
            in_header[i] = header_anc;
            effective_clip[i] = active_clip;
        }

        Self {
            nodes,
            children,
            subtree_has_content,
            subtree_has_interactive,
            in_bounded_horiz_scroll,
            in_bounded_nonroot_clip,
            in_nav_or_aside,
            in_header,
            effective_clip,
        }
    }
}

fn ancestor_chain_root_to_node(start: usize, parent_idx: &[Option<usize>]) -> Vec<usize> {
    let mut chain = Vec::new();
    let mut cur = Some(start);
    let max_steps = parent_idx.len();
    while let Some(idx) = cur {
        if chain.len() > max_steps || chain.contains(&idx) {
            break;
        }
        chain.push(idx);
        cur = parent_idx[idx];
    }
    chain.reverse();
    chain
}

fn is_root_tag(tag: &str) -> bool {
    tag.eq_ignore_ascii_case("html") || tag.eq_ignore_ascii_case("body")
}

fn has_positive_area(node: &NormalizedNode) -> bool {
    node.bounds.width.is_finite()
        && node.bounds.height.is_finite()
        && node.bounds.width > 0.0
        && node.bounds.height > 0.0
}

fn has_text(node: &NormalizedNode) -> bool {
    !node.text_content.trim().is_empty()
        || node
            .text_boxes
            .iter()
            .any(|tb| !tb.text.trim().is_empty() && tb.bounds.width > 0.0 && tb.bounds.height > 0.0)
}

fn is_interactive_like(node: &NormalizedNode) -> bool {
    if node.is_interactive {
        return true;
    }
    let tag = node.tag_name.as_str();
    if matches!(tag, "button" | "input" | "select" | "textarea" | "summary") {
        return true;
    }
    node.role.as_deref().is_some_and(|r| {
        r.split_ascii_whitespace().any(|tok| {
            matches!(
                tok.to_ascii_lowercase().as_str(),
                "button"
                    | "link"
                    | "tab"
                    | "menuitem"
                    | "checkbox"
                    | "radio"
                    | "switch"
                    | "combobox"
                    | "slider"
            )
        })
    })
}

fn is_heading_like(node: &NormalizedNode) -> bool {
    let tag = node.tag_name.as_str();
    if matches!(tag, "h1" | "h2" | "h3") {
        return true;
    }
    if node
        .role
        .as_deref()
        .is_some_and(|r| r.trim().eq_ignore_ascii_case("heading"))
    {
        return true;
    }
    node.style.font_size_px >= 24.0 && node.style.font_weight >= 600 && has_text(node)
}

fn is_primary_heading(node: &NormalizedNode) -> bool {
    matches!(node.tag_name.as_str(), "h1" | "h2")
        || (node
            .role
            .as_deref()
            .is_some_and(|r| r.trim().eq_ignore_ascii_case("heading"))
            && node.style.font_size_px >= 20.0)
}

fn is_key_responsive_element(node: &NormalizedNode) -> bool {
    is_heading_like(node) || is_interactive_like(node)
}

fn is_modal_dialog(node: &NormalizedNode) -> bool {
    node.tag_name.eq_ignore_ascii_case("dialog")
        || node.role.as_deref().is_some_and(|r| {
            let rl = r.trim();
            rl.eq_ignore_ascii_case("dialog") || rl.eq_ignore_ascii_case("alertdialog")
        })
}

fn container_client_rect(node: &NormalizedNode) -> RectF64 {
    let w = if node.client_width.is_finite() && node.client_width > 0.0 {
        node.client_width
    } else {
        node.bounds.width.max(0.0)
    };
    let h = if node.client_height.is_finite() && node.client_height > 0.0 {
        node.client_height
    } else {
        node.bounds.height.max(0.0)
    };
    RectF64::new(node.bounds.x, node.bounds.y, w, h)
}

fn intersect_or_zero(a: RectF64, b: RectF64) -> RectF64 {
    if let Some(hit) = a.intersection(&b) {
        hit
    } else {
        RectF64::new(a.x.max(b.x), a.y.max(b.y), 0.0, 0.0)
    }
}

fn visible_horizontal_span_in_viewport(
    node: &NormalizedNode,
    clip: Option<RectF64>,
    vp_w: f64,
) -> f64 {
    let mut left = node.bounds.x.max(0.0);
    let mut right = node.bounds.right().min(vp_w);
    if let Some(c) = clip {
        left = left.max(c.x);
        right = right.min(c.right());
    }
    (right - left).max(0.0)
}

fn evaluate_single_viewport(
    vp: &NormalizedViewport,
    graph: &ViewportGraph<'_>,
) -> (f64, Vec<SpatialFault>) {
    let vp_w = vp.viewport.width as f64;
    if vp_w <= 0.0 {
        return (0.0, Vec::new());
    }
    let vp_label = vp.viewport.label();
    let mut faults = Vec::new();
    let mut penalty = 0.0_f64;

    // 1. ルート水平スクロール発生 (`root_overflow_x_px`)
    let root_overflow_px = vp.doc_scroll_width - vp_w;
    if root_overflow_px > ROOT_OVERFLOW_TOLERANCE_PX {
        let culprits = identify_root_overflow_culprits(vp, graph, vp_w);
        let ratio = root_overflow_px / vp_w.max(1.0);
        penalty += 0.28 + (ratio * 1.4).min(0.47);

        faults.push(SpatialFault {
            dim: DimensionKey::ResponsiveStability,
            viewport: vp_label.clone(),
            severity: Severity::Error,
            targets: culprits.clone(),
            metric: "root_overflow_x_px".to_string(),
            actual: root_overflow_px,
            expected: 0.0,
            hint: format!(
                "ビューポート幅 {}px に対してドキュメント横幅が {:.1}px（超過 {:.1}px）となり、ルート水平スクロールが発生しています。原因要素 `{}` に `max-width: 100%`・`min-width: 0`・`flex-wrap: wrap` を適用するか、広幅コンテンツを `overflow-x: auto` コンテナで包んでください。",
                vp.viewport.width,
                vp.doc_scroll_width,
                root_overflow_px,
                culprits.join(", ")
            ),
        });
    }

    // 2. 画面外押し出し要素 (`offscreen_x_px`)
    let n = graph.nodes.len();
    let mut raw_offscreen = vec![0.0_f64; n];
    let mut left_out = vec![0.0_f64; n];
    let mut right_out = vec![0.0_f64; n];

    for (idx, node) in graph.nodes.iter().enumerate() {
        if !has_positive_area(node) || is_root_tag(&node.tag_name) {
            continue;
        }
        if graph.in_bounded_horiz_scroll[idx] {
            continue;
        }
        if graph.in_bounded_nonroot_clip[idx] && !graph.subtree_has_content[idx] {
            continue;
        }

        let l_ex = (-node.bounds.x).max(0.0);
        let r_ex = (node.bounds.right() - vp_w).max(0.0);
        let total_ex = l_ex + r_ex;
        if total_ex > OFFSCREEN_TOLERANCE_PX {
            raw_offscreen[idx] = total_ex;
            left_out[idx] = l_ex;
            right_out[idx] = r_ex;
        }
    }

    let mut offscreen_penalty = 0.0_f64;
    for (idx, node) in graph.nodes.iter().enumerate() {
        let over_px = raw_offscreen[idx];
        if over_px <= OFFSCREEN_TOLERANCE_PX {
            continue;
        }
        let max_child_over = graph.children[idx]
            .iter()
            .map(|&c| raw_offscreen[c])
            .fold(0.0_f64, f64::max);
        if max_child_over >= over_px - 2.0 {
            continue;
        }

        let completely_outside = node.bounds.right() <= 0.0 || node.bounds.x >= vp_w;
        let is_key = is_key_responsive_element(node) || graph.subtree_has_interactive[idx];
        let severity = if completely_outside || is_key || over_px >= 12.0 {
            Severity::Error
        } else {
            Severity::Warn
        };

        let ratio = (over_px / vp_w.max(1.0)).min(1.0);
        let boost = if is_key { 1.35 } else { 1.0 };
        offscreen_penalty += (0.12 + 0.30 * ratio) * boost;

        let detail = if left_out[idx] > OFFSCREEN_TOLERANCE_PX
            && right_out[idx] > OFFSCREEN_TOLERANCE_PX
        {
            format!(
                "左端が -{:.1}px、右端が {:.1}px（ビューポート幅 {}px 超過 +{:.1}px）と両側へはみ出しています",
                left_out[idx],
                node.bounds.right(),
                vp.viewport.width,
                right_out[idx]
            )
        } else if left_out[idx] > OFFSCREEN_TOLERANCE_PX {
            format!(
                "左端座標が {:.1}px となり、画面左外へ {:.1}px 押し出されています",
                node.bounds.x, left_out[idx]
            )
        } else {
            format!(
                "右端座標が {:.1}px となり、ビューポート幅 {}px から右外へ {:.1}px はみ出しています",
                node.bounds.right(),
                vp.viewport.width,
                right_out[idx]
            )
        };

        faults.push(SpatialFault {
            dim: DimensionKey::ResponsiveStability,
            viewport: vp_label.clone(),
            severity,
            targets: vec![node.selector.clone()],
            metric: "offscreen_x_px".to_string(),
            actual: over_px,
            expected: 0.0,
            hint: format!(
                "要素 `{}` が{}。固定横幅（width / min-width）や負のマージン・絶対配置座標を見直し、ビューポート内に収まるよう調整してください。",
                node.selector, detail
            ),
        });
    }
    penalty += offscreen_penalty.min(0.65);

    // 3. 視覚読み順逆転 (`reading_order_inversion_px`)
    let (inv_penalty, mut inv_faults) = detect_reading_order_inversions(vp, graph);
    penalty += inv_penalty;
    faults.append(&mut inv_faults);

    (penalty.min(1.0), faults)
}

fn identify_root_overflow_culprits(
    vp: &NormalizedViewport,
    graph: &ViewportGraph<'_>,
    vp_w: f64,
) -> Vec<String> {
    let mut candidates: Vec<(usize, f64)> = Vec::new();

    for (idx, node) in graph.nodes.iter().enumerate() {
        if !has_positive_area(node) || is_root_tag(&node.tag_name) {
            continue;
        }
        if graph.in_bounded_horiz_scroll[idx] {
            continue;
        }
        let unclipped_right = match graph.effective_clip[idx] {
            Some(clip) => node.bounds.right().min(clip.right()),
            None => {
                if node.style.overflow_x.clips_content() {
                    node.bounds.right()
                } else {
                    node.bounds.right().max(node.bounds.x + node.scroll_width)
                }
            }
        };
        let excess = unclipped_right - vp_w;
        if excess > ROOT_OVERFLOW_TOLERANCE_PX {
            candidates.push((idx, excess));
        }
    }

    if candidates.is_empty() {
        if let Some(root) = vp
            .nodes
            .iter()
            .find(|n| n.tag_name.eq_ignore_ascii_case("body"))
            .or_else(|| vp.nodes.first())
        {
            return vec![root.selector.clone()];
        }
        return vec!["document".to_string()];
    }

    let candidate_set: HashSet<usize> = candidates.iter().map(|&(idx, _)| idx).collect();
    let excess_map: HashMap<usize, f64> = candidates.iter().copied().collect();

    let mut leaf_culprits: Vec<(usize, f64)> = candidates
        .iter()
        .copied()
        .filter(|&(idx, ex)| {
            !graph.children[idx].iter().any(|c| {
                candidate_set.contains(c) && excess_map.get(c).copied().unwrap_or(0.0) >= ex - 2.0
            })
        })
        .collect();

    leaf_culprits.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));

    let mut selectors: Vec<String> = Vec::new();
    for (idx, _) in leaf_culprits {
        let sel = &graph.nodes[idx].selector;
        if !selectors.contains(sel) {
            selectors.push(sel.clone());
        }
        if selectors.len() >= 3 {
            break;
        }
    }

    if selectors.is_empty() {
        candidates.sort_by(|a, b| b.1.total_cmp(&a.1));
        selectors.push(graph.nodes[candidates[0].0].selector.clone());
    }

    selectors
}

fn detect_reading_order_inversions(
    vp: &NormalizedViewport,
    graph: &ViewportGraph<'_>,
) -> (f64, Vec<SpatialFault>) {
    let vp_label = vp.viewport.label();
    let mut faults = Vec::new();
    let mut penalty = 0.0_f64;

    for parent_idx in 0..graph.nodes.len() {
        let raw_children = &graph.children[parent_idx];
        if raw_children.len() < 2 {
            continue;
        }

        let eligible: Vec<usize> = raw_children
            .iter()
            .copied()
            .filter(|&c_idx| {
                let c = &graph.nodes[c_idx];
                has_positive_area(c)
                    && !matches!(c.style.position, PositionMode::Fixed | PositionMode::Sticky)
                    && !is_modal_dialog(c)
            })
            .collect();

        if eligible.len() < 2 {
            continue;
        }

        let content_bearing: Vec<usize> = eligible
            .iter()
            .copied()
            .filter(|&c_idx| graph.subtree_has_content[c_idx])
            .collect();

        let siblings = if content_bearing.len() >= 2 {
            &content_bearing
        } else {
            &eligible
        };

        for pair in siblings.windows(2) {
            let a_idx = pair[0];
            let b_idx = pair[1];
            let a = &graph.nodes[a_idx];
            let b = &graph.nodes[b_idx];

            let vertical_inverted = b.bounds.bottom() <= a.bounds.y + READING_INVERSION_GAP_TOL_PX
                && (a.bounds.y - b.bounds.y) >= READING_INVERSION_MIN_DELTA_PX;

            let y_overlap =
                (a.bounds.bottom().min(b.bounds.bottom()) - a.bounds.y.max(b.bounds.y)).max(0.0);
            let min_h = a.bounds.height.min(b.bounds.height);
            let shares_row = min_h > 0.0 && y_overlap > 0.3 * min_h;
            let horizontal_inverted = shares_row
                && b.bounds.right() <= a.bounds.x + READING_INVERSION_GAP_TOL_PX
                && (a.bounds.x - b.bounds.x) >= READING_INVERSION_MIN_DELTA_PX;

            if !vertical_inverted && !horizontal_inverted {
                continue;
            }

            let (inversion_px, axis_desc) = if vertical_inverted {
                (a.bounds.y - b.bounds.y, "上方")
            } else {
                (a.bounds.x - b.bounds.x, "左方")
            };

            let involves_interactive =
                graph.subtree_has_interactive[a_idx] || graph.subtree_has_interactive[b_idx];
            let severity = if involves_interactive || inversion_px >= 120.0 {
                Severity::Error
            } else {
                Severity::Warn
            };

            let norm_inv = (inversion_px / 200.0).min(1.0);
            penalty += 0.12 + 0.16 * norm_inv;

            faults.push(SpatialFault {
                dim: DimensionKey::ResponsiveStability,
                viewport: vp_label.clone(),
                severity,
                targets: vec![a.selector.clone(), b.selector.clone()],
                metric: "reading_order_inversion_px".to_string(),
                actual: inversion_px,
                expected: 0.0,
                hint: format!(
                    "同一親内の兄弟要素 `{}`（DOM 先行）より後続の `{}` が視覚的に {:.1}px {}へ配置されており、DOM 論理順序と視覚読み順が逆転しています。`row-reverse` / `column-reverse` や過度な CSS `order` 指定を避け、DOM 構造と視覚フローを一致させてください。",
                    a.selector, b.selector, inversion_px, axis_desc
                ),
            });
        }
    }

    (penalty.min(0.55), faults)
}

fn evaluate_cross_viewport_collapse(
    ref_vp: &NormalizedViewport,
    ref_graph: &ViewportGraph<'_>,
    narrow_vp: &NormalizedViewport,
    narrow_graph: &ViewportGraph<'_>,
) -> (f64, Vec<SpatialFault>) {
    let ref_w = ref_vp.viewport.width as f64;
    let narrow_w = narrow_vp.viewport.width as f64;
    if ref_w <= 0.0 || narrow_w <= 0.0 {
        return (0.0, Vec::new());
    }

    let ref_label = ref_vp.viewport.label();
    let narrow_label = narrow_vp.viewport.label();

    let mut narrow_by_selector: HashMap<&str, Vec<usize>> = HashMap::new();
    for (idx, node) in narrow_graph.nodes.iter().enumerate() {
        narrow_by_selector
            .entry(node.selector.as_str())
            .or_default()
            .push(idx);
    }

    let narrow_header_has_interactive = narrow_graph.nodes.iter().enumerate().any(|(idx, node)| {
        narrow_graph.in_header[idx]
            && is_interactive_like(node)
            && visible_horizontal_span_in_viewport(node, narrow_graph.effective_clip[idx], narrow_w)
                >= 24.0
    });

    let mut ref_selector_rank: HashMap<&str, usize> = HashMap::new();
    let mut used_narrow_indices: HashSet<usize> = HashSet::new();
    let mut faults = Vec::new();
    let mut penalty = 0.0_f64;

    for (d_idx, d_node) in ref_graph.nodes.iter().enumerate() {
        if !has_positive_area(d_node) || !is_key_responsive_element(d_node) {
            continue;
        }

        let d_vis_w =
            visible_horizontal_span_in_viewport(d_node, ref_graph.effective_clip[d_idx], ref_w);
        if d_vis_w < MIN_RESPONSIVE_KEY_WIDTH_PX {
            continue;
        }

        let occ_rank = {
            let entry = ref_selector_rank
                .entry(d_node.selector.as_str())
                .or_insert(0);
            let rank = *entry;
            *entry += 1;
            rank
        };

        let matched_narrow_idx = find_matching_narrow_node(
            d_node,
            occ_rank,
            narrow_graph.nodes,
            &narrow_by_selector,
            &used_narrow_indices,
        );

        match matched_narrow_idx {
            Some(n_idx) => {
                used_narrow_indices.insert(n_idx);
                let n_node = &narrow_graph.nodes[n_idx];

                let effective_w = if narrow_graph.in_bounded_horiz_scroll[n_idx] {
                    n_node.bounds.width.max(0.0)
                } else {
                    n_node
                        .bounds
                        .width
                        .min(visible_horizontal_span_in_viewport(
                            n_node,
                            narrow_graph.effective_clip[n_idx],
                            narrow_w,
                        ))
                        .max(0.0)
                };

                if effective_w < MIN_RESPONSIVE_KEY_WIDTH_PX {
                    let severity_factor =
                        1.0 - (effective_w / MIN_RESPONSIVE_KEY_WIDTH_PX).clamp(0.0, 1.0);
                    penalty += 0.25 + 0.25 * severity_factor;

                    let is_primary = is_primary_heading(d_node)
                        || d_node.tag_name == "button"
                        || effective_w < 24.0;
                    let severity = if is_primary {
                        Severity::Error
                    } else {
                        Severity::Warn
                    };

                    let reason = if effective_w <= 1.0 {
                        format!(
                            "画面外へ押し出されているかクリップにより可視幅が {:.1}px に失われています",
                            effective_w
                        )
                    } else {
                        format!(
                            "可視幅が {:.1}px（推奨最小幅 {:.0}px 未満）に異常圧縮されています",
                            effective_w, MIN_RESPONSIVE_KEY_WIDTH_PX
                        )
                    };

                    faults.push(SpatialFault {
                        dim: DimensionKey::ResponsiveStability,
                        viewport: narrow_label.clone(),
                        severity,
                        targets: vec![d_node.selector.clone()],
                        metric: "cross_viewport_collapse".to_string(),
                        actual: effective_w,
                        expected: MIN_RESPONSIVE_KEY_WIDTH_PX,
                        hint: format!(
                            "基準ビューポート（{}）で幅 {:.1}px で可視だった重要要素 `{}` が、狭幅ビューポート（{}）では{}。モバイル幅での折り返し（`flex-wrap: wrap` / 1カラム Grid）や余白・固定幅設定を見直してください。",
                            ref_label, d_vis_w, d_node.selector, narrow_label, reason
                        ),
                    });
                }
            }
            None => {
                let is_collapsible_nav_item = ref_graph.in_nav_or_aside[d_idx]
                    || (ref_graph.in_header[d_idx]
                        && !is_primary_heading(d_node)
                        && narrow_header_has_interactive);
                if is_collapsible_nav_item {
                    continue;
                }

                let is_essential = is_primary_heading(d_node) || is_interactive_like(d_node);
                if !is_essential {
                    continue;
                }

                penalty += 0.45;
                faults.push(SpatialFault {
                    dim: DimensionKey::ResponsiveStability,
                    viewport: narrow_label.clone(),
                    severity: Severity::Error,
                    targets: vec![d_node.selector.clone()],
                    metric: "cross_viewport_collapse".to_string(),
                    actual: 0.0,
                    expected: MIN_RESPONSIVE_KEY_WIDTH_PX,
                    hint: format!(
                        "基準ビューポート（{}）で幅 {:.1}px で表示されていた重要要素 `{}` が、狭幅ビューポート（{}）で脱落（非表示化または面積ゼロ崩壊）しています。誤った `display: none` や高さ 0 の `overflow: hidden` 親による消失がないか確認してください。",
                        ref_label, d_vis_w, d_node.selector, narrow_label
                    ),
                });
            }
        }
    }

    (penalty.min(0.75), faults)
}

fn find_matching_narrow_node(
    d_node: &NormalizedNode,
    occ_rank: usize,
    narrow_nodes: &[NormalizedNode],
    narrow_by_selector: &HashMap<&str, Vec<usize>>,
    used_indices: &HashSet<usize>,
) -> Option<usize> {
    let d_text = d_node.text_content.trim();

    if let Some(candidates) = narrow_by_selector.get(d_node.selector.as_str()) {
        if !d_text.is_empty() {
            if let Some(&exact_idx) = candidates.iter().find(|&&idx| {
                !used_indices.contains(&idx)
                    && narrow_nodes[idx].tag_name == d_node.tag_name
                    && narrow_nodes[idx].text_content.trim() == d_text
            }) {
                return Some(exact_idx);
            }
        }
        if let Some(&ranked_idx) = candidates
            .get(occ_rank)
            .filter(|&&idx| !used_indices.contains(&idx))
        {
            return Some(ranked_idx);
        }
        if let Some(&any_idx) = candidates.iter().find(|&&idx| !used_indices.contains(&idx)) {
            return Some(any_idx);
        }
    }

    if !d_text.is_empty() {
        let mut text_matches = narrow_nodes.iter().enumerate().filter(|&(idx, n)| {
            !used_indices.contains(&idx)
                && n.tag_name == d_node.tag_name
                && n.text_content.trim() == d_text
        });
        if let Some((first_idx, _)) = text_matches.next() {
            if text_matches.next().is_none() {
                return Some(first_idx);
            }
        }
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::ViewportSpec;
    use crate::ir::{ComputedStyleSubset, Rgba};

    fn make_norm_node(
        node_id: usize,
        parent_id: Option<usize>,
        selector: &str,
        tag_name: &str,
        bounds: RectF64,
    ) -> NormalizedNode {
        let is_interactive = matches!(
            tag_name,
            "button" | "a" | "input" | "select" | "textarea" | "summary"
        );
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
            scroll_width: bounds.width.max(0.0),
            scroll_height: bounds.height.max(0.0),
            client_width: bounds.width.max(0.0),
            client_height: bounds.height.max(0.0),
            paint_order: node_id,
            effective_bg: Rgba::WHITE,
            style: ComputedStyleSubset::default(),
            text_boxes: Vec::new(),
        }
    }

    fn make_vp(
        name: &str,
        width: u32,
        height: u32,
        doc_scroll_width: f64,
        nodes: Vec<NormalizedNode>,
    ) -> NormalizedViewport {
        NormalizedViewport {
            viewport: ViewportSpec::new(name, width, height),
            doc_scroll_width,
            doc_scroll_height: (height as f64).max(1200.0),
            nodes,
        }
    }

    #[test]
    fn empty_viewports_returns_clean_outcome() {
        let outcome = evaluate(&[], &TrenchConfig::default());
        assert_eq!(outcome.score, 1.0);
        assert!(outcome.faults.is_empty());
    }

    #[test]
    fn clean_triad_responsive_layout_with_hamburger_nav_scores_perfect_one() {
        let mut d_h1 = make_norm_node(
            10,
            Some(2),
            "#hero-title",
            "h1",
            RectF64::new(80.0, 120.0, 640.0, 56.0),
        );
        d_h1.text_content = "Deterministic Spatial UI Engine".to_string();
        let mut d_cta = make_norm_node(
            11,
            Some(2),
            "#get-started",
            "button",
            RectF64::new(80.0, 200.0, 200.0, 48.0),
        );
        d_cta.text_content = "無料で始める".to_string();

        let desktop = make_vp(
            "desktop",
            1280,
            800,
            1280.0,
            vec![
                make_norm_node(
                    1,
                    None,
                    "body",
                    "body",
                    RectF64::new(0.0, 0.0, 1280.0, 800.0),
                ),
                make_norm_node(
                    3,
                    Some(1),
                    "header",
                    "header",
                    RectF64::new(0.0, 0.0, 1280.0, 64.0),
                ),
                make_norm_node(
                    4,
                    Some(3),
                    "nav.top-nav",
                    "nav",
                    RectF64::new(600.0, 12.0, 600.0, 40.0),
                ),
                make_norm_node(
                    5,
                    Some(4),
                    "a.nav-docs",
                    "a",
                    RectF64::new(620.0, 16.0, 96.0, 32.0),
                ),
                make_norm_node(
                    6,
                    Some(4),
                    "a.nav-pricing",
                    "a",
                    RectF64::new(740.0, 16.0, 96.0, 32.0),
                ),
                make_norm_node(
                    2,
                    Some(1),
                    "main",
                    "main",
                    RectF64::new(0.0, 64.0, 1280.0, 736.0),
                ),
                d_h1,
                d_cta,
                make_norm_node(
                    12,
                    Some(2),
                    "#card-1",
                    "article",
                    RectF64::new(80.0, 300.0, 520.0, 220.0),
                ),
                make_norm_node(
                    13,
                    Some(2),
                    "#card-2",
                    "article",
                    RectF64::new(640.0, 300.0, 520.0, 220.0),
                ),
            ],
        );

        let mut t_h1 = make_norm_node(
            10,
            Some(2),
            "#hero-title",
            "h1",
            RectF64::new(32.0, 100.0, 704.0, 56.0),
        );
        t_h1.text_content = "Deterministic Spatial UI Engine".to_string();
        let mut t_cta = make_norm_node(
            11,
            Some(2),
            "#get-started",
            "button",
            RectF64::new(32.0, 180.0, 200.0, 48.0),
        );
        t_cta.text_content = "無料で始める".to_string();
        let tablet = make_vp(
            "tablet",
            768,
            1024,
            768.0,
            vec![
                make_norm_node(
                    1,
                    None,
                    "body",
                    "body",
                    RectF64::new(0.0, 0.0, 768.0, 1024.0),
                ),
                make_norm_node(
                    3,
                    Some(1),
                    "header",
                    "header",
                    RectF64::new(0.0, 0.0, 768.0, 64.0),
                ),
                make_norm_node(
                    7,
                    Some(3),
                    "#menu-toggle",
                    "button",
                    RectF64::new(696.0, 12.0, 56.0, 40.0),
                ),
                make_norm_node(
                    2,
                    Some(1),
                    "main",
                    "main",
                    RectF64::new(0.0, 64.0, 768.0, 960.0),
                ),
                t_h1,
                t_cta,
                make_norm_node(
                    12,
                    Some(2),
                    "#card-1",
                    "article",
                    RectF64::new(32.0, 260.0, 340.0, 220.0),
                ),
                make_norm_node(
                    13,
                    Some(2),
                    "#card-2",
                    "article",
                    RectF64::new(396.0, 260.0, 340.0, 220.0),
                ),
            ],
        );

        let mut m_h1 = make_norm_node(
            10,
            Some(2),
            "#hero-title",
            "h1",
            RectF64::new(16.0, 88.0, 358.0, 84.0),
        );
        m_h1.text_content = "Deterministic Spatial UI Engine".to_string();
        let mut m_cta = make_norm_node(
            11,
            Some(2),
            "#get-started",
            "button",
            RectF64::new(16.0, 192.0, 358.0, 48.0),
        );
        m_cta.text_content = "無料で始める".to_string();
        let mobile = make_vp(
            "mobile",
            390,
            844,
            390.0,
            vec![
                make_norm_node(
                    1,
                    None,
                    "body",
                    "body",
                    RectF64::new(0.0, 0.0, 390.0, 1200.0),
                ),
                make_norm_node(
                    3,
                    Some(1),
                    "header",
                    "header",
                    RectF64::new(0.0, 0.0, 390.0, 60.0),
                ),
                make_norm_node(
                    7,
                    Some(3),
                    "#menu-toggle",
                    "button",
                    RectF64::new(318.0, 10.0, 56.0, 40.0),
                ),
                make_norm_node(
                    2,
                    Some(1),
                    "main",
                    "main",
                    RectF64::new(0.0, 60.0, 390.0, 1140.0),
                ),
                m_h1,
                m_cta,
                make_norm_node(
                    12,
                    Some(2),
                    "#card-1",
                    "article",
                    RectF64::new(16.0, 272.0, 358.0, 200.0),
                ),
                make_norm_node(
                    13,
                    Some(2),
                    "#card-2",
                    "article",
                    RectF64::new(16.0, 488.0, 358.0, 200.0),
                ),
            ],
        );

        let outcome = evaluate(&[desktop, tablet, mobile], &TrenchConfig::default());
        assert_eq!(
            outcome.score, 1.0,
            "unexpected faults: {:?}",
            outcome.faults
        );
        assert!(outcome.faults.is_empty());
    }

    #[test]
    fn detects_root_horizontal_scroll_and_identifies_culprit_element() {
        let desktop = make_vp(
            "desktop",
            1280,
            800,
            1280.0,
            vec![
                make_norm_node(
                    1,
                    None,
                    "body",
                    "body",
                    RectF64::new(0.0, 0.0, 1280.0, 800.0),
                ),
                make_norm_node(
                    2,
                    Some(1),
                    "table#comparison",
                    "table",
                    RectF64::new(40.0, 120.0, 640.0, 300.0),
                ),
            ],
        );

        let mobile = make_vp(
            "mobile",
            390,
            844,
            660.0,
            vec![
                make_norm_node(
                    1,
                    None,
                    "body",
                    "body",
                    RectF64::new(0.0, 0.0, 390.0, 844.0),
                ),
                make_norm_node(
                    2,
                    Some(1),
                    "table#comparison",
                    "table",
                    RectF64::new(20.0, 120.0, 640.0, 300.0),
                ),
            ],
        );

        let outcome = evaluate(&[desktop, mobile], &TrenchConfig::default());
        assert!(
            outcome.score <= 0.65,
            "expected penalised score, got {}",
            outcome.score
        );

        let root_fault = outcome
            .faults
            .iter()
            .find(|f| f.metric == "root_overflow_x_px")
            .expect("must detect root_overflow_x_px");
        assert_eq!(root_fault.dim, DimensionKey::ResponsiveStability);
        assert_eq!(root_fault.viewport, "390x844");
        assert_eq!(root_fault.severity, Severity::Error);
        assert!((root_fault.actual - 270.0).abs() < 1e-6);
        assert_eq!(root_fault.expected, 0.0);
        assert!(root_fault.targets.contains(&"table#comparison".to_string()));
    }

    #[test]
    fn ignores_subpixel_root_scroll_width_within_one_pixel_tolerance() {
        let mobile = make_vp(
            "mobile",
            390,
            844,
            390.9,
            vec![
                make_norm_node(
                    1,
                    None,
                    "body",
                    "body",
                    RectF64::new(0.0, 0.0, 390.0, 844.0),
                ),
                make_norm_node(
                    2,
                    Some(1),
                    "#banner",
                    "div",
                    RectF64::new(0.0, 0.0, 390.8, 120.0),
                ),
            ],
        );

        let outcome = evaluate(&[mobile], &TrenchConfig::default());
        assert_eq!(outcome.score, 1.0);
        assert!(outcome.faults.is_empty());
    }

    #[test]
    fn detects_left_negative_and_right_offscreen_elements_with_parent_deduplication() {
        let mobile = make_vp(
            "mobile",
            390,
            844,
            390.0,
            vec![
                make_norm_node(
                    1,
                    None,
                    "body",
                    "body",
                    RectF64::new(0.0, 0.0, 390.0, 844.0),
                ),
                make_norm_node(
                    2,
                    Some(1),
                    "#left-badge",
                    "div",
                    RectF64::new(-42.0, 80.0, 120.0, 36.0),
                ),
                make_norm_node(
                    3,
                    Some(1),
                    "div.toolbar",
                    "div",
                    RectF64::new(0.0, 140.0, 465.0, 48.0),
                ),
                make_norm_node(
                    4,
                    Some(3),
                    "#export-btn",
                    "button",
                    RectF64::new(345.0, 144.0, 120.0, 40.0),
                ),
            ],
        );

        let outcome = evaluate(&[mobile], &TrenchConfig::default());
        let offscreen_faults: Vec<&SpatialFault> = outcome
            .faults
            .iter()
            .filter(|f| f.metric == "offscreen_x_px")
            .collect();

        assert_eq!(offscreen_faults.len(), 2);
        let left_f = offscreen_faults
            .iter()
            .find(|f| f.targets == vec!["#left-badge".to_string()])
            .expect("left offscreen fault");
        assert!((left_f.actual - 42.0).abs() < 1e-6);

        let right_f = offscreen_faults
            .iter()
            .find(|f| f.targets == vec!["#export-btn".to_string()])
            .expect("right offscreen fault on inner button");
        assert!((right_f.actual - 75.0).abs() < 1e-6);
        assert_eq!(right_f.severity, Severity::Error);
    }

    #[test]
    fn exempts_items_inside_bounded_horizontal_scroll_container_from_offscreen() {
        let mut carousel = make_norm_node(
            2,
            Some(1),
            "div.carousel",
            "div",
            RectF64::new(0.0, 180.0, 390.0, 220.0),
        );
        carousel.style.overflow_x = OverflowMode::Auto;
        carousel.scroll_width = 880.0;

        let mobile = make_vp(
            "mobile",
            390,
            844,
            390.0,
            vec![
                make_norm_node(
                    1,
                    None,
                    "body",
                    "body",
                    RectF64::new(0.0, 0.0, 390.0, 844.0),
                ),
                carousel,
                make_norm_node(
                    3,
                    Some(2),
                    "#slide-1",
                    "div",
                    RectF64::new(16.0, 196.0, 280.0, 180.0),
                ),
                make_norm_node(
                    4,
                    Some(2),
                    "#slide-2",
                    "div",
                    RectF64::new(312.0, 196.0, 280.0, 180.0),
                ),
                make_norm_node(
                    5,
                    Some(2),
                    "#slide-3",
                    "div",
                    RectF64::new(608.0, 196.0, 280.0, 180.0),
                ),
            ],
        );

        let outcome = evaluate(&[mobile], &TrenchConfig::default());
        assert_eq!(outcome.score, 1.0);
        assert!(outcome.faults.is_empty());
    }

    #[test]
    fn detects_cross_viewport_cta_compressed_below_48px_on_mobile() {
        let mut d_cta = make_norm_node(
            2,
            Some(1),
            "#signup-cta",
            "button",
            RectF64::new(80.0, 200.0, 180.0, 44.0),
        );
        d_cta.text_content = "アカウント作成".to_string();

        let desktop = make_vp(
            "desktop",
            1280,
            800,
            1280.0,
            vec![
                make_norm_node(
                    1,
                    None,
                    "body",
                    "body",
                    RectF64::new(0.0, 0.0, 1280.0, 800.0),
                ),
                d_cta,
            ],
        );

        let mut m_cta = make_norm_node(
            2,
            Some(1),
            "#signup-cta",
            "button",
            RectF64::new(344.0, 120.0, 30.0, 44.0),
        );
        m_cta.text_content = "アカウント作成".to_string();

        let mobile = make_vp(
            "mobile",
            390,
            844,
            390.0,
            vec![
                make_norm_node(
                    1,
                    None,
                    "body",
                    "body",
                    RectF64::new(0.0, 0.0, 390.0, 844.0),
                ),
                m_cta,
            ],
        );

        let outcome = evaluate(&[desktop, mobile], &TrenchConfig::default());
        let collapse = outcome
            .faults
            .iter()
            .find(|f| f.metric == "cross_viewport_collapse")
            .expect("must detect cross_viewport_collapse");
        assert_eq!(collapse.viewport, "390x844");
        assert_eq!(collapse.targets, vec!["#signup-cta".to_string()]);
        assert!((collapse.actual - 30.0).abs() < 1e-6);
        assert_eq!(collapse.expected, 48.0);
        assert!(outcome.score < 0.85);
    }

    #[test]
    fn detects_cross_viewport_heading_dropout_and_cta_offscreen_push() {
        let mut d_h1 = make_norm_node(
            2,
            Some(1),
            "#main-heading",
            "h1",
            RectF64::new(60.0, 100.0, 540.0, 60.0),
        );
        d_h1.text_content = "Spatial Vector Verification".to_string();

        let mut d_cta = make_norm_node(
            3,
            Some(1),
            "#buy-now",
            "button",
            RectF64::new(60.0, 180.0, 160.0, 48.0),
        );
        d_cta.text_content = "今すぐ購入".to_string();

        let desktop = make_vp(
            "desktop",
            1280,
            800,
            1280.0,
            vec![
                make_norm_node(
                    1,
                    None,
                    "body",
                    "body",
                    RectF64::new(0.0, 0.0, 1280.0, 800.0),
                ),
                d_h1,
                d_cta,
            ],
        );

        let mut m_cta = make_norm_node(
            3,
            Some(1),
            "#buy-now",
            "button",
            RectF64::new(420.0, 180.0, 160.0, 48.0),
        );
        m_cta.text_content = "今すぐ購入".to_string();

        let mobile = make_vp(
            "mobile",
            390,
            844,
            580.0,
            vec![
                make_norm_node(
                    1,
                    None,
                    "body",
                    "body",
                    RectF64::new(0.0, 0.0, 390.0, 844.0),
                ),
                m_cta,
            ],
        );

        let outcome = evaluate(&[desktop, mobile], &TrenchConfig::default());
        let collapses: Vec<&SpatialFault> = outcome
            .faults
            .iter()
            .filter(|f| f.metric == "cross_viewport_collapse")
            .collect();

        assert_eq!(collapses.len(), 2);
        assert!(collapses
            .iter()
            .any(|f| f.targets == vec!["#main-heading".to_string()] && f.actual == 0.0));
        assert!(collapses
            .iter()
            .any(|f| f.targets == vec!["#buy-now".to_string()] && f.actual == 0.0));
        assert!(outcome.score <= 0.50);
    }

    #[test]
    fn detects_horizontal_and_vertical_reading_order_inversions_without_flex_wrap_false_positives()
    {
        let vp = make_vp(
            "mobile",
            390,
            844,
            390.0,
            vec![
                make_norm_node(
                    1,
                    None,
                    "body",
                    "body",
                    RectF64::new(0.0, 0.0, 390.0, 844.0),
                ),
                make_norm_node(
                    2,
                    Some(1),
                    "#row-rev",
                    "div",
                    RectF64::new(0.0, 40.0, 390.0, 60.0),
                ),
                make_norm_node(
                    3,
                    Some(2),
                    "#btn-first",
                    "button",
                    RectF64::new(210.0, 50.0, 150.0, 40.0),
                ),
                make_norm_node(
                    4,
                    Some(2),
                    "#btn-second",
                    "button",
                    RectF64::new(20.0, 50.0, 150.0, 40.0),
                ),
                make_norm_node(
                    5,
                    Some(1),
                    "#col-rev",
                    "div",
                    RectF64::new(0.0, 120.0, 390.0, 220.0),
                ),
                make_norm_node(
                    6,
                    Some(5),
                    "#step-1",
                    "div",
                    RectF64::new(16.0, 240.0, 358.0, 72.0),
                ),
                make_norm_node(
                    7,
                    Some(5),
                    "#step-2",
                    "div",
                    RectF64::new(16.0, 130.0, 358.0, 72.0),
                ),
                make_norm_node(
                    8,
                    Some(1),
                    "#wrapped-grid",
                    "div",
                    RectF64::new(0.0, 360.0, 390.0, 220.0),
                ),
                make_norm_node(
                    9,
                    Some(8),
                    "#grid-1",
                    "div",
                    RectF64::new(16.0, 370.0, 170.0, 80.0),
                ),
                make_norm_node(
                    10,
                    Some(8),
                    "#grid-2",
                    "div",
                    RectF64::new(204.0, 370.0, 170.0, 80.0),
                ),
                make_norm_node(
                    11,
                    Some(8),
                    "#grid-3",
                    "div",
                    RectF64::new(16.0, 466.0, 170.0, 80.0),
                ),
                make_norm_node(
                    12,
                    Some(8),
                    "#grid-4",
                    "div",
                    RectF64::new(204.0, 466.0, 170.0, 80.0),
                ),
            ],
        );

        let outcome = evaluate(&[vp], &TrenchConfig::default());
        let inversions: Vec<&SpatialFault> = outcome
            .faults
            .iter()
            .filter(|f| f.metric == "reading_order_inversion_px")
            .collect();

        assert_eq!(inversions.len(), 2, "unexpected inversions: {inversions:?}");

        let horiz = inversions
            .iter()
            .find(|f| f.targets == vec!["#btn-first".to_string(), "#btn-second".to_string()])
            .expect("horizontal inversion");
        assert!((horiz.actual - 190.0).abs() < 1e-6);
        assert_eq!(horiz.severity, Severity::Error);

        let vert = inversions
            .iter()
            .find(|f| f.targets == vec!["#step-1".to_string(), "#step-2".to_string()])
            .expect("vertical inversion");
        assert!((vert.actual - 110.0).abs() < 1e-6);
    }
}
