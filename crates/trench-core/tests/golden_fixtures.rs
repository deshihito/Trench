use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use trench_core::config::{TrenchConfig, ViewportSpec};
use trench_core::evaluate_snapshots;
use trench_core::ir::{
    ComputedStyleSubset, DimensionKey, DomNodeSnapshot, EvaluationReport, OverflowMode,
    PositionMode, RectF64, Rgba, Severity, SpatialFault, TextBoxRect, TrenchVector,
    ViewportSnapshot,
};
use trench_core::json::JsonValue;
use trench_core::metrics::aggregate::diff_reports;
use trench_core::spatial::normalize::normalize_viewport;

const FIXTURE_STEMS: [&str; 7] = [
    "01_collision_overflow",
    "02_near_miss_alignment",
    "03_erratic_rhythm",
    "04_flat_hierarchy",
    "05_lopsided_density",
    "06_low_contrast_tiny_targets",
    "07_mobile_nav_overflow",
];

fn fixtures_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures")
}

fn fixture_path(variant: &str, stem: &str) -> PathBuf {
    fixtures_root().join(variant).join(format!("{stem}.html"))
}

fn extract_test_ids(html: &str) -> BTreeSet<String> {
    let marker = "data-testid=\"";
    let mut out = BTreeSet::new();
    let mut rest = html;
    while let Some(idx) = rest.find(marker) {
        let after = &rest[idx + marker.len()..];
        if let Some(end) = after.find('"') {
            let tid = &after[..end];
            if !tid.is_empty() {
                out.insert(tid.to_string());
            }
            rest = &after[end + 1..];
        } else {
            break;
        }
    }
    out
}

#[derive(Clone)]
struct NodeBuilder {
    node: DomNodeSnapshot,
}

impl NodeBuilder {
    fn new(node_id: usize, tag: &str, bounds: RectF64) -> Self {
        Self {
            node: DomNodeSnapshot {
                node_id,
                parent_id: Some(1),
                tag_name: tag.to_string(),
                id_attr: None,
                classes: Vec::new(),
                test_id: Some(format!("node-{node_id}")),
                role: None,
                href: None,
                text_content: String::new(),
                bounds,
                scroll_width: bounds.width,
                scroll_height: bounds.height,
                client_width: bounds.width,
                client_height: bounds.height,
                paint_order: node_id,
                style: ComputedStyleSubset::default(),
                text_boxes: Vec::new(),
            },
        }
    }

    fn root(bounds: RectF64) -> Self {
        let mut b = Self::new(1, "main", bounds);
        b.node.parent_id = None;
        b.node.test_id = Some("viewport-root".to_string());
        b.node.style.background_color = Rgba::WHITE;
        b
    }

    fn parent(mut self, parent_id: Option<usize>) -> Self {
        self.node.parent_id = parent_id;
        self
    }

    fn test_id(mut self, tid: &str) -> Self {
        self.node.test_id = Some(tid.to_string());
        self
    }

    fn text(mut self, content: &str, text_bounds: RectF64) -> Self {
        self.node.text_content = content.to_string();
        self.node.text_boxes = vec![TextBoxRect {
            bounds: text_bounds,
            text: content.to_string(),
        }];
        self
    }

    fn typography(mut self, size_px: f64, weight: u16, line_height_px: f64) -> Self {
        self.node.style.font_size_px = size_px;
        self.node.style.font_weight = weight;
        self.node.style.line_height_px = line_height_px;
        self
    }

    fn colors(mut self, fg: Rgba, bg: Rgba) -> Self {
        self.node.style.color = fg;
        self.node.style.background_color = bg;
        self
    }

    fn padding(mut self, top: f64, right: f64, bottom: f64, left: f64) -> Self {
        self.node.style.padding_top = top;
        self.node.style.padding_right = right;
        self.node.style.padding_bottom = bottom;
        self.node.style.padding_left = left;
        self
    }

    fn overflow_clipped(mut self, scroll_w: f64, scroll_h: f64) -> Self {
        self.node.style.overflow_x = OverflowMode::Hidden;
        self.node.style.overflow_y = OverflowMode::Hidden;
        self.node.scroll_width = scroll_w;
        self.node.scroll_height = scroll_h;
        self
    }

    fn absolute(mut self, z_index: i32) -> Self {
        self.node.style.position = PositionMode::Absolute;
        self.node.style.z_index = z_index;
        self
    }

    fn opacity(mut self, alpha: f64) -> Self {
        self.node.style.opacity = alpha;
        self
    }

    fn build(self) -> DomNodeSnapshot {
        self.node
    }
}

fn build_clean_reference_triad(stem_idx: usize) -> Vec<ViewportSnapshot> {
    let slate_900 = Rgba {
        r: 15,
        g: 23,
        b: 42,
        a: 1.0,
    };
    let slate_700 = Rgba {
        r: 51,
        g: 65,
        b: 85,
        a: 1.0,
    };
    let blue_700 = Rgba {
        r: 29,
        g: 78,
        b: 216,
        a: 1.0,
    };

    ViewportSpec::default_triad()
        .into_iter()
        .map(|vp| {
            let vw = vp.width as f64;
            let vh = vp.height as f64;
            let margin = if vp.width <= 420 { 16.0 } else { 32.0 };
            let inner_w = vw - margin * 2.0;

            let root = NodeBuilder::root(RectF64::new(margin, 32.0, inner_w, vh - 64.0))
                .padding(24.0, 24.0, 24.0, 24.0)
                .build();

            let heading_rect = RectF64::new(margin + 24.0, 56.0, inner_w - 48.0, 40.0);
            let heading = NodeBuilder::new(2, "h1", heading_rect)
                .test_id(&format!("clean-h1-{stem_idx}"))
                .typography(32.0, 700, 40.0)
                .colors(slate_900, Rgba::TRANSPARENT)
                .text("Deterministic Spatial Layout Verification", heading_rect)
                .build();

            let body_w = (inner_w - 48.0).min(560.0);
            let body_rect = RectF64::new(margin + 24.0, 112.0, body_w, 56.0);
            let body = NodeBuilder::new(3, "p", body_rect)
                .test_id(&format!("clean-copy-{stem_idx}"))
                .typography(16.0, 400, 26.0)
                .colors(slate_700, Rgba::TRANSPARENT)
                .text(
                    "Balanced multi-viewport geometry keeps headings, cards, and interactive targets aligned.",
                    body_rect,
                )
                .build();

            let cta_rect = RectF64::new(margin + 24.0, 184.0, 160.0, 48.0);
            let cta = NodeBuilder::new(4, "button", cta_rect)
                .test_id(&format!("clean-cta-primary-{stem_idx}"))
                .typography(15.0, 700, 24.0)
                .colors(Rgba::WHITE, blue_700)
                .padding(12.0, 24.0, 12.0, 24.0)
                .text("Run Audit", RectF64::new(margin + 48.0, 196.0, 112.0, 24.0))
                .build();

            let secondary_rect = RectF64::new(margin + 200.0, 184.0, 144.0, 48.0);
            let secondary = NodeBuilder::new(5, "button", secondary_rect)
                .test_id(&format!("clean-cta-secondary-{stem_idx}"))
                .typography(15.0, 600, 24.0)
                .colors(slate_900, Rgba::WHITE)
                .padding(12.0, 20.0, 12.0, 20.0)
                .text("Export JSON", RectF64::new(margin + 220.0, 196.0, 104.0, 24.0))
                .build();

            let card_y = 256.0;
            let card_h = 128.0;
            let mut nodes = vec![root, heading, body, cta, secondary];

            if vp.width >= 768 {
                let gap = 24.0;
                let col_w = (inner_w - 48.0 - gap) * 0.5;
                for c in 0..2 {
                    let cx = margin + 24.0 + c as f64 * (col_w + gap);
                    let crect = RectF64::new(cx, card_y, col_w, card_h);
                    nodes.push(
                        NodeBuilder::new(6 + c, "article", crect)
                            .test_id(&format!("clean-card-{stem_idx}-{c}"))
                            .colors(slate_900, Rgba::WHITE)
                            .padding(24.0, 24.0, 24.0, 24.0)
                            .text(
                                "Aligned metric summary tile",
                                RectF64::new(cx + 24.0, card_y + 24.0, col_w - 48.0, 24.0),
                            )
                            .build(),
                    );
                }
            } else {
                for c in 0..2 {
                    let cy = card_y + c as f64 * (card_h + 16.0);
                    let crect = RectF64::new(margin + 24.0, cy, inner_w - 48.0, card_h);
                    nodes.push(
                        NodeBuilder::new(6 + c, "article", crect)
                            .test_id(&format!("clean-card-{stem_idx}-{c}"))
                            .colors(slate_900, Rgba::WHITE)
                            .padding(20.0, 20.0, 20.0, 20.0)
                            .text(
                                "Aligned metric summary tile",
                                RectF64::new(margin + 44.0, cy + 20.0, inner_w - 88.0, 24.0),
                            )
                            .build(),
                    );
                }
            }

            ViewportSnapshot {
                viewport: vp,
                doc_scroll_width: vw,
                doc_scroll_height: vh,
                nodes,
            }
        })
        .collect()
}

fn build_slop_scenario_triad(scenario_idx: usize) -> Vec<ViewportSnapshot> {
    let faint_fg = Rgba {
        r: 203,
        g: 213,
        b: 225,
        a: 1.0,
    };
    let light_bg = Rgba {
        r: 248,
        g: 250,
        b: 252,
        a: 1.0,
    };
    let dark_fg = Rgba {
        r: 15,
        g: 23,
        b: 42,
        a: 1.0,
    };

    ViewportSpec::default_triad()
        .into_iter()
        .map(|vp| {
            let vw = vp.width as f64;
            let vh = vp.height as f64;
            let mut doc_scroll_width = vw;
            let mut nodes = vec![NodeBuilder::root(RectF64::new(0.0, 0.0, vw, vh)).build()];

            match scenario_idx {
                0 => {
                    // 01_collision_overflow: clipped hero card + colliding absolute CTA & promo badge
                    let card_rect = RectF64::new(24.0, 24.0, 260.0, 84.0);
                    nodes.push(
                        NodeBuilder::new(2, "section", card_rect)
                            .test_id("hero-card")
                            .overflow_clipped(540.0, 168.0)
                            .text(
                                "THROUGHPUT_CLUSTER_PRIMARY_EAST_REGION_99482",
                                RectF64::new(32.0, 32.0, 520.0, 24.0),
                            )
                            .build(),
                    );
                    nodes.push(
                        NodeBuilder::new(3, "button", RectF64::new(180.0, 40.0, 160.0, 44.0))
                            .test_id("primary-cta")
                            .absolute(2)
                            .colors(Rgba::WHITE, dark_fg)
                            .text("Run Diagnostics", RectF64::new(196.0, 50.0, 128.0, 24.0))
                            .build(),
                    );
                    nodes.push(
                        NodeBuilder::new(4, "span", RectF64::new(132.0, 48.0, 128.0, 36.0))
                            .test_id("promo-badge")
                            .absolute(3)
                            .colors(Rgba::WHITE, dark_fg)
                            .text("LIVE ALERT", RectF64::new(148.0, 54.0, 96.0, 20.0))
                            .build(),
                    );
                }
                1 => {
                    // 02_near_miss_alignment: 2-4px ragged left edges and 3px button vertical jitter
                    for (idx, dx) in [0.0_f64, 4.0, -2.0, 3.0].into_iter().enumerate() {
                        let y = 48.0 + idx as f64 * 80.0;
                        let r = RectF64::new(32.0 + dx, y, 300.0, 60.0);
                        nodes.push(
                            NodeBuilder::new(2 + idx, "article", r)
                                .test_id(&format!("field-card-{}", idx + 1))
                                .text("Misaligned row", RectF64::new(48.0 + dx, y + 18.0, 200.0, 22.0))
                                .build(),
                        );
                    }
                    nodes.push(
                        NodeBuilder::new(10, "button", RectF64::new(200.0, 19.0, 88.0, 36.0))
                            .test_id("btn-cancel")
                            .build(),
                    );
                    nodes.push(
                        NodeBuilder::new(11, "button", RectF64::new(300.0, 16.0, 112.0, 36.0))
                            .test_id("btn-save")
                            .build(),
                    );
                }
                2 => {
                    // 03_erratic_rhythm: irregular sibling gaps (7px, 29px, 13px) and asymmetric paddings
                    let gaps = [0.0_f64, 7.0, 29.0, 13.0];
                    let mut cur_y = 33.0;
                    for (idx, g) in gaps.into_iter().enumerate() {
                        cur_y += g;
                        let r = RectF64::new(29.0, cur_y, 310.0, 59.0);
                        nodes.push(
                            NodeBuilder::new(2 + idx, "article", r)
                                .test_id(&format!("rhythm-item-{}", idx + 1))
                                .padding(9.0, 23.0, 17.0, 11.0)
                                .build(),
                        );
                        cur_y += 59.0;
                    }
                }
                3 => {
                    // 04_flat_hierarchy: uniform 15px/400 typography across h1, h2, p, and buttons
                    for (idx, tag) in ["h1", "h2", "p", "button"].into_iter().enumerate() {
                        let y = 40.0 + idx as f64 * 48.0;
                        let r = RectF64::new(32.0, y, 320.0, 32.0);
                        nodes.push(
                            NodeBuilder::new(2 + idx, tag, r)
                                .test_id(&format!("flat-node-{idx}"))
                                .typography(15.0, 400, 22.0)
                                .colors(dark_fg, Rgba::WHITE)
                                .text("Uniform visual weight text", r)
                                .build(),
                        );
                    }
                }
                4 => {
                    // 05_lopsided_density: 10 tiles crammed into top-left 280x180 quadrant
                    for i in 0..10 {
                        let col = (i % 2) as f64;
                        let row = (i / 2) as f64;
                        let r = RectF64::new(4.0 + col * 138.0, 4.0 + row * 32.0, 136.0, 30.0);
                        nodes.push(
                            NodeBuilder::new(2 + i, "div", r)
                                .test_id(&format!("density-tile-{}", i + 1))
                                .padding(3.0, 4.0, 3.0, 4.0)
                                .text("CPU 84%", r)
                                .build(),
                        );
                    }
                }
                5 => {
                    // 06_low_contrast_tiny_targets: #cbd5e1 on #f8fafc + 1200px paragraph + 18x18 buttons
                    let copy_rect = RectF64::new(16.0, 32.0, 1_180.0, 28.0);
                    nodes.push(
                        NodeBuilder::new(2, "p", copy_rect)
                            .test_id("legibility-copy")
                            .typography(11.0, 400, 13.0)
                            .colors(faint_fg, light_bg)
                            .text(
                                "Low contrast overwide paragraph text stretching across twelve hundred pixels.",
                                copy_rect,
                            )
                            .build(),
                    );
                    for b in 0..4 {
                        let r = RectF64::new(16.0 + b as f64 * 19.0, 76.0, 18.0, 18.0);
                        nodes.push(
                            NodeBuilder::new(3 + b, "button", r)
                                .test_id(&format!("tool-btn-{}", b + 1))
                                .typography(9.0, 400, 16.0)
                                .colors(faint_fg, light_bg)
                                .text("A", r)
                                .build(),
                        );
                    }
                }
                _ => {
                    // 07_mobile_nav_overflow: fixed 1180px navbar overflowing tablet & mobile viewports
                    doc_scroll_width = 1_180.0_f64.max(vw);
                    nodes.push(
                        NodeBuilder::new(2, "header", RectF64::new(0.0, 0.0, 1_180.0, 64.0))
                            .test_id("top-nav")
                            .build(),
                    );
                    nodes.push(
                        NodeBuilder::new(3, "button", RectF64::new(1_012.0, 12.0, 140.0, 40.0))
                            .parent(Some(2))
                            .test_id("nav-login-cta")
                            .colors(Rgba::WHITE, dark_fg)
                            .text("Launch Console", RectF64::new(1_028.0, 20.0, 108.0, 24.0))
                            .build(),
                    );
                }
            }

            ViewportSnapshot {
                viewport: vp,
                doc_scroll_width,
                doc_scroll_height: vh,
                nodes,
            }
        })
        .collect()
}

fn sample_slop_report() -> EvaluationReport {
    EvaluationReport {
        target_source: "tests/fixtures/slop/01_collision_overflow.html".to_string(),
        overall: 0.48,
        vector: TrenchVector {
            collision_free: 0.35,
            alignment: 0.62,
            rhythm_consistency: 0.58,
            visual_hierarchy: 0.54,
            density_balance: 0.61,
            legibility_affordance: 0.44,
            responsive_stability: 0.40,
        },
        faults: vec![
            SpatialFault {
                dim: DimensionKey::CollisionFree,
                viewport: "1280x800".to_string(),
                severity: Severity::Error,
                targets: vec![
                    "[data-testid=\"primary-cta\"]".to_string(),
                    "[data-testid=\"promo-badge\"]".to_string(),
                ],
                metric: "overlap_area_px2".to_string(),
                actual: 1_920.0,
                expected: 0.0,
                hint: "CTA とバッジが重なっています。".to_string(),
            },
            SpatialFault {
                dim: DimensionKey::ResponsiveStability,
                viewport: "390x844".to_string(),
                severity: Severity::Error,
                targets: vec!["[data-testid=\"top-nav\"]".to_string()],
                metric: "horizontal_overflow_px".to_string(),
                actual: 790.0,
                expected: 0.0,
                hint: "モバイル幅で 790px の水平オーバーフローが発生しています。".to_string(),
            },
            SpatialFault {
                dim: DimensionKey::Alignment,
                viewport: "1280x800".to_string(),
                severity: Severity::Warn,
                targets: vec![
                    "[data-testid=\"field-card-1\"]".to_string(),
                    "[data-testid=\"field-card-2\"]".to_string(),
                ],
                metric: "left_edge_delta_px".to_string(),
                actual: 4.0,
                expected: 0.0,
                hint: "左端が 4px ずれています。".to_string(),
            },
            SpatialFault {
                dim: DimensionKey::LegibilityAffordance,
                viewport: "390x844".to_string(),
                severity: Severity::Error,
                targets: vec!["[data-testid=\"tool-btn-1\"]".to_string()],
                metric: "hit_target_min_px".to_string(),
                actual: 18.0,
                expected: 44.0,
                hint: "タップ領域を 44px 以上に拡大してください。".to_string(),
            },
            SpatialFault {
                dim: DimensionKey::VisualHierarchy,
                viewport: "1280x800".to_string(),
                severity: Severity::Info,
                targets: vec![
                    "[data-testid=\"hierarchy-h1\"]".to_string(),
                    "[data-testid=\"hierarchy-body\"]".to_string(),
                ],
                metric: "heading_body_scale_ratio".to_string(),
                actual: 1.0,
                expected: 1.5,
                hint: "見出しと本文のジャンプ率を確保してください。".to_string(),
            },
        ],
    }
}

fn sample_clean_report() -> EvaluationReport {
    EvaluationReport {
        target_source: "tests/fixtures/clean/01_collision_overflow.html".to_string(),
        overall: 0.96,
        vector: TrenchVector {
            collision_free: 1.0,
            alignment: 0.96,
            rhythm_consistency: 0.95,
            visual_hierarchy: 0.94,
            density_balance: 0.93,
            legibility_affordance: 0.97,
            responsive_stability: 0.98,
        },
        faults: Vec::new(),
    }
}

#[test]
fn all_14_golden_fixture_files_exist_and_are_well_formed_html() {
    for variant in ["slop", "clean"] {
        for stem in FIXTURE_STEMS {
            let path = fixture_path(variant, stem);
            assert!(
                path.is_file(),
                "missing golden fixture file: {}",
                path.display()
            );
            let content = fs::read_to_string(&path)
                .unwrap_or_else(|e| panic!("failed reading {}: {e}", path.display()));
            let trimmed = content.trim();
            assert!(
                trimmed.len() >= 400,
                "fixture {} is unexpectedly short ({} bytes)",
                path.display(),
                trimmed.len()
            );
            assert!(
                trimmed.starts_with("<!DOCTYPE html>"),
                "fixture {} must begin with <!DOCTYPE html>",
                path.display()
            );
            assert!(
                trimmed.contains("<style>") && trimmed.contains("</style>"),
                "fixture {} must contain self-contained inline <style>",
                path.display()
            );
            assert!(
                trimmed.contains("data-testid=\""),
                "fixture {} must define stable data-testid landmarks",
                path.display()
            );
            assert!(
                trimmed.ends_with("</html>"),
                "fixture {} must close with </html>",
                path.display()
            );
        }
    }
}

#[test]
fn all_14_golden_fixtures_have_zero_external_url_dependencies() {
    let forbidden_patterns = [
        "http://",
        "https://",
        "@import",
        "<script",
        "<link",
        "url(//",
        "src=\"//",
        "href=\"//",
    ];

    for variant in ["slop", "clean"] {
        for stem in FIXTURE_STEMS {
            let path = fixture_path(variant, stem);
            let lower = fs::read_to_string(&path)
                .expect("readable fixture")
                .to_ascii_lowercase();
            for forbidden in forbidden_patterns {
                assert!(
                    !lower.contains(forbidden),
                    "fixture {} contains external or script pattern '{forbidden}'",
                    path.display()
                );
            }
        }
    }
}

#[test]
fn slop_and_clean_fixture_pairs_share_identical_testid_landmarks() {
    for stem in FIXTURE_STEMS {
        let slop_html = fs::read_to_string(fixture_path("slop", stem)).expect("slop html");
        let clean_html = fs::read_to_string(fixture_path("clean", stem)).expect("clean html");

        let slop_ids = extract_test_ids(&slop_html);
        let clean_ids = extract_test_ids(&clean_html);
        assert!(
            slop_ids.len() >= 4,
            "fixture pair '{stem}' should expose at least 4 data-testid landmarks"
        );
        assert_eq!(
            slop_ids, clean_ids,
            "slop and clean fixture pair '{stem}' must expose matching data-testid sets"
        );
    }
}

#[test]
fn capture_loader_accepts_all_14_fixture_paths() {
    for variant in ["slop", "clean"] {
        for stem in FIXTURE_STEMS {
            let path_str = fixture_path(variant, stem).to_string_lossy().into_owned();
            let resolved = trench_core::capture::loader::resolve_target_to_url(&path_str)
                .expect("fixture path should resolve cleanly");
            assert!(!resolved.is_empty());
        }
    }
}

#[test]
fn evaluate_snapshots_10_consecutive_runs_are_byte_identical_for_all_7_slop_scenarios() {
    let config = TrenchConfig::default();

    for (idx, stem) in FIXTURE_STEMS.iter().enumerate() {
        let snapshots = build_slop_scenario_triad(idx);
        let target = format!("tests/fixtures/slop/{stem}.html");

        let baseline_report = evaluate_snapshots(&target, &snapshots, &config);
        let baseline_json = baseline_report.to_json();
        assert!(!baseline_json.is_empty());

        for run in 1..10 {
            let current_report = evaluate_snapshots(&target, &snapshots, &config);
            let current_json = current_report.to_json();
            assert_eq!(
                current_report, baseline_report,
                "structural report drift on slop '{stem}' run #{run}"
            );
            assert_eq!(
                current_json.as_bytes(),
                baseline_json.as_bytes(),
                "byte-level JSON drift on slop '{stem}' run #{run}"
            );
        }
    }
}

#[test]
fn evaluate_snapshots_10_consecutive_runs_are_byte_identical_for_all_7_clean_scenarios() {
    let config = TrenchConfig::default();

    for (idx, stem) in FIXTURE_STEMS.iter().enumerate() {
        let clean_snapshots = build_clean_reference_triad(idx);
        let slop_snapshots = build_slop_scenario_triad(idx);
        let clean_target = format!("tests/fixtures/clean/{stem}.html");
        let slop_target = format!("tests/fixtures/slop/{stem}.html");

        let baseline_clean = evaluate_snapshots(&clean_target, &clean_snapshots, &config);
        let baseline_clean_json = baseline_clean.to_json();
        let baseline_slop = evaluate_snapshots(&slop_target, &slop_snapshots, &config);

        assert!((0.0..=1.0).contains(&baseline_clean.overall));
        for dim in DimensionKey::all() {
            assert!((0.0..=1.0).contains(&baseline_clean.vector.get(dim)));
        }
        assert!(
            baseline_clean.overall >= baseline_slop.overall,
            "clean reference for '{stem}' ({}) must not score below slop ({})",
            baseline_clean.overall,
            baseline_slop.overall
        );

        for run in 1..10 {
            let current = evaluate_snapshots(&clean_target, &clean_snapshots, &config);
            let current_json = current.to_json();
            assert_eq!(
                current, baseline_clean,
                "structural report drift on clean '{stem}' run #{run}"
            );
            assert_eq!(
                current_json.as_bytes(),
                baseline_clean_json.as_bytes(),
                "byte-level JSON drift on clean '{stem}' run #{run}"
            );
        }
    }
}

#[test]
fn hidden_and_zero_area_dom_nodes_do_not_break_ten_run_determinism() {
    let config = TrenchConfig::default();
    let mut snapshots = build_clean_reference_triad(0);

    snapshots[0].nodes.push(
        NodeBuilder::new(90, "div", RectF64::new(10.0, 10.0, 0.0, 40.0))
            .test_id("zero-width-ghost")
            .build(),
    );
    snapshots[0].nodes.push(
        NodeBuilder::new(91, "div", RectF64::new(20.0, 20.0, 120.0, 40.0))
            .test_id("transparent-ghost")
            .opacity(0.0)
            .build(),
    );

    let normalized = normalize_viewport(&snapshots[0]);
    assert!(
        normalized
            .nodes
            .iter()
            .all(|n| !n.selector.contains("ghost")),
        "invisible zero-width and zero-opacity nodes must be filtered out"
    );

    let first_bytes = evaluate_snapshots("clean://with-ghosts", &snapshots, &config)
        .to_json()
        .into_bytes();
    for _ in 1..10 {
        let next_bytes = evaluate_snapshots("clean://with-ghosts", &snapshots, &config)
            .to_json()
            .into_bytes();
        assert_eq!(next_bytes, first_bytes);
    }
}

#[test]
fn evaluation_report_json_roundtrip_is_idempotent_across_all_dimensions() {
    let original = sample_slop_report();
    let encoded_once = original.to_json();
    let decoded =
        EvaluationReport::from_json(&encoded_once).expect("EvaluationReport JSON must parse");

    assert_eq!(decoded.target_source, original.target_source);
    assert_eq!(decoded.overall, original.overall);
    assert_eq!(decoded.vector, original.vector);
    assert_eq!(decoded.faults, original.faults);

    let encoded_twice = decoded.to_json();
    assert_eq!(
        encoded_once.as_bytes(),
        encoded_twice.as_bytes(),
        "re-serializing a decoded EvaluationReport must be byte-for-byte identical"
    );
}

#[test]
fn diff_report_roundtrip_captures_remediation_and_regression_symmetrically() {
    let slop_decoded =
        EvaluationReport::from_json(&sample_slop_report().to_json()).expect("decode slop");
    let clean_decoded =
        EvaluationReport::from_json(&sample_clean_report().to_json()).expect("decode clean");

    // Slop -> Clean remediation
    let fix_diff = diff_reports(&slop_decoded, &clean_decoded);
    assert!(!fix_diff.has_regression);
    assert!((fix_diff.overall_delta - 0.48).abs() < 1e-9);
    assert_eq!(fix_diff.resolved_faults.len(), 5);
    assert!(fix_diff.new_faults.is_empty());
    assert!(fix_diff.dimension_deltas.iter().all(|(_, d)| *d > 0.0));

    let fix_json = fix_diff.to_json();
    let fix_parsed = JsonValue::parse(&fix_json).expect("DiffReport JSON must parse");
    assert_eq!(
        fix_parsed
            .get("has_regression")
            .and_then(JsonValue::as_bool),
        Some(false)
    );
    assert_eq!(
        fix_parsed.get("overall_delta").and_then(JsonValue::as_f64),
        Some(0.48)
    );
    assert_eq!(
        fix_parsed
            .get("resolved_faults")
            .and_then(JsonValue::as_array)
            .map(<[JsonValue]>::len),
        Some(5)
    );
    assert_eq!(
        fix_parsed
            .get("new_faults")
            .and_then(JsonValue::as_array)
            .map(<[JsonValue]>::len),
        Some(0)
    );
    let deltas_obj = fix_parsed
        .get("dimension_deltas")
        .expect("dimension_deltas object");
    for dim in DimensionKey::all() {
        let val = deltas_obj
            .get(dim.as_str())
            .and_then(JsonValue::as_f64)
            .unwrap_or_else(|| panic!("missing delta key '{}'", dim.as_str()));
        assert!(val > 0.0);
    }

    // Clean -> Slop regression
    let reg_diff = diff_reports(&clean_decoded, &slop_decoded);
    assert!(reg_diff.has_regression);
    assert!((reg_diff.overall_delta - (-0.48)).abs() < 1e-9);
    assert!(reg_diff.resolved_faults.is_empty());
    assert_eq!(reg_diff.new_faults.len(), 5);

    let reg_parsed = JsonValue::parse(&reg_diff.to_json()).expect("regression JSON must parse");
    assert_eq!(
        reg_parsed
            .get("has_regression")
            .and_then(JsonValue::as_bool),
        Some(true)
    );
    assert_eq!(
        reg_parsed.get("overall_delta").and_then(JsonValue::as_f64),
        Some(-0.48)
    );
}

#[test]
fn ten_consecutive_diff_pipeline_runs_produce_identical_bytes() {
    let config = TrenchConfig::default();
    let slop_snaps = build_slop_scenario_triad(0);
    let clean_snaps = build_clean_reference_triad(0);

    let run_pipeline = || -> Vec<u8> {
        let before_json = evaluate_snapshots("slop://01", &slop_snaps, &config).to_json();
        let after_json = evaluate_snapshots("clean://01", &clean_snaps, &config).to_json();
        let before = EvaluationReport::from_json(&before_json).expect("before roundtrip");
        let after = EvaluationReport::from_json(&after_json).expect("after roundtrip");
        diff_reports(&before, &after).to_json().into_bytes()
    };

    let baseline = run_pipeline();
    for run in 1..10 {
        assert_eq!(
            run_pipeline(),
            baseline,
            "diff pipeline byte mismatch on run #{run}"
        );
    }
}
