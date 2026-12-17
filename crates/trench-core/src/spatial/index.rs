use std::cmp::Ordering;
use std::collections::BinaryHeap;

use crate::ir::{NormalizedNode, RectF64};

/// Sort-Tile-Recursive (STR) 2D R-tree の最大ファンアウト。
pub const NODE_CAP: usize = 8;

#[derive(Debug, Clone, Copy, PartialEq)]
struct Aabb {
    min_x: f64,
    min_y: f64,
    max_x: f64,
    max_y: f64,
}

impl Aabb {
    fn from_rect(r: &RectF64) -> Self {
        let rx = r.right();
        let by = r.bottom();
        Self {
            min_x: r.x.min(rx),
            min_y: r.y.min(by),
            max_x: r.x.max(rx),
            max_y: r.y.max(by),
        }
    }

    fn union(&self, other: &Self) -> Self {
        Self {
            min_x: self.min_x.min(other.min_x),
            min_y: self.min_y.min(other.min_y),
            max_x: self.max_x.max(other.max_x),
            max_y: self.max_y.max(other.max_y),
        }
    }

    fn center_x(&self) -> f64 {
        self.min_x + (self.max_x - self.min_x) * 0.5
    }

    fn center_y(&self) -> f64 {
        self.min_y + (self.max_y - self.min_y) * 0.5
    }

    fn intersects_strict(&self, min_x: f64, min_y: f64, max_x: f64, max_y: f64) -> bool {
        self.max_x > min_x && max_x > self.min_x && self.max_y > min_y && max_y > self.min_y
    }

    fn overlaps_band_y(&self, y_min: f64, y_max: f64) -> bool {
        self.max_y >= y_min && self.min_y <= y_max
    }

    fn overlaps_band_x(&self, x_min: f64, x_max: f64) -> bool {
        self.max_x >= x_min && self.min_x <= x_max
    }

    fn distance_to_point(&self, x: f64, y: f64) -> f64 {
        let dx = if x < self.min_x {
            self.min_x - x
        } else if x > self.max_x {
            x - self.max_x
        } else {
            0.0
        };
        let dy = if y < self.min_y {
            self.min_y - y
        } else if y > self.max_y {
            y - self.max_y
        } else {
            0.0
        };
        (dx * dx + dy * dy).sqrt()
    }
}

#[derive(Debug, Clone, Copy)]
struct LeafEntry {
    index: usize,
    aabb: Aabb,
}

#[derive(Debug, Clone, Copy)]
enum NodeKind {
    Leaf { start: usize, end: usize },
    Branch { start: usize, end: usize },
}

#[derive(Debug, Clone, Copy)]
struct RTreeNode {
    mbr: Aabb,
    kind: NodeKind,
}

#[derive(Debug, Clone, Copy)]
struct NearestCandidate {
    dist: f64,
    index: usize,
}

impl PartialEq for NearestCandidate {
    fn eq(&self, other: &Self) -> bool {
        self.dist.total_cmp(&other.dist) == Ordering::Equal && self.index == other.index
    }
}

impl Eq for NearestCandidate {}

impl PartialOrd for NearestCandidate {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for NearestCandidate {
    fn cmp(&self, other: &Self) -> Ordering {
        self.dist
            .total_cmp(&other.dist)
            .then_with(|| self.index.cmp(&other.index))
    }
}

#[derive(Debug, Clone, Copy)]
struct BranchQueueEntry {
    dist: f64,
    node_idx: usize,
}

impl PartialEq for BranchQueueEntry {
    fn eq(&self, other: &Self) -> bool {
        self.dist.total_cmp(&other.dist) == Ordering::Equal && self.node_idx == other.node_idx
    }
}

impl Eq for BranchQueueEntry {}

impl PartialOrd for BranchQueueEntry {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for BranchQueueEntry {
    fn cmp(&self, other: &Self) -> Ordering {
        other
            .dist
            .total_cmp(&self.dist)
            .then_with(|| other.node_idx.cmp(&self.node_idx))
    }
}

fn ceil_sqrt(n: usize) -> usize {
    if n <= 1 {
        return n;
    }
    let mut s = (n as f64).sqrt().ceil() as usize;
    while s.saturating_mul(s) < n {
        s += 1;
    }
    while s > 1 && (s - 1).saturating_mul(s - 1) >= n {
        s -= 1;
    }
    s
}

fn str_sort<T>(items: &mut [T], key: impl Fn(&T) -> (f64, f64, usize)) {
    if items.len() <= 1 {
        return;
    }
    let num_groups = items.len().div_ceil(NODE_CAP);
    let num_slices = ceil_sqrt(num_groups);
    let slice_cap = num_slices * NODE_CAP;

    items.sort_by(|a, b| {
        let (ax, ay, ai) = key(a);
        let (bx, by, bi) = key(b);
        ax.total_cmp(&bx)
            .then_with(|| ay.total_cmp(&by))
            .then_with(|| ai.cmp(&bi))
    });

    for slice in items.chunks_mut(slice_cap) {
        slice.sort_by(|a, b| {
            let (ax, ay, ai) = key(a);
            let (bx, by, bi) = key(b);
            ay.total_cmp(&by)
                .then_with(|| ax.total_cmp(&bx))
                .then_with(|| ai.cmp(&bi))
        });
    }
}

/// Sort-Tile-Recursive (STR) バルクロード方式による 2D R-tree 空間インデックス。
#[derive(Debug, Clone)]
pub struct SpatialIndex {
    bounds: Vec<RectF64>,
    leaf_entries: Vec<LeafEntry>,
    nodes: Vec<RTreeNode>,
    root: Option<usize>,
}

impl SpatialIndex {
    pub fn build(nodes: &[NormalizedNode]) -> Self {
        let rects: Vec<RectF64> = nodes.iter().map(|n| n.bounds).collect();
        Self::build_from_rects(&rects)
    }

    pub fn build_from_rects(rects: &[RectF64]) -> Self {
        if rects.is_empty() {
            return Self {
                bounds: Vec::new(),
                leaf_entries: Vec::new(),
                nodes: Vec::new(),
                root: None,
            };
        }

        let bounds = rects.to_vec();
        let mut leaf_entries: Vec<LeafEntry> = bounds
            .iter()
            .enumerate()
            .map(|(index, rect)| LeafEntry {
                index,
                aabb: Aabb::from_rect(rect),
            })
            .collect();

        str_sort(&mut leaf_entries, |e| {
            (e.aabb.center_x(), e.aabb.center_y(), e.index)
        });

        let mut current_level: Vec<RTreeNode> = leaf_entries
            .chunks(NODE_CAP)
            .enumerate()
            .map(|(chunk_idx, chunk)| {
                let start = chunk_idx * NODE_CAP;
                let end = start + chunk.len();
                let mbr = chunk[1..]
                    .iter()
                    .fold(chunk[0].aabb, |acc, item| acc.union(&item.aabb));
                RTreeNode {
                    mbr,
                    kind: NodeKind::Leaf { start, end },
                }
            })
            .collect();

        let mut arena: Vec<RTreeNode> = Vec::with_capacity(current_level.len() * 2);

        while current_level.len() > 1 {
            let mut tagged: Vec<(usize, RTreeNode)> =
                current_level.into_iter().enumerate().collect();
            str_sort(&mut tagged, |(seq, node)| {
                (node.mbr.center_x(), node.mbr.center_y(), *seq)
            });

            let base = arena.len();
            for (_, node) in &tagged {
                arena.push(*node);
            }

            current_level = arena[base..]
                .chunks(NODE_CAP)
                .enumerate()
                .map(|(chunk_idx, chunk)| {
                    let start = base + chunk_idx * NODE_CAP;
                    let end = start + chunk.len();
                    let mbr = chunk[1..]
                        .iter()
                        .fold(chunk[0].mbr, |acc, child| acc.union(&child.mbr));
                    RTreeNode {
                        mbr,
                        kind: NodeKind::Branch { start, end },
                    }
                })
                .collect();
        }

        let root_idx = arena.len();
        arena.push(current_level[0]);

        Self {
            bounds,
            leaf_entries,
            nodes: arena,
            root: Some(root_idx),
        }
    }

    pub fn len(&self) -> usize {
        self.bounds.len()
    }

    pub fn is_empty(&self) -> bool {
        self.bounds.is_empty()
    }

    pub fn query_intersecting(&self, rect: &RectF64) -> Vec<usize> {
        let Some(root_idx) = self.root else {
            return Vec::new();
        };
        let rx2 = rect.right();
        let ry2 = rect.bottom();
        if rx2 <= rect.x || ry2 <= rect.y {
            return Vec::new();
        }

        let mut out = Vec::new();
        self.search_intersecting(root_idx, rect, rx2, ry2, &mut out);
        out.sort_unstable();
        out
    }

    pub fn query_band_y(&self, y_min: f64, y_max: f64) -> Vec<usize> {
        let Some(root_idx) = self.root else {
            return Vec::new();
        };
        let mut out = Vec::new();
        self.search_band_y(root_idx, y_min, y_max, &mut out);
        out.sort_unstable();
        out
    }

    pub fn query_band_x(&self, x_min: f64, x_max: f64) -> Vec<usize> {
        let Some(root_idx) = self.root else {
            return Vec::new();
        };
        let mut out = Vec::new();
        self.search_band_x(root_idx, x_min, x_max, &mut out);
        out.sort_unstable();
        out
    }

    pub fn nearest_k(&self, x: f64, y: f64, k: usize) -> Vec<usize> {
        if k == 0 {
            return Vec::new();
        }
        let Some(root_idx) = self.root else {
            return Vec::new();
        };

        let target_k = k.min(self.bounds.len());
        let mut best: BinaryHeap<NearestCandidate> = BinaryHeap::with_capacity(target_k);
        let mut queue: BinaryHeap<BranchQueueEntry> = BinaryHeap::new();
        queue.push(BranchQueueEntry {
            dist: self.nodes[root_idx].mbr.distance_to_point(x, y),
            node_idx: root_idx,
        });

        while let Some(current) = queue.pop() {
            if best.len() == target_k
                && best
                    .peek()
                    .is_some_and(|worst| current.dist.total_cmp(&worst.dist) == Ordering::Greater)
            {
                break;
            }

            let node = &self.nodes[current.node_idx];
            match node.kind {
                NodeKind::Leaf { start, end } => {
                    for entry in &self.leaf_entries[start..end] {
                        let cand = NearestCandidate {
                            dist: entry.aabb.distance_to_point(x, y),
                            index: entry.index,
                        };
                        if best.len() < target_k {
                            best.push(cand);
                        } else if best.peek().is_some_and(|worst| cand < *worst) {
                            best.pop();
                            best.push(cand);
                        }
                    }
                }
                NodeKind::Branch { start, end } => {
                    for (offset, child_node) in self.nodes[start..end].iter().enumerate() {
                        let child_idx = start + offset;
                        let child_dist = child_node.mbr.distance_to_point(x, y);
                        let dominated = best.len() == target_k
                            && best.peek().is_some_and(|worst| {
                                child_dist.total_cmp(&worst.dist) == Ordering::Greater
                            });
                        if !dominated {
                            queue.push(BranchQueueEntry {
                                dist: child_dist,
                                node_idx: child_idx,
                            });
                        }
                    }
                }
            }
        }

        best.into_sorted_vec()
            .into_iter()
            .map(|c| c.index)
            .collect()
    }

    fn search_intersecting(
        &self,
        node_idx: usize,
        rect: &RectF64,
        rx2: f64,
        ry2: f64,
        out: &mut Vec<usize>,
    ) {
        let node = &self.nodes[node_idx];
        if !node.mbr.intersects_strict(rect.x, rect.y, rx2, ry2) {
            return;
        }
        match node.kind {
            NodeKind::Leaf { start, end } => {
                for entry in &self.leaf_entries[start..end] {
                    if self.bounds[entry.index].intersection(rect).is_some() {
                        out.push(entry.index);
                    }
                }
            }
            NodeKind::Branch { start, end } => {
                for child_idx in start..end {
                    self.search_intersecting(child_idx, rect, rx2, ry2, out);
                }
            }
        }
    }

    fn search_band_y(&self, node_idx: usize, y_min: f64, y_max: f64, out: &mut Vec<usize>) {
        let node = &self.nodes[node_idx];
        if !node.mbr.overlaps_band_y(y_min, y_max) {
            return;
        }
        match node.kind {
            NodeKind::Leaf { start, end } => {
                for entry in &self.leaf_entries[start..end] {
                    let b = &self.bounds[entry.index];
                    if b.bottom() >= y_min && b.y <= y_max {
                        out.push(entry.index);
                    }
                }
            }
            NodeKind::Branch { start, end } => {
                for child_idx in start..end {
                    self.search_band_y(child_idx, y_min, y_max, out);
                }
            }
        }
    }

    fn search_band_x(&self, node_idx: usize, x_min: f64, x_max: f64, out: &mut Vec<usize>) {
        let node = &self.nodes[node_idx];
        if !node.mbr.overlaps_band_x(x_min, x_max) {
            return;
        }
        match node.kind {
            NodeKind::Leaf { start, end } => {
                for entry in &self.leaf_entries[start..end] {
                    let b = &self.bounds[entry.index];
                    if b.right() >= x_min && b.x <= x_max {
                        out.push(entry.index);
                    }
                }
            }
            NodeKind::Branch { start, end } => {
                for child_idx in start..end {
                    self.search_band_x(child_idx, x_min, x_max, out);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::{ComputedStyleSubset, Rgba};

    fn make_normalized_node(node_id: usize, bounds: RectF64) -> NormalizedNode {
        NormalizedNode {
            node_id,
            parent_id: None,
            selector: format!("#node-{node_id}"),
            tag_name: "div".to_string(),
            role: None,
            is_interactive: false,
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

    fn synthetic_ui_grid(count: usize) -> Vec<RectF64> {
        let cols = 30usize;
        let mut rects = Vec::with_capacity(count);
        for i in 0..count {
            let col = i % cols;
            let row = i / cols;
            let jitter_x = ((i * 17 + 5) % 11) as f64 - 5.0;
            let jitter_y = ((i * 31 + 3) % 9) as f64 - 4.0;
            let x = 16.0 + col as f64 * 42.0 + jitter_x;
            let y = 24.0 + row as f64 * 56.0 + jitter_y;
            let w = match i % 7 {
                0 => 120.0,
                3 => 68.0,
                _ => 34.0,
            };
            let h = match i % 5 {
                0 => 84.0,
                2 => 20.0,
                _ => 40.0,
            };
            rects.push(RectF64::new(x, y, w, h));
        }
        rects
    }

    fn brute_force_intersecting(rects: &[RectF64], query: &RectF64) -> Vec<usize> {
        rects
            .iter()
            .enumerate()
            .filter_map(|(i, r)| r.intersection(query).map(|_| i))
            .collect()
    }

    fn brute_force_band_y(rects: &[RectF64], y_min: f64, y_max: f64) -> Vec<usize> {
        rects
            .iter()
            .enumerate()
            .filter_map(|(i, r)| {
                if r.bottom() >= y_min && r.y <= y_max {
                    Some(i)
                } else {
                    None
                }
            })
            .collect()
    }

    fn brute_force_band_x(rects: &[RectF64], x_min: f64, x_max: f64) -> Vec<usize> {
        rects
            .iter()
            .enumerate()
            .filter_map(|(i, r)| {
                if r.right() >= x_min && r.x <= x_max {
                    Some(i)
                } else {
                    None
                }
            })
            .collect()
    }

    fn brute_force_nearest_k(rects: &[RectF64], x: f64, y: f64, k: usize) -> Vec<usize> {
        if k == 0 || rects.is_empty() {
            return Vec::new();
        }
        let mut items: Vec<(f64, usize)> = rects
            .iter()
            .enumerate()
            .map(|(i, r)| (Aabb::from_rect(r).distance_to_point(x, y), i))
            .collect();
        items.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        items.into_iter().take(k).map(|(_, i)| i).collect()
    }

    fn verify_node_invariants(index: &SpatialIndex, node_idx: usize, seen: &mut Vec<usize>) {
        let node = &index.nodes[node_idx];
        match node.kind {
            NodeKind::Leaf { start, end } => {
                let len = end - start;
                assert!((1..=NODE_CAP).contains(&len));
                for entry in &index.leaf_entries[start..end] {
                    assert!(entry.aabb.min_x >= node.mbr.min_x);
                    assert!(entry.aabb.min_y >= node.mbr.min_y);
                    assert!(entry.aabb.max_x <= node.mbr.max_x);
                    assert!(entry.aabb.max_y <= node.mbr.max_y);
                    seen.push(entry.index);
                }
            }
            NodeKind::Branch { start, end } => {
                let len = end - start;
                assert!((1..=NODE_CAP).contains(&len));
                for (offset, child) in index.nodes[start..end].iter().enumerate() {
                    assert!(child.mbr.min_x >= node.mbr.min_x);
                    assert!(child.mbr.min_y >= node.mbr.min_y);
                    assert!(child.mbr.max_x <= node.mbr.max_x);
                    assert!(child.mbr.max_y <= node.mbr.max_y);
                    verify_node_invariants(index, start + offset, seen);
                }
            }
        }
    }

    #[test]
    fn empty_index_returns_empty_for_all_queries() {
        let idx = SpatialIndex::build(&[]);
        assert_eq!(idx.len(), 0);
        assert!(idx.is_empty());
        assert!(idx
            .query_intersecting(&RectF64::new(0.0, 0.0, 100.0, 100.0))
            .is_empty());
        assert!(idx.query_band_y(0.0, 100.0).is_empty());
        assert!(idx.query_band_x(0.0, 100.0).is_empty());
        assert!(idx.nearest_k(50.0, 50.0, 5).is_empty());

        let idx_rects = SpatialIndex::build_from_rects(&[]);
        assert_eq!(idx_rects.len(), 0);
        assert!(idx_rects.is_empty());
    }

    #[test]
    fn single_element_queries_and_metadata() {
        let rect = RectF64::new(100.0, 200.0, 80.0, 40.0);
        let idx = SpatialIndex::build(&[make_normalized_node(1, rect)]);

        assert_eq!(idx.len(), 1);
        assert!(!idx.is_empty());
        assert_eq!(
            idx.query_intersecting(&RectF64::new(120.0, 210.0, 10.0, 10.0)),
            vec![0]
        );
        assert!(idx
            .query_intersecting(&RectF64::new(0.0, 0.0, 50.0, 50.0))
            .is_empty());
        assert_eq!(idx.query_band_x(180.0, 220.0), vec![0]);
        assert!(idx.query_band_x(180.1, 220.0).is_empty());
        assert_eq!(idx.query_band_y(150.0, 200.0), vec![0]);
        assert!(idx.query_band_y(150.0, 199.9).is_empty());
        assert!(idx.nearest_k(140.0, 220.0, 0).is_empty());
        assert_eq!(idx.nearest_k(140.0, 220.0, 1), vec![0]);
        assert_eq!(idx.nearest_k(500.0, 500.0, 5), vec![0]);
    }

    #[test]
    fn touching_edges_and_zero_area_queries() {
        let rects = vec![
            RectF64::new(0.0, 0.0, 50.0, 50.0),
            RectF64::new(50.0, 0.0, 50.0, 50.0),
            RectF64::new(0.0, 50.0, 50.0, 50.0),
        ];
        let idx = SpatialIndex::build_from_rects(&rects);

        assert_eq!(
            idx.query_intersecting(&RectF64::new(0.0, 0.0, 50.0, 50.0)),
            vec![0]
        );
        assert_eq!(
            idx.query_intersecting(&RectF64::new(49.5, 49.5, 1.0, 1.0)),
            vec![0, 1, 2]
        );
        assert!(idx
            .query_intersecting(&RectF64::new(10.0, 10.0, 0.0, 20.0))
            .is_empty());
        assert!(idx
            .query_intersecting(&RectF64::new(10.0, 10.0, 20.0, 0.0))
            .is_empty());
    }

    #[test]
    fn overlapping_and_duplicate_rectangles_return_sorted_indices() {
        let mut rects = Vec::new();
        for i in 0..25 {
            let inset = (i % 4) as f64 * 2.0;
            rects.push(RectF64::new(
                100.0 + inset,
                100.0 + inset,
                200.0 - inset * 2.0,
                150.0 - inset * 2.0,
            ));
        }
        let idx = SpatialIndex::build_from_rects(&rects);
        let probe = RectF64::new(150.0, 150.0, 20.0, 20.0);
        let expected: Vec<usize> = (0..25).collect();
        assert_eq!(idx.query_intersecting(&probe), expected);
        assert_eq!(idx.nearest_k(160.0, 160.0, 10), (0..10).collect::<Vec<_>>());
    }

    #[test]
    fn build_from_normalized_nodes_matches_build_from_rects() {
        let rects = synthetic_ui_grid(48);
        let nodes: Vec<NormalizedNode> = rects
            .iter()
            .enumerate()
            .map(|(i, &r)| make_normalized_node(i, r))
            .collect();

        let from_nodes = SpatialIndex::build(&nodes);
        let from_rects = SpatialIndex::build_from_rects(&rects);

        assert_eq!(from_nodes.len(), from_rects.len());
        let q = RectF64::new(120.0, 80.0, 260.0, 180.0);
        assert_eq!(
            from_nodes.query_intersecting(&q),
            from_rects.query_intersecting(&q)
        );
        assert_eq!(
            from_nodes.query_band_x(200.0, 450.0),
            from_rects.query_band_x(200.0, 450.0)
        );
        assert_eq!(
            from_nodes.query_band_y(100.0, 300.0),
            from_rects.query_band_y(100.0, 300.0)
        );
        assert_eq!(
            from_nodes.nearest_k(320.0, 240.0, 7),
            from_rects.nearest_k(320.0, 240.0, 7)
        );
    }

    #[test]
    fn synthetic_1200_node_ui_grid_matches_brute_force_intersecting() {
        let rects = synthetic_ui_grid(1_200);
        let idx = SpatialIndex::build_from_rects(&rects);
        assert_eq!(idx.len(), 1_200);

        for q_idx in 0..200 {
            let x = -40.0 + ((q_idx * 73) % 1_400) as f64;
            let y = -40.0 + ((q_idx * 137) % 2_400) as f64;
            let w = 4.0 + ((q_idx * 53) % 420) as f64;
            let h = 4.0 + ((q_idx * 89) % 360) as f64;
            let query = RectF64::new(x, y, w, h);

            let actual = idx.query_intersecting(&query);
            let expected = brute_force_intersecting(&rects, &query);
            assert_eq!(actual, expected, "mismatch on query #{q_idx}: {query:?}");
        }
    }

    #[test]
    fn synthetic_1200_node_ui_grid_matches_brute_force_bands() {
        let rects = synthetic_ui_grid(1_200);
        let idx = SpatialIndex::build_from_rects(&rects);

        for i in 0..120 {
            let y_min = -50.0 + (i as f64 * 21.5);
            let y_max = y_min + ((i * 19) % 180) as f64;
            assert_eq!(
                idx.query_band_y(y_min, y_max),
                brute_force_band_y(&rects, y_min, y_max),
                "band_y mismatch at i={i}"
            );

            let x_min = -30.0 + (i as f64 * 12.25);
            let x_max = x_min + ((i * 23) % 240) as f64;
            assert_eq!(
                idx.query_band_x(x_min, x_max),
                brute_force_band_x(&rects, x_min, x_max),
                "band_x mismatch at i={i}"
            );
        }
    }

    #[test]
    fn nearest_k_euclidean_corner_and_interior_accuracy() {
        let rects = vec![
            RectF64::new(3.0, 4.0, 10.0, 10.0),
            RectF64::new(4.5, -2.0, 5.0, 4.0),
            RectF64::new(-5.0, -5.0, 10.0, 10.0),
            RectF64::new(-1.0, 5.2, 2.0, 5.0),
            RectF64::new(-1.0, -1.0, 2.0, 2.0),
        ];
        let idx = SpatialIndex::build_from_rects(&rects);

        assert_eq!(idx.nearest_k(0.0, 0.0, 1), vec![2]);
        assert_eq!(idx.nearest_k(0.0, 0.0, 2), vec![2, 4]);
        assert_eq!(idx.nearest_k(0.0, 0.0, 3), vec![2, 4, 1]);
        assert_eq!(idx.nearest_k(0.0, 0.0, 4), vec![2, 4, 1, 0]);
        assert_eq!(idx.nearest_k(0.0, 0.0, 5), vec![2, 4, 1, 0, 3]);
    }

    #[test]
    fn nearest_k_matches_brute_force_on_1200_node_ui_grid() {
        let rects = synthetic_ui_grid(1_200);
        let idx = SpatialIndex::build_from_rects(&rects);

        for p in 0..80 {
            let x = -100.0 + ((p * 97) % 1_550) as f64 * 0.95;
            let y = -100.0 + ((p * 163) % 2_600) as f64 * 0.95;
            for &k in &[0usize, 1, 3, 8, 25] {
                let actual = idx.nearest_k(x, y, k);
                let expected = brute_force_nearest_k(&rects, x, y, k);
                assert_eq!(
                    actual, expected,
                    "nearest_k mismatch at p={p} ({x}, {y}), k={k}"
                );
            }
        }
    }

    #[test]
    fn nearest_k_handles_k_exceeding_index_length() {
        let rects = synthetic_ui_grid(19);
        let idx = SpatialIndex::build_from_rects(&rects);

        let expected = brute_force_nearest_k(&rects, 250.0, 180.0, 19);
        assert_eq!(idx.nearest_k(250.0, 180.0, 19), expected);
        assert_eq!(idx.nearest_k(250.0, 180.0, 100), expected);
        assert_eq!(idx.nearest_k(250.0, 180.0, usize::MAX), expected);
    }

    #[test]
    fn str_tree_structure_invariants_hold_across_boundary_sizes() {
        for &n in &[1usize, 7, 8, 9, 16, 17, 64, 65, 256, 1_200] {
            let rects = synthetic_ui_grid(n);
            let idx = SpatialIndex::build_from_rects(&rects);
            assert_eq!(idx.len(), n);

            let root_idx = idx.root.expect("non-empty index must have root");
            let mut seen = Vec::new();
            verify_node_invariants(&idx, root_idx, &mut seen);
            seen.sort_unstable();
            let expected: Vec<usize> = (0..n).collect();
            assert_eq!(
                seen, expected,
                "all leaf indices must appear once for n={n}"
            );
        }
    }

    #[test]
    fn thousand_node_all_element_intersection_sweep_matches_brute_force() {
        let rects = synthetic_ui_grid(1_000);
        let idx = SpatialIndex::build_from_rects(&rects);

        for (i, rect) in rects.iter().enumerate() {
            let hits = idx.query_intersecting(rect);
            assert!(hits.contains(&i), "rect {i} must intersect itself");
            assert_eq!(hits, brute_force_intersecting(&rects, rect));
        }
    }
}
