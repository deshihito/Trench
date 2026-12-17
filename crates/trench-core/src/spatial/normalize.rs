use std::collections::HashMap;

use crate::ir::{
    DomNodeSnapshot, NormalizedNode, NormalizedViewport, PositionMode, RectF64, Rgba,
    ViewportSnapshot,
};
use crate::spatial::selector::build_selector;

#[derive(Debug, Clone, Copy)]
struct NodeChainState {
    subtree_excluded: bool,
    node_clip: Option<RectF64>,
    child_clip: Option<RectF64>,
    effective_bg: Rgba,
}

fn is_non_rendered_tag(tag_lower: &str) -> bool {
    matches!(
        tag_lower,
        "head" | "meta" | "title" | "link" | "style" | "script" | "noscript" | "template"
    )
}

fn is_display_none(display: &str) -> bool {
    display.trim().eq_ignore_ascii_case("none")
}

fn is_visibility_hidden(visibility: &str) -> bool {
    let v = visibility.trim();
    v.eq_ignore_ascii_case("hidden") || v.eq_ignore_ascii_case("collapse")
}

fn has_positive_area(bounds: &RectF64) -> bool {
    bounds.width.is_finite()
        && bounds.height.is_finite()
        && bounds.width > 0.0
        && bounds.height > 0.0
}

fn is_self_visible(node: &DomNodeSnapshot) -> bool {
    !is_visibility_hidden(&node.style.visibility)
        && node.style.opacity.is_finite()
        && node.style.opacity > 0.01
        && has_positive_area(&node.bounds)
}

fn client_rect(node: &DomNodeSnapshot) -> RectF64 {
    let width =
        if node.client_width.is_finite() && (node.client_width > 0.0 || node.bounds.width <= 0.0) {
            node.client_width.max(0.0)
        } else {
            node.bounds.width.max(0.0)
        };
    let height = if node.client_height.is_finite()
        && (node.client_height > 0.0 || node.bounds.height <= 0.0)
    {
        node.client_height.max(0.0)
    } else {
        node.bounds.height.max(0.0)
    };
    RectF64::new(node.bounds.x, node.bounds.y, width, height)
}

fn intersect_clip_rects(a: RectF64, b: RectF64) -> RectF64 {
    if let Some(hit) = a.intersection(&b) {
        hit
    } else {
        RectF64::new(a.x.max(b.x), a.y.max(b.y), 0.0, 0.0)
    }
}

fn is_interactive_role(role: &str) -> bool {
    role.split_ascii_whitespace().any(|token| {
        matches!(
            token.to_ascii_lowercase().as_str(),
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
}

fn is_interactive_node(node: &DomNodeSnapshot, tag_lower: &str) -> bool {
    let by_tag = match tag_lower {
        "button" | "input" | "select" | "textarea" | "summary" => true,
        "a" => node
            .href
            .as_deref()
            .is_some_and(|href| !href.trim().is_empty()),
        _ => false,
    };
    if by_tag {
        return true;
    }
    node.role.as_deref().is_some_and(is_interactive_role)
}

fn compute_node_chain_state(
    node: &DomNodeSnapshot,
    tag_lower: &str,
    parent_excluded: bool,
    incoming_clip: Option<RectF64>,
    incoming_bg: Rgba,
) -> NodeChainState {
    let subtree_excluded =
        parent_excluded || is_non_rendered_tag(tag_lower) || is_display_none(&node.style.display);

    let node_clip = if node.style.position == PositionMode::Fixed {
        None
    } else {
        incoming_clip
    };

    let clips_descendants =
        node.style.overflow_x.clips_content() || node.style.overflow_y.clips_content();
    let child_clip = if clips_descendants {
        let own_clip = client_rect(node);
        Some(match node_clip {
            Some(active) => intersect_clip_rects(active, own_clip),
            None => own_clip,
        })
    } else {
        node_clip
    };

    let effective_bg =
        if !is_visibility_hidden(&node.style.visibility) && node.style.background_color.a > 0.0 {
            node.style.background_color.composite_over(&incoming_bg)
        } else {
            incoming_bg
        };

    NodeChainState {
        subtree_excluded,
        node_clip,
        child_clip,
        effective_bg,
    }
}

pub fn normalize_viewport(snap: &ViewportSnapshot) -> NormalizedViewport {
    let n_len = snap.nodes.len();
    let mut id_to_idx: HashMap<usize, usize> = HashMap::with_capacity(n_len);
    let mut tag_lowers: Vec<String> = Vec::with_capacity(n_len);
    for (idx, node) in snap.nodes.iter().enumerate() {
        id_to_idx.entry(node.node_id).or_insert(idx);
        tag_lowers.push(node.tag_name.trim().to_ascii_lowercase());
    }

    let mut states: Vec<Option<NodeChainState>> = vec![None; n_len];
    let mut visiting: Vec<bool> = vec![false; n_len];
    let mut chain_buf: Vec<usize> = Vec::new();
    let mut nodes: Vec<NormalizedNode> = Vec::with_capacity(n_len);

    for idx in 0..n_len {
        let state = if let Some(cached) = states[idx] {
            cached
        } else {
            chain_buf.clear();
            let mut cur = idx;
            let mut base_state: Option<NodeChainState> = None;

            loop {
                if let Some(cached) = states[cur] {
                    base_state = Some(cached);
                    break;
                }
                if visiting[cur] {
                    break;
                }
                visiting[cur] = true;
                chain_buf.push(cur);

                match snap.nodes[cur]
                    .parent_id
                    .and_then(|pid| id_to_idx.get(&pid).copied())
                {
                    Some(parent_idx) => cur = parent_idx,
                    None => break,
                }
            }

            let (mut parent_excluded, mut incoming_clip, mut incoming_bg) = match base_state {
                Some(st) => (st.subtree_excluded, st.child_clip, st.effective_bg),
                None => (false, None, Rgba::WHITE),
            };

            let mut last_state = NodeChainState {
                subtree_excluded: parent_excluded,
                node_clip: incoming_clip,
                child_clip: incoming_clip,
                effective_bg: incoming_bg,
            };

            for &anc_idx in chain_buf.iter().rev() {
                visiting[anc_idx] = false;
                let st = compute_node_chain_state(
                    &snap.nodes[anc_idx],
                    &tag_lowers[anc_idx],
                    parent_excluded,
                    incoming_clip,
                    incoming_bg,
                );
                states[anc_idx] = Some(st);
                parent_excluded = st.subtree_excluded;
                incoming_clip = st.child_clip;
                incoming_bg = st.effective_bg;
                last_state = st;
            }

            last_state
        };

        let n = &snap.nodes[idx];
        if state.subtree_excluded || !is_self_visible(n) {
            continue;
        }

        let tag_name = tag_lowers[idx].clone();
        let is_interactive = is_interactive_node(n, &tag_name);

        nodes.push(NormalizedNode {
            node_id: n.node_id,
            parent_id: n.parent_id,
            selector: build_selector(n, &snap.nodes),
            tag_name,
            role: n.role.clone(),
            is_interactive,
            text_content: n.text_content.clone(),
            bounds: n.bounds,
            clip_bounds: state.node_clip,
            scroll_width: n.scroll_width,
            scroll_height: n.scroll_height,
            client_width: n.client_width,
            client_height: n.client_height,
            paint_order: n.paint_order,
            effective_bg: state.effective_bg,
            style: n.style.clone(),
            text_boxes: n.text_boxes.clone(),
        });
    }

    NormalizedViewport {
        viewport: snap.viewport.clone(),
        doc_scroll_width: snap.doc_scroll_width,
        doc_scroll_height: snap.doc_scroll_height,
        nodes,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::ViewportSpec;
    use crate::ir::{ComputedStyleSubset, OverflowMode};

    fn make_node(
        node_id: usize,
        parent_id: Option<usize>,
        tag_name: &str,
        bounds: RectF64,
    ) -> DomNodeSnapshot {
        DomNodeSnapshot {
            node_id,
            parent_id,
            tag_name: tag_name.to_string(),
            id_attr: None,
            classes: Vec::new(),
            test_id: None,
            role: None,
            href: None,
            text_content: String::new(),
            bounds,
            scroll_width: bounds.width.max(0.0),
            scroll_height: bounds.height.max(0.0),
            client_width: bounds.width.max(0.0),
            client_height: bounds.height.max(0.0),
            paint_order: node_id,
            style: ComputedStyleSubset::default(),
            text_boxes: Vec::new(),
        }
    }

    fn make_snapshot(nodes: Vec<DomNodeSnapshot>) -> ViewportSnapshot {
        ViewportSnapshot {
            viewport: ViewportSpec::new("desktop", 1280, 800),
            doc_scroll_width: 1280.0,
            doc_scroll_height: 1600.0,
            nodes,
        }
    }

    #[test]
    fn excludes_display_none_parent_and_entire_descendant_subtree() {
        let root = make_node(1, None, "body", RectF64::new(0.0, 0.0, 1280.0, 800.0));

        let mut hidden_section =
            make_node(2, Some(1), "section", RectF64::new(0.0, 0.0, 600.0, 400.0));
        hidden_section.style.display = "NONE".to_string();

        let child_card = make_node(3, Some(2), "div", RectF64::new(20.0, 20.0, 300.0, 200.0));
        let mut fixed_grandchild =
            make_node(4, Some(3), "button", RectF64::new(40.0, 40.0, 120.0, 40.0));
        fixed_grandchild.style.position = PositionMode::Fixed;

        let visible_footer = make_node(
            5,
            Some(1),
            "footer",
            RectF64::new(0.0, 700.0, 1280.0, 100.0),
        );

        let norm = normalize_viewport(&make_snapshot(vec![
            root,
            hidden_section,
            child_card,
            fixed_grandchild,
            visible_footer,
        ]));

        let ids: Vec<usize> = norm.nodes.iter().map(|n| n.node_id).collect();
        assert_eq!(ids, vec![1, 5]);
    }

    #[test]
    fn excludes_all_non_rendering_tags_and_their_subtrees() {
        let html = make_node(1, None, "HTML", RectF64::new(0.0, 0.0, 1280.0, 800.0));
        let non_render_tags = [
            "head", "META", "title", "link", "style", "SCRIPT", "noscript", "Template",
        ];

        let mut nodes = vec![html];
        let mut next_id = 10;
        for tag in non_render_tags {
            let tag_id = next_id;
            next_id += 1;
            let child_id = next_id;
            next_id += 1;
            nodes.push(make_node(
                tag_id,
                Some(1),
                tag,
                RectF64::new(0.0, 0.0, 100.0, 50.0),
            ));
            nodes.push(make_node(
                child_id,
                Some(tag_id),
                "div",
                RectF64::new(10.0, 10.0, 80.0, 30.0),
            ));
        }

        let main = make_node(99, Some(1), "main", RectF64::new(0.0, 0.0, 1280.0, 800.0));
        nodes.push(main);

        let norm = normalize_viewport(&make_snapshot(nodes));
        let ids: Vec<usize> = norm.nodes.iter().map(|n| n.node_id).collect();
        assert_eq!(ids, vec![1, 99]);
        assert_eq!(norm.nodes[0].tag_name, "html");
    }

    #[test]
    fn excludes_visibility_opacity_and_zero_area_self_while_preserving_visible_children() {
        let body = make_node(1, None, "body", RectF64::new(0.0, 0.0, 1280.0, 800.0));

        let mut vis_hidden = make_node(2, Some(1), "div", RectF64::new(0.0, 0.0, 400.0, 200.0));
        vis_hidden.style.visibility = "hidden".to_string();
        let vis_override_child =
            make_node(3, Some(2), "span", RectF64::new(10.0, 10.0, 120.0, 24.0));

        let mut vis_collapse = make_node(4, Some(1), "tr", RectF64::new(0.0, 200.0, 400.0, 30.0));
        vis_collapse.style.visibility = "collapse".to_string();

        let mut low_opacity = make_node(5, Some(1), "div", RectF64::new(0.0, 240.0, 200.0, 40.0));
        low_opacity.style.opacity = 0.01;

        let mut above_threshold_opacity =
            make_node(6, Some(1), "div", RectF64::new(0.0, 290.0, 200.0, 40.0));
        above_threshold_opacity.style.opacity = 0.02;

        let zero_width = make_node(7, Some(1), "div", RectF64::new(0.0, 340.0, 0.0, 50.0));
        let zero_height = make_node(8, Some(1), "div", RectF64::new(0.0, 340.0, 100.0, 0.0));
        let visible_child_of_zero_height =
            make_node(9, Some(8), "p", RectF64::new(0.0, 340.0, 100.0, 20.0));

        let norm = normalize_viewport(&make_snapshot(vec![
            body,
            vis_hidden,
            vis_override_child,
            vis_collapse,
            low_opacity,
            above_threshold_opacity,
            zero_width,
            zero_height,
            visible_child_of_zero_height,
        ]));

        let ids: Vec<usize> = norm.nodes.iter().map(|n| n.node_id).collect();
        assert_eq!(ids, vec![1, 3, 6, 9]);
    }

    #[test]
    fn intersects_nested_overflow_clip_containers_using_client_rect() {
        let body = make_node(1, None, "body", RectF64::new(0.0, 0.0, 1280.0, 800.0));

        let mut outer = make_node(2, Some(1), "div", RectF64::new(100.0, 50.0, 500.0, 400.0));
        outer.style.overflow_x = OverflowMode::Hidden;
        outer.client_width = 485.0;
        outer.client_height = 400.0;

        let mut inner = make_node(3, Some(2), "div", RectF64::new(250.0, 150.0, 500.0, 400.0));
        inner.style.overflow_y = OverflowMode::Scroll;
        inner.client_width = 500.0;
        inner.client_height = 380.0;

        let leaf = make_node(4, Some(3), "p", RectF64::new(260.0, 160.0, 600.0, 80.0));

        let norm = normalize_viewport(&make_snapshot(vec![body, outer, inner, leaf]));
        assert_eq!(norm.nodes.len(), 4);

        assert_eq!(norm.nodes[1].clip_bounds, None);
        assert_eq!(
            norm.nodes[2].clip_bounds,
            Some(RectF64::new(100.0, 50.0, 485.0, 400.0))
        );
        assert_eq!(
            norm.nodes[3].clip_bounds,
            Some(RectF64::new(250.0, 150.0, 335.0, 300.0))
        );
    }

    #[test]
    fn disjoint_nested_overflow_clips_yield_zero_area_clip_rather_than_none() {
        let mut outer = make_node(1, None, "div", RectF64::new(0.0, 0.0, 100.0, 100.0));
        outer.style.overflow_x = OverflowMode::Clip;

        let mut disjoint_inner =
            make_node(2, Some(1), "div", RectF64::new(300.0, 300.0, 100.0, 100.0));
        disjoint_inner.style.overflow_y = OverflowMode::Auto;

        let leaf = make_node(3, Some(2), "span", RectF64::new(310.0, 310.0, 50.0, 20.0));

        let norm = normalize_viewport(&make_snapshot(vec![outer, disjoint_inner, leaf]));
        let leaf_clip = norm.nodes[2].clip_bounds.expect("must remain clipped");
        assert_eq!(leaf_clip.area(), 0.0);
        assert!(norm.nodes[2].bounds.intersection(&leaf_clip).is_none());
    }

    #[test]
    fn position_fixed_resets_ancestor_clip_and_propagates_new_fixed_subtree_clip() {
        let mut clipped_shell = make_node(1, None, "div", RectF64::new(0.0, 0.0, 200.0, 120.0));
        clipped_shell.style.overflow_x = OverflowMode::Hidden;
        clipped_shell.style.overflow_y = OverflowMode::Hidden;

        let mut fixed_modal = make_node(2, Some(1), "div", RectF64::new(100.0, 80.0, 600.0, 450.0));
        fixed_modal.style.position = PositionMode::Fixed;

        let modal_header = make_node(3, Some(2), "header", RectF64::new(100.0, 80.0, 600.0, 60.0));

        let mut modal_scroll_body =
            make_node(4, Some(2), "div", RectF64::new(100.0, 140.0, 600.0, 310.0));
        modal_scroll_body.style.overflow_y = OverflowMode::Auto;

        let modal_button = make_node(
            5,
            Some(4),
            "button",
            RectF64::new(120.0, 160.0, 140.0, 40.0),
        );

        let norm = normalize_viewport(&make_snapshot(vec![
            clipped_shell,
            fixed_modal,
            modal_header,
            modal_scroll_body,
            modal_button,
        ]));

        assert_eq!(norm.nodes.len(), 5);
        assert_eq!(norm.nodes[1].clip_bounds, None);
        assert_eq!(norm.nodes[2].clip_bounds, None);
        assert_eq!(norm.nodes[3].clip_bounds, None);
        assert_eq!(
            norm.nodes[4].clip_bounds,
            Some(RectF64::new(100.0, 140.0, 600.0, 310.0))
        );
    }

    #[test]
    fn composites_multilayer_translucent_backgrounds_from_white_root() {
        let mut body = make_node(1, None, "body", RectF64::new(0.0, 0.0, 1280.0, 800.0));
        body.style.background_color = Rgba {
            r: 0,
            g: 0,
            b: 0,
            a: 0.5,
        };

        let mut card = make_node(2, Some(1), "div", RectF64::new(40.0, 40.0, 400.0, 200.0));
        card.style.background_color = Rgba {
            r: 0,
            g: 100,
            b: 200,
            a: 0.5,
        };

        let text = make_node(3, Some(2), "p", RectF64::new(56.0, 56.0, 300.0, 24.0));

        let norm = normalize_viewport(&make_snapshot(vec![body, card, text]));
        assert_eq!(
            norm.nodes[0].effective_bg,
            Rgba {
                r: 128,
                g: 128,
                b: 128,
                a: 1.0
            }
        );
        let expected_card_bg = Rgba {
            r: 64,
            g: 114,
            b: 164,
            a: 1.0,
        };
        assert_eq!(norm.nodes[1].effective_bg, expected_card_bg);
        assert_eq!(norm.nodes[2].effective_bg, expected_card_bg);
    }

    #[test]
    fn identifies_interactive_elements_across_tags_href_and_aria_roles() {
        let rect = RectF64::new(0.0, 0.0, 100.0, 36.0);
        let mut nodes = Vec::new();
        let mut id = 1;

        for tag in ["button", "INPUT", "select", "textarea", "summary"] {
            nodes.push(make_node(id, None, tag, rect));
            id += 1;
        }

        let mut a_with_href = make_node(id, None, "a", rect);
        a_with_href.href = Some("/pricing".to_string());
        nodes.push(a_with_href);
        id += 1;

        let a_without_href = make_node(id, None, "a", rect);
        nodes.push(a_without_href);
        id += 1;

        let mut a_blank_href = make_node(id, None, "a", rect);
        a_blank_href.href = Some("   ".to_string());
        nodes.push(a_blank_href);
        id += 1;

        let interactive_roles = [
            "button", "link", "tab", "menuitem", "checkbox", "radio", "switch", "combobox",
            "slider",
        ];
        for role in interactive_roles {
            let mut div_role = make_node(id, None, "div", rect);
            div_role.role = Some(role.to_ascii_uppercase());
            nodes.push(div_role);
            id += 1;
        }

        let mut non_interactive_role = make_node(id, None, "div", rect);
        non_interactive_role.role = Some("region".to_string());
        nodes.push(non_interactive_role);

        let norm = normalize_viewport(&make_snapshot(nodes));
        assert_eq!(norm.nodes.len(), 5 + 3 + 9 + 1);

        for (i, item) in norm.nodes.iter().enumerate().take(6) {
            assert!(item.is_interactive, "expected index {i} interactive");
        }
        assert!(!norm.nodes[6].is_interactive);
        assert!(!norm.nodes[7].is_interactive);
        for (i, item) in norm.nodes.iter().enumerate().take(17).skip(8) {
            assert!(item.is_interactive, "expected role index {i} interactive");
        }
        assert!(!norm.nodes[17].is_interactive);
    }

    #[test]
    fn handles_unordered_nodes_and_malformed_parent_cycles_deterministically() {
        let child = make_node(2, Some(1), "span", RectF64::new(20.0, 20.0, 80.0, 20.0));
        let mut parent = make_node(1, None, "div", RectF64::new(10.0, 10.0, 100.0, 60.0));
        parent.style.overflow_x = OverflowMode::Hidden;
        parent.style.background_color = Rgba {
            r: 20,
            g: 40,
            b: 60,
            a: 1.0,
        };

        let cyc_a = make_node(10, Some(11), "div", RectF64::new(0.0, 100.0, 100.0, 40.0));
        let cyc_b = make_node(11, Some(10), "div", RectF64::new(0.0, 100.0, 100.0, 40.0));

        let norm = normalize_viewport(&make_snapshot(vec![child, parent, cyc_a, cyc_b]));
        assert_eq!(norm.nodes.len(), 4);
        assert_eq!(
            norm.nodes[0].clip_bounds,
            Some(RectF64::new(10.0, 10.0, 100.0, 60.0))
        );
        assert_eq!(
            norm.nodes[0].effective_bg,
            Rgba {
                r: 20,
                g: 40,
                b: 60,
                a: 1.0
            }
        );
    }

    #[test]
    fn normalizes_thousand_node_deep_dom_chain_accurately() {
        let mut nodes = Vec::with_capacity(1024);
        for id in 1..=1024 {
            let parent_id = if id == 1 { None } else { Some(id - 1) };
            nodes.push(make_node(
                id,
                parent_id,
                "div",
                RectF64::new(0.0, 0.0, 800.0, 600.0),
            ));
        }
        nodes[0].style.overflow_y = OverflowMode::Hidden;
        nodes[512].style.display = "none".to_string();

        let norm = normalize_viewport(&make_snapshot(nodes));
        // Nodes 1..=512 remain (512 nodes); 513 (`display: none`) and 514..=1024 are excluded.
        assert_eq!(norm.nodes.len(), 512);
        assert_eq!(
            norm.nodes[511].clip_bounds,
            Some(RectF64::new(0.0, 0.0, 800.0, 600.0))
        );
    }
}
