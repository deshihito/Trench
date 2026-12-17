use crate::ir::{NormalizedNode, NormalizedViewport, Rgba, ViewportSnapshot};
use crate::spatial::selector::build_selector;

pub fn normalize_viewport(snap: &ViewportSnapshot) -> NormalizedViewport {
    let nodes = snap
        .nodes
        .iter()
        .filter(|n| n.bounds.width > 0.0 && n.bounds.height > 0.0 && n.style.opacity > 0.01)
        .map(|n| NormalizedNode {
            node_id: n.node_id,
            parent_id: n.parent_id,
            selector: build_selector(n, &snap.nodes),
            tag_name: n.tag_name.to_ascii_lowercase(),
            role: n.role.clone(),
            is_interactive: matches!(
                n.tag_name.to_ascii_lowercase().as_str(),
                "button" | "a" | "input" | "select" | "textarea"
            ),
            text_content: n.text_content.clone(),
            bounds: n.bounds,
            clip_bounds: None,
            scroll_width: n.scroll_width,
            scroll_height: n.scroll_height,
            client_width: n.client_width,
            client_height: n.client_height,
            paint_order: n.paint_order,
            effective_bg: if n.style.background_color.a > 0.0 {
                n.style.background_color.composite_over(&Rgba::WHITE)
            } else {
                Rgba::WHITE
            },
            style: n.style.clone(),
            text_boxes: n.text_boxes.clone(),
        })
        .collect();
    NormalizedViewport {
        viewport: snap.viewport.clone(),
        doc_scroll_width: snap.doc_scroll_width,
        doc_scroll_height: snap.doc_scroll_height,
        nodes,
    }
}
