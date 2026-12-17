use crate::ir::DomNodeSnapshot;

pub fn build_selector(node: &DomNodeSnapshot, _all_nodes: &[DomNodeSnapshot]) -> String {
    if let Some(tid) = &node.test_id {
        return format!("[data-testid=\"{tid}\"]");
    }
    if let Some(id) = &node.id_attr {
        return format!("#{id}");
    }
    node.tag_name.to_ascii_lowercase()
}
