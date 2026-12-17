use crate::ir::{NormalizedNode, RectF64};

pub struct SpatialIndex {
    bounds: Vec<RectF64>,
}

impl SpatialIndex {
    pub fn build(nodes: &[NormalizedNode]) -> Self {
        Self {
            bounds: nodes.iter().map(|n| n.bounds).collect(),
        }
    }

    pub fn query_intersecting(&self, rect: &RectF64) -> Vec<usize> {
        self.bounds
            .iter()
            .enumerate()
            .filter_map(|(i, b)| b.intersection(rect).map(|_| i))
            .collect()
    }

    pub fn query_band_y(&self, y_min: f64, y_max: f64) -> Vec<usize> {
        self.bounds
            .iter()
            .enumerate()
            .filter_map(|(i, b)| {
                if b.bottom() >= y_min && b.y <= y_max {
                    Some(i)
                } else {
                    None
                }
            })
            .collect()
    }

    pub fn query_band_x(&self, x_min: f64, x_max: f64) -> Vec<usize> {
        self.bounds
            .iter()
            .enumerate()
            .filter_map(|(i, b)| {
                if b.right() >= x_min && b.x <= x_max {
                    Some(i)
                } else {
                    None
                }
            })
            .collect()
    }
}
