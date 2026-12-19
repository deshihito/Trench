pub mod packs;

use crate::json::JsonValue;
use packs::{
    apply_custom_pack_overrides, builtin_style_packs, normalize_token, resolve_style_pack,
    validate_style_pack, LayoutArchetype, StylePack,
};

const PROHIBITED_RAW_FIELDS: &[&str] = &[
    "html",
    "raw_html",
    "inner_html",
    "css",
    "raw_css",
    "style",
    "stylesheet",
    "script",
    "javascript",
];

#[derive(Debug, Clone, Default)]
pub struct ComposeOptions {
    pub pack_override: Option<String>,
    pub tag_override: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppliedContract {
    pub section_index: usize,
    pub component: String,
    pub rule: String,
    pub detail: String,
}

impl AppliedContract {
    pub fn to_json_value(&self) -> JsonValue {
        JsonValue::Object(vec![
            (
                "section_index".into(),
                JsonValue::Number(self.section_index as f64),
            ),
            ("component".into(), JsonValue::Str(self.component.clone())),
            ("rule".into(), JsonValue::Str(self.rule.clone())),
            ("detail".into(), JsonValue::Str(self.detail.clone())),
        ])
    }
}

#[derive(Debug, Clone)]
pub struct ComposedDocument {
    pub title: String,
    pub lang: String,
    pub pack: StylePack,
    pub section_count: usize,
    pub html: String,
    pub applied_contracts: Vec<AppliedContract>,
}

impl ComposedDocument {
    pub fn to_json_value(&self, include_html: bool, out_path: Option<&str>) -> JsonValue {
        let mut fields = vec![
            ("title".into(), JsonValue::Str(self.title.clone())),
            ("lang".into(), JsonValue::Str(self.lang.clone())),
            ("pack_id".into(), JsonValue::Str(self.pack.id.clone())),
            ("pack_name".into(), JsonValue::Str(self.pack.name.clone())),
            (
                "archetype".into(),
                JsonValue::Str(self.pack.archetype.as_str().to_string()),
            ),
            (
                "section_count".into(),
                JsonValue::Number(self.section_count as f64),
            ),
            (
                "applied_contracts".into(),
                JsonValue::Array(
                    self.applied_contracts
                        .iter()
                        .map(AppliedContract::to_json_value)
                        .collect(),
                ),
            ),
        ];
        if let Some(p) = out_path {
            fields.push(("out_path".into(), JsonValue::Str(p.to_string())));
        }
        if include_html {
            fields.push(("html".into(), JsonValue::Str(self.html.clone())));
        }
        JsonValue::Object(fields)
    }
}

#[derive(Debug, Clone)]
pub struct ComponentMeta {
    pub id: &'static str,
    pub category: &'static str,
    pub summary: &'static str,
    pub recommended_tags: &'static [&'static str],
    pub required_slots: &'static [&'static str],
    pub optional_slots: &'static [&'static str],
    pub spatial_contracts: &'static [&'static str],
}

impl ComponentMeta {
    pub fn to_json_value(&self) -> JsonValue {
        JsonValue::Object(vec![
            ("id".into(), JsonValue::Str(self.id.to_string())),
            ("category".into(), JsonValue::Str(self.category.to_string())),
            ("summary".into(), JsonValue::Str(self.summary.to_string())),
            (
                "recommended_tags".into(),
                JsonValue::Array(
                    self.recommended_tags
                        .iter()
                        .map(|s| JsonValue::Str((*s).to_string()))
                        .collect(),
                ),
            ),
            (
                "required_slots".into(),
                JsonValue::Array(
                    self.required_slots
                        .iter()
                        .map(|s| JsonValue::Str((*s).to_string()))
                        .collect(),
                ),
            ),
            (
                "optional_slots".into(),
                JsonValue::Array(
                    self.optional_slots
                        .iter()
                        .map(|s| JsonValue::Str((*s).to_string()))
                        .collect(),
                ),
            ),
            (
                "spatial_contracts".into(),
                JsonValue::Array(
                    self.spatial_contracts
                        .iter()
                        .map(|s| JsonValue::Str((*s).to_string()))
                        .collect(),
                ),
            ),
        ])
    }
}

pub fn builtin_components() -> Vec<ComponentMeta> {
    vec![
        ComponentMeta {
            id: "top_nav",
            category: "navigation",
            summary: "Responsive brand bar with wrapping navigation links and 44px CTA button.",
            recommended_tags: &["civic-jp", "pop", "seamless", "editorial", "dense-ops"],
            required_slots: &["brand"],
            optional_slots: &["badge", "links", "cta"],
            spatial_contracts: &[
                "minmax(0,1fr) auto grid eliminates off-grid space-between floats",
                "all interactive links and CTA enforce >=44px height and 8px gap",
            ],
        },
        ComponentMeta {
            id: "notice_banner",
            category: "feedback",
            summary: "High-contrast status or policy callout banner with symmetric 4px-grid padding.",
            recommended_tags: &["civic-jp", "dense-ops", "pop", "seamless", "editorial"],
            required_slots: &["title"],
            optional_slots: &["label", "body", "tone"],
            spatial_contracts: &[
                "inset 4px accent stripe preserves symmetric 20px horizontal padding",
                "760px max line measure prevents >820px reading width violation",
            ],
        },
        ComponentMeta {
            id: "hero_header",
            category: "header",
            summary: "Primary H1 focal header with CJK-safe 28px/40px measure and primary/secondary CTAs.",
            recommended_tags: &["pop", "seamless", "editorial", "civic-jp", "soft-rounded"],
            required_slots: &["title"],
            optional_slots: &["kicker", "subtitle", "primary_action", "secondary_action"],
            spatial_contracts: &[
                "strict 28px/40px H1 scale preserves heading monotonicity",
                "680px text cap keeps prose centered and readable across 1280px desktop",
            ],
        },
        ComponentMeta {
            id: "filter_bar",
            category: "controls",
            summary: "Wrapping search input and status filter pill toolbar with 8px 4px-grid cadence.",
            recommended_tags: &["dense-ops", "saas", "pop", "seamless", "terminal-tui"],
            required_slots: &["filters"],
            optional_slots: &["query", "action"],
            spatial_contracts: &[
                "wrapping textbox search prevents <input> horizontal clip on 390px mobile",
                "8px uniform gap satisfies >=4px interactive hit-target clearance",
            ],
        },
        ComponentMeta {
            id: "kpi_grid",
            category: "metrics",
            summary: "CSS subgrid KPI metric cards with automatic 4-col to 2-col long-value downgrade.",
            recommended_tags: &["dense-ops", "pop", "seamless", "editorial", "civic-jp"],
            required_slots: &["items"],
            optional_slots: &["title"],
            spatial_contracts: &[
                "CSS subgrid locks label, 24px numeral, and delta baselines across sibling cards",
                "auto-downgrades 4 columns to 2 columns when any slot exceeds 20 chars",
            ],
        },
        ComponentMeta {
            id: "feature_grid",
            category: "content",
            summary: "Multi-column CSS subgrid feature/Bento cards collapsing cleanly to 1-col mobile.",
            recommended_tags: &["pop", "seamless", "soft-rounded", "retro-arcade", "editorial"],
            required_slots: &["items"],
            optional_slots: &["title", "columns"],
            spatial_contracts: &[
                "CSS subgrid aligns badges, H3 headings, and body copy across unequal card lengths",
                "resets subgrid tracks on <=640px 1-column stack for uniform 16px rhythm",
            ],
        },
        ComponentMeta {
            id: "record_list",
            category: "data",
            summary: "Structured activity or resource rows with automatic long-ARN/URL vertical stacking.",
            recommended_tags: &["civic-jp", "dense-ops", "seamless", "terminal-tui", "editorial"],
            required_slots: &["items"],
            optional_slots: &["title"],
            spatial_contracts: &[
                "auto-switches rows with >36-char unbroken tokens to 1fr anywhere-wrap stack",
                "eliminates inline flex space-between remainder errors",
            ],
        },
        ComponentMeta {
            id: "data_table",
            category: "data",
            summary: "Responsive self-labeled ledger grid preserving header-value pairing and >=56px column width across mobile and desktop.",
            recommended_tags: &["dense-ops", "editorial", "terminal-tui", "civic-jp"],
            required_slots: &["columns", "rows"],
            optional_slots: &["title"],
            spatial_contracts: &[
                "each cell pairs its column label directly above its value so 2-col mobile wrap never misaligns headers",
                "validates exact column count per row and formats string, number, and boolean cells cleanly",
            ],
        },
        ComponentMeta {
            id: "form_section",
            category: "forms",
            summary: "2-column subgrid form fields that auto-upgrade >32-char values into wrapping textboxes.",
            recommended_tags: &["civic-jp", "soft-rounded", "dense-ops", "seamless"],
            required_slots: &["fields"],
            optional_slots: &["title", "description", "submit_label", "cancel_label"],
            spatial_contracts: &[
                "values >32 chars auto-upgrade from <input> to wrapping role=textbox full-span row",
                "eliminates Chromium native <input> overflow-x:clip truncation on 390x844",
            ],
        },
        ComponentMeta {
            id: "key_value_panel",
            category: "data",
            summary: "2-column specification metadata grid with automatic 1-column long-value fallback.",
            recommended_tags: &["dense-ops", "terminal-tui", "civic-jp", "architectural"],
            required_slots: &["items"],
            optional_slots: &["title"],
            spatial_contracts: &[
                "auto-collapses 2-column grid to 1-column when values exceed 42 characters",
                "enforces 4px-grid internal padding and anywhere token wrapping",
            ],
        },
        ComponentMeta {
            id: "step_timeline",
            category: "process",
            summary: "Ordered workflow timeline with aligned step badges, H3 milestones, and status pills.",
            recommended_tags: &["civic-jp", "editorial", "seamless", "pop"],
            required_slots: &["steps"],
            optional_slots: &["title"],
            spatial_contracts: &[
                "32px step index badge + minmax(0,1fr) body keeps left text rail strictly aligned",
                "12px uniform step gap adheres to 4px spatial rhythm",
            ],
        },
        ComponentMeta {
            id: "callout_footer",
            category: "footer",
            summary: "Closing summary CTA band balancing page visual center-of-mass across viewports.",
            recommended_tags: &["pop", "seamless", "editorial", "civic-jp", "retro-arcade"],
            required_slots: &["title"],
            optional_slots: &["body", "primary_action", "secondary_action", "meta"],
            spatial_contracts: &[
                "minmax(0,1fr) auto grid aligns closing CTA actions without space-between drift",
                "anchors lower-viewport visual mass for balanced 2D density",
            ],
        },
    ]
}

pub fn catalog_to_json_value(tag_filter: Option<&str>) -> JsonValue {
    let needle = tag_filter.map(normalize_token).filter(|s| !s.is_empty());

    let packs: Vec<JsonValue> = builtin_style_packs()
        .into_iter()
        .filter(|p| match needle.as_deref() {
            None => true,
            Some(q) => {
                normalize_token(&p.id).contains(q)
                    || p.archetype.as_str().contains(q)
                    || p.tags.iter().any(|t| normalize_token(t).contains(q))
            }
        })
        .map(|p| p.to_catalog_json())
        .collect();

    let components: Vec<JsonValue> = builtin_components()
        .into_iter()
        .filter(|c| match needle.as_deref() {
            None => true,
            Some(q) => {
                c.id.contains(q)
                    || c.category.contains(q)
                    || c.recommended_tags
                        .iter()
                        .any(|t| normalize_token(t).contains(q))
            }
        })
        .map(|c| c.to_json_value())
        .collect();

    JsonValue::Object(vec![
        (
            "tag_filter".into(),
            match needle {
                Some(s) => JsonValue::Str(s),
                None => JsonValue::Null,
            },
        ),
        ("pack_count".into(), JsonValue::Number(packs.len() as f64)),
        (
            "component_count".into(),
            JsonValue::Number(components.len() as f64),
        ),
        ("style_packs".into(), JsonValue::Array(packs)),
        ("components".into(), JsonValue::Array(components)),
    ])
}

pub fn compose_from_json_str(
    raw_json: &str,
    opts: &ComposeOptions,
) -> Result<ComposedDocument, String> {
    let parsed =
        JsonValue::parse(raw_json).map_err(|e| format!("invalid compose JSON spec: {e}"))?;
    compose_from_json_value(&parsed, opts)
}

pub fn compose_from_json_value(
    spec: &JsonValue,
    opts: &ComposeOptions,
) -> Result<ComposedDocument, String> {
    let Some(root_entries) = spec.as_object() else {
        return Err("compose spec root must be a JSON object".to_string());
    };

    reject_prohibited_raw_fields("root", root_entries)?;

    let title = opt_str(spec, "title").unwrap_or_else(|| "Trench Composed UI".to_string());
    let lang = opt_str(spec, "lang").unwrap_or_else(|| "ja".to_string());

    let spec_pack = opt_str(spec, "pack");
    let effective_pack_id = opts.pack_override.as_deref().or(spec_pack.as_deref());

    let mut requested_tags = Vec::new();
    if let Some(tag_ov) = opts.tag_override.as_deref() {
        for part in tag_ov.split(',') {
            let t = part.trim();
            if !t.is_empty() {
                requested_tags.push(t.to_string());
            }
        }
    } else {
        if let Some(single_tag) = opt_str(spec, "tag") {
            requested_tags.push(single_tag);
        }
        if let Some(arr) = spec.get("tags").and_then(JsonValue::as_array) {
            for item in arr {
                let s = item
                    .as_str()
                    .ok_or("spec 'tags' entries must be strings")?
                    .trim();
                if !s.is_empty() {
                    requested_tags.push(s.to_string());
                }
            }
        }
    }

    let tag_override_active = opts
        .tag_override
        .as_deref()
        .map(|s| !s.trim().is_empty())
        .unwrap_or(false);
    let pack_for_lookup = if tag_override_active && opts.pack_override.is_none() {
        None
    } else {
        effective_pack_id
    };

    let mut pack = resolve_style_pack(pack_for_lookup, &requested_tags)?;

    if let Some(custom_val) = spec.get("custom_pack") {
        if !matches!(custom_val, JsonValue::Null) {
            apply_custom_pack_overrides(&mut pack, custom_val)?;
        }
    } else {
        validate_style_pack(&pack)
            .map_err(|errs| format!("style pack validation failed: {}", errs.join("; ")))?;
    }

    let sections_arr = spec
        .get("sections")
        .and_then(JsonValue::as_array)
        .ok_or("compose spec requires a non-empty 'sections' array")?;
    if sections_arr.is_empty() {
        return Err("compose spec 'sections' array cannot be empty".to_string());
    }

    let mut top_bar_html = String::new();
    let mut main_sections_html = Vec::with_capacity(sections_arr.len());
    let mut contracts = Vec::new();

    for (idx, sec_val) in sections_arr.iter().enumerate() {
        let Some(sec_obj) = sec_val.as_object() else {
            return Err(format!("sections[{idx}] must be a JSON object"));
        };
        reject_prohibited_raw_fields(&format!("sections[{idx}]"), sec_obj)?;

        let comp_id = sec_val
            .get("component")
            .and_then(JsonValue::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| format!("sections[{idx}] requires string 'component'"))?;

        let empty_slots = JsonValue::Object(Vec::new());
        let slots = match sec_val.get("slots") {
            Some(v) => {
                let Some(slot_entries) = v.as_object() else {
                    return Err(format!("sections[{idx}].slots must be a JSON object"));
                };
                reject_prohibited_raw_fields(&format!("sections[{idx}].slots"), slot_entries)?;
                v
            }
            None => &empty_slots,
        };

        let norm_comp = comp_id.to_ascii_lowercase().replace('-', "_");
        match norm_comp.as_str() {
            "top_nav" => {
                let rendered = render_top_nav(idx, sections_arr.len(), slots, &pack)?;
                if idx == 0 && pack.archetype != LayoutArchetype::BentoPop {
                    top_bar_html.push_str(&rendered);
                } else {
                    main_sections_html.push(rendered);
                }
            }
            "notice_banner" => {
                main_sections_html.push(render_notice_banner(idx, slots)?);
            }
            "hero_header" => {
                main_sections_html.push(render_hero_header(idx, slots, &pack)?);
            }
            "filter_bar" => {
                main_sections_html.push(render_filter_bar(idx, slots)?);
            }
            "kpi_grid" => {
                main_sections_html.push(render_kpi_grid(idx, slots, &pack, &mut contracts)?);
            }
            "feature_grid" => {
                main_sections_html.push(render_feature_grid(idx, slots, &pack, &mut contracts)?);
            }
            "record_list" => {
                main_sections_html.push(render_record_list(idx, slots, &mut contracts)?);
            }
            "data_table" => {
                main_sections_html.push(render_data_table(idx, slots)?);
            }
            "form_section" => {
                main_sections_html.push(render_form_section(idx, slots, &mut contracts)?);
            }
            "key_value_panel" => {
                main_sections_html.push(render_key_value_panel(idx, slots, &mut contracts)?);
            }
            "step_timeline" => {
                main_sections_html.push(render_step_timeline(idx, slots)?);
            }
            "callout_footer" => {
                main_sections_html.push(render_callout_footer(idx, slots)?);
            }
            other => {
                return Err(format!(
                    "unknown regulated component '{other}' in sections[{idx}] (query 'trench catalog' for supported component IDs)"
                ));
            }
        }
    }

    let css = build_stylesheet(&pack);
    let mut html = String::with_capacity(css.len() + 4096);
    html.push_str("<!DOCTYPE html>\n<html lang=\"");
    html.push_str(&escape_html(&lang));
    html.push_str("\">\n<head>\n  <meta charset=\"utf-8\">\n  <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n  <title>");
    html.push_str(&escape_html(&title));
    html.push_str("</title>\n  <style>\n");
    html.push_str(&css);
    html.push_str("\n  </style>\n</head>\n<body data-pack=\"");
    html.push_str(&escape_html(&pack.id));
    html.push_str("\" data-archetype=\"");
    html.push_str(pack.archetype.as_str());
    html.push_str("\">\n");
    if !top_bar_html.is_empty() {
        html.push_str(&top_bar_html);
        html.push('\n');
    }
    if !main_sections_html.is_empty() {
        html.push_str("  <main class=\"tc-shell\">\n");
        for block in &main_sections_html {
            html.push_str(block);
            html.push('\n');
        }
        html.push_str("  </main>\n");
    }
    html.push_str("</body>\n</html>\n");

    Ok(ComposedDocument {
        title,
        lang,
        pack,
        section_count: sections_arr.len(),
        html,
        applied_contracts: contracts,
    })
}

fn reject_prohibited_raw_fields(
    scope: &str,
    entries: &[(String, JsonValue)],
) -> Result<(), String> {
    for (k, _) in entries {
        let lower = k.trim().to_ascii_lowercase();
        if PROHIBITED_RAW_FIELDS.contains(&lower.as_str()) {
            return Err(format!(
                "zero-prose violation in {scope}: raw code field '{k}' is prohibited; supply regulated component slots only"
            ));
        }
    }
    Ok(())
}

pub fn escape_html(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    }
    out
}

fn opt_str(obj: &JsonValue, key: &str) -> Option<String> {
    obj.get(key)
        .and_then(JsonValue::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
}

fn req_str(sec_idx: usize, comp: &str, obj: &JsonValue, key: &str) -> Result<String, String> {
    opt_str(obj, key).ok_or_else(|| {
        format!("sections[{sec_idx}] ({comp}) requires non-empty string slot '{key}'")
    })
}

fn max_unbroken_token_chars(s: &str) -> usize {
    s.split_whitespace()
        .map(|tok| tok.chars().count())
        .max()
        .unwrap_or(0)
}

fn card_tint_style(pack: &StylePack, item_idx: usize) -> String {
    if pack.archetype == LayoutArchetype::BentoPop && !pack.card_tints.is_empty() {
        let tint = &pack.card_tints[item_idx % pack.card_tints.len()];
        format!(" style=\"background: {};\"", escape_html(tint))
    } else {
        String::new()
    }
}

fn render_top_nav(
    sec_idx: usize,
    total_sections: usize,
    slots: &JsonValue,
    pack: &StylePack,
) -> Result<String, String> {
    let brand = req_str(sec_idx, "top_nav", slots, "brand")?;
    let badge = opt_str(slots, "badge");
    let cta = opt_str(slots, "cta");

    let candidate_targets: Vec<usize> = (0..total_sections).filter(|&i| i != sec_idx).collect();

    let mut nav_items = String::new();
    if let Some(links) = slots.get("links").and_then(JsonValue::as_array) {
        for (l_idx, item) in links.iter().enumerate() {
            let (label, active, explicit_target) = if let Some(s) = item.as_str() {
                (s.trim().to_string(), l_idx == 0, None)
            } else {
                let lbl = opt_str(item, "label").ok_or_else(|| {
                    format!("sections[{sec_idx}] (top_nav) links[{l_idx}] requires 'label'")
                })?;
                let act = item
                    .get("active")
                    .and_then(JsonValue::as_bool)
                    .unwrap_or(false);
                let tgt = match item.get("target_section") {
                    None | Some(JsonValue::Null) => None,
                    Some(v) => {
                        let idx = v.as_usize().ok_or_else(|| {
                            format!(
                                "sections[{sec_idx}] (top_nav) links[{l_idx}].target_section must be a valid section index"
                            )
                        })?;
                        if idx >= total_sections {
                            return Err(format!(
                                "sections[{sec_idx}] (top_nav) links[{l_idx}].target_section={idx} out of range (total sections: {total_sections})"
                            ));
                        }
                        Some(idx)
                    }
                };
                (lbl, act, tgt)
            };
            let resolved_sec = explicit_target.unwrap_or_else(|| {
                if candidate_targets.is_empty() {
                    sec_idx
                } else {
                    candidate_targets[l_idx.min(candidate_targets.len() - 1)]
                }
            });
            let cls = if active {
                "tc-nav-link tc-nav-link--active"
            } else {
                "tc-nav-link"
            };
            nav_items.push_str(&format!(
                "<a class=\"{cls}\" href=\"#sec-{resolved_sec}\">{}</a>",
                escape_html(&label)
            ));
        }
    }
    if let Some(cta_label) = cta {
        nav_items.push_str(&format!(
            "<button type=\"button\" class=\"tc-btn tc-btn--primary\">{}</button>",
            escape_html(&cta_label)
        ));
    }

    let badge_html = match badge {
        Some(b) => format!("<span class=\"tc-pill\">{}</span>", escape_html(&b)),
        None => String::new(),
    };

    let actions_html = if nav_items.is_empty() {
        String::new()
    } else {
        format!("<nav class=\"tc-nav-actions\" aria-label=\"Primary\">{nav_items}</nav>")
    };

    if sec_idx == 0 && pack.archetype != LayoutArchetype::BentoPop {
        Ok(format!(
            "  <header id=\"sec-{sec_idx}\" class=\"tc-topbar\" data-testid=\"sec-{sec_idx}-top-nav\">\n    <div class=\"tc-topbar-inner\">\n      <div class=\"tc-brand-row\"><span class=\"tc-brand-title\">{}</span>{badge_html}</div>\n      {actions_html}\n    </div>\n  </header>",
            escape_html(&brand)
        ))
    } else {
        Ok(format!(
            "    <header id=\"sec-{sec_idx}\" class=\"tc-surface tc-nav-card\" data-testid=\"sec-{sec_idx}-top-nav\">\n      <div class=\"tc-brand-row\"><span class=\"tc-brand-title\">{}</span>{badge_html}</div>\n      {actions_html}\n    </header>",
            escape_html(&brand)
        ))
    }
}

fn render_notice_banner(sec_idx: usize, slots: &JsonValue) -> Result<String, String> {
    let title = req_str(sec_idx, "notice_banner", slots, "title")?;
    let label = opt_str(slots, "label");
    let body = opt_str(slots, "body");
    let tone = match opt_str(slots, "tone")
        .unwrap_or_else(|| "info".to_string())
        .to_ascii_lowercase()
        .as_str()
    {
        "ok" | "success" => "ok",
        "warn" | "warning" => "warn",
        "danger" | "error" => "danger",
        _ => "info",
    };

    let mut inner = String::new();
    if let Some(lbl) = label {
        inner.push_str(&format!(
            "<div class=\"tc-kicker\">{}</div>",
            escape_html(&lbl)
        ));
    }
    inner.push_str(&format!(
        "<div class=\"tc-banner-title\">{}</div>",
        escape_html(&title)
    ));
    if let Some(b) = body {
        inner.push_str(&format!(
            "<p class=\"tc-body tc-measure\">{}</p>",
            escape_html(&b)
        ));
    }

    Ok(format!(
        "    <section class=\"tc-banner tc-banner--{tone}\" id=\"sec-{sec_idx}\" data-testid=\"sec-{sec_idx}-notice-banner\">{inner}</section>"
    ))
}

fn render_hero_header(
    sec_idx: usize,
    slots: &JsonValue,
    pack: &StylePack,
) -> Result<String, String> {
    let title = req_str(sec_idx, "hero_header", slots, "title")?;
    let kicker = opt_str(slots, "kicker");
    let subtitle = opt_str(slots, "subtitle");
    let primary = opt_str(slots, "primary_action");
    let secondary = opt_str(slots, "secondary_action");

    let mut copy = String::new();
    if let Some(k) = kicker {
        copy.push_str(&format!(
            "<div><span class=\"tc-pill\">{}</span></div>",
            escape_html(&k)
        ));
    }
    copy.push_str(&format!("<h1 class=\"tc-h1\">{}</h1>", escape_html(&title)));
    if let Some(sub) = subtitle {
        copy.push_str(&format!("<p class=\"tc-lead\">{}</p>", escape_html(&sub)));
    }

    let mut actions = String::new();
    if let Some(p) = primary {
        actions.push_str(&format!(
            "<button type=\"button\" class=\"tc-btn tc-btn--primary\">{}</button>",
            escape_html(&p)
        ));
    }
    if let Some(s) = secondary {
        actions.push_str(&format!(
            "<button type=\"button\" class=\"tc-btn tc-btn--secondary\">{}</button>",
            escape_html(&s)
        ));
    }

    let hero_cls = match pack.archetype {
        LayoutArchetype::BentoPop | LayoutArchetype::SeamlessFluid => {
            "tc-surface tc-hero tc-hero--alt"
        }
        _ => "tc-surface tc-hero",
    };

    if actions.is_empty() {
        Ok(format!(
            "    <section class=\"{hero_cls} tc-hero--single\" id=\"sec-{sec_idx}\" data-testid=\"sec-{sec_idx}-hero-header\">\n      <div class=\"tc-stack-sm\">{copy}</div>\n    </section>"
        ))
    } else {
        Ok(format!(
            "    <section class=\"{hero_cls}\" id=\"sec-{sec_idx}\" data-testid=\"sec-{sec_idx}-hero-header\">\n      <div class=\"tc-stack-sm\">{copy}</div>\n      <div class=\"tc-actions\">{actions}</div>\n    </section>"
        ))
    }
}

fn render_filter_bar(sec_idx: usize, slots: &JsonValue) -> Result<String, String> {
    let filters = slots
        .get("filters")
        .and_then(JsonValue::as_array)
        .ok_or_else(|| format!("sections[{sec_idx}] (filter_bar) requires 'filters' array"))?;
    if filters.is_empty() {
        return Err(format!(
            "sections[{sec_idx}] (filter_bar) 'filters' array cannot be empty"
        ));
    }

    let mut controls = String::new();
    if let Some(q) = opt_str(slots, "query") {
        controls.push_str(&format!(
            "<div class=\"tc-search-box\" role=\"textbox\" aria-label=\"Search\" aria-readonly=\"true\">{}</div>",
            escape_html(&q)
        ));
    }

    for (f_idx, item) in filters.iter().enumerate() {
        let (label, active) = if let Some(s) = item.as_str() {
            (s.trim().to_string(), f_idx == 0)
        } else {
            let lbl = opt_str(item, "label").ok_or_else(|| {
                format!("sections[{sec_idx}] (filter_bar) filters[{f_idx}] requires 'label'")
            })?;
            let count = item.get("count").and_then(JsonValue::as_i64);
            let act = item
                .get("active")
                .and_then(JsonValue::as_bool)
                .unwrap_or(false);
            let combined = match count {
                Some(c) => format!("{lbl} ({c})"),
                None => lbl,
            };
            (combined, act)
        };
        let btn_cls = if active {
            "tc-btn tc-btn--primary"
        } else {
            "tc-btn tc-btn--secondary"
        };
        controls.push_str(&format!(
            "<button type=\"button\" class=\"{btn_cls}\">{}</button>",
            escape_html(&label)
        ));
    }

    if let Some(act) = opt_str(slots, "action") {
        controls.push_str(&format!(
            "<button type=\"button\" class=\"tc-btn tc-btn--secondary\">{}</button>",
            escape_html(&act)
        ));
    }

    Ok(format!(
        "    <section class=\"tc-surface tc-toolbar\" id=\"sec-{sec_idx}\" data-testid=\"sec-{sec_idx}-filter-bar\">{controls}</section>"
    ))
}

fn render_kpi_grid(
    sec_idx: usize,
    slots: &JsonValue,
    pack: &StylePack,
    contracts: &mut Vec<AppliedContract>,
) -> Result<String, String> {
    let items = slots
        .get("items")
        .and_then(JsonValue::as_array)
        .ok_or_else(|| format!("sections[{sec_idx}] (kpi_grid) requires 'items' array"))?;
    if items.is_empty() {
        return Err(format!(
            "sections[{sec_idx}] (kpi_grid) 'items' array cannot be empty"
        ));
    }

    struct KpiItem {
        label: String,
        value: String,
        delta: Option<String>,
        tone: String,
    }

    let mut parsed = Vec::with_capacity(items.len());
    let mut any_delta = false;
    let mut max_chars = 0_usize;

    for (i_idx, item) in items.iter().enumerate() {
        let label = opt_str(item, "label").ok_or_else(|| {
            format!("sections[{sec_idx}] (kpi_grid) items[{i_idx}] requires 'label'")
        })?;
        let value = opt_str(item, "value").ok_or_else(|| {
            format!("sections[{sec_idx}] (kpi_grid) items[{i_idx}] requires 'value'")
        })?;
        let delta = opt_str(item, "delta");
        if delta.is_some() {
            any_delta = true;
        }
        let tone = opt_str(item, "tone").unwrap_or_else(|| "neutral".to_string());
        max_chars = max_chars
            .max(label.chars().count())
            .max(value.chars().count())
            .max(delta.as_deref().map(|d| d.chars().count()).unwrap_or(0));
        parsed.push(KpiItem {
            label,
            value,
            delta,
            tone,
        });
    }

    let mut cols = parsed.len().clamp(1, 4);
    if cols >= 3 && max_chars > 20 {
        cols = 2;
        contracts.push(AppliedContract {
            section_index: sec_idx,
            component: "kpi_grid".into(),
            rule: "auto_downgrade_columns_to_2".into(),
            detail: format!(
                "slot length {max_chars} chars > 20 threshold; downgraded KPI grid to 2 columns"
            ),
        });
    }

    let span_cls = if any_delta {
        "tc-subcard tc-subcard--3"
    } else {
        "tc-subcard tc-subcard--2"
    };

    let mut cards = String::new();
    for (i_idx, kpi) in parsed.iter().enumerate() {
        let tint_attr = card_tint_style(pack, i_idx);
        let pill_cls = match kpi.tone.to_ascii_lowercase().as_str() {
            "ok" | "up" | "positive" => "tc-pill tc-pill--ok",
            "warn" | "warning" => "tc-pill tc-pill--warn",
            "danger" | "down" | "error" => "tc-pill tc-pill--danger",
            _ => "tc-pill",
        };
        let delta_row = match kpi.delta.as_deref() {
            Some(txt) => format!(
                "<div style=\"grid-row: 3;\"><span class=\"{pill_cls}\">{}</span></div>",
                escape_html(txt)
            ),
            None => String::new(),
        };
        cards.push_str(&format!(
            "<article class=\"tc-surface {span_cls}\"{tint_attr}><div class=\"tc-kpi-label\" style=\"grid-row: 1;\">{}</div><div class=\"tc-kpi-val\" style=\"grid-row: 2;\">{}</div>{delta_row}</article>",
            escape_html(&kpi.label),
            escape_html(&kpi.value)
        ));
    }

    let heading_html = match opt_str(slots, "title") {
        Some(t) => format!("<h2 class=\"tc-h2\">{}</h2>", escape_html(&t)),
        None => String::new(),
    };

    Ok(format!(
        "    <section class=\"tc-section-block\" id=\"sec-{sec_idx}\" data-testid=\"sec-{sec_idx}-kpi-grid\">{heading_html}<div class=\"tc-kpi-grid tc-cols-{cols}\">{cards}</div></section>"
    ))
}

fn render_feature_grid(
    sec_idx: usize,
    slots: &JsonValue,
    pack: &StylePack,
    contracts: &mut Vec<AppliedContract>,
) -> Result<String, String> {
    let items = slots
        .get("items")
        .and_then(JsonValue::as_array)
        .ok_or_else(|| format!("sections[{sec_idx}] (feature_grid) requires 'items' array"))?;
    if items.is_empty() {
        return Err(format!(
            "sections[{sec_idx}] (feature_grid) 'items' array cannot be empty"
        ));
    }

    struct FeatureItem {
        badge: Option<String>,
        title: String,
        body: String,
        meta: Option<String>,
    }

    let mut parsed = Vec::with_capacity(items.len());
    let mut any_badge = false;
    let mut any_meta = false;
    let mut max_title_chars = 0_usize;

    for (i_idx, item) in items.iter().enumerate() {
        let title = opt_str(item, "title").ok_or_else(|| {
            format!("sections[{sec_idx}] (feature_grid) items[{i_idx}] requires 'title'")
        })?;
        let body = opt_str(item, "body").ok_or_else(|| {
            format!("sections[{sec_idx}] (feature_grid) items[{i_idx}] requires 'body'")
        })?;
        let badge = opt_str(item, "badge");
        let meta = opt_str(item, "meta");
        if badge.is_some() {
            any_badge = true;
        }
        if meta.is_some() {
            any_meta = true;
        }
        max_title_chars = max_title_chars.max(title.chars().count());
        parsed.push(FeatureItem {
            badge,
            title,
            body,
            meta,
        });
    }

    let req_cols = slots
        .get("columns")
        .and_then(JsonValue::as_usize)
        .unwrap_or_else(|| parsed.len().clamp(1, 3))
        .clamp(1, 3);
    let mut cols = req_cols;
    if cols == 3 && max_title_chars > 28 {
        cols = 2;
        contracts.push(AppliedContract {
            section_index: sec_idx,
            component: "feature_grid".into(),
            rule: "auto_downgrade_3col_to_2col".into(),
            detail: format!("feature heading length {max_title_chars} chars > 28 threshold"),
        });
    }

    let row_count = 2 + usize::from(any_badge) + usize::from(any_meta);
    let span_cls = format!("tc-subcard tc-subcard--{row_count}");

    let mut cards = String::new();
    for (i_idx, feat) in parsed.iter().enumerate() {
        let tint_attr = card_tint_style(pack, i_idx);
        let mut inner = String::new();
        let title_row = 1 + usize::from(any_badge);
        let body_row = title_row + 1;
        let meta_row = body_row + 1;
        if let Some(b) = feat.badge.as_deref() {
            inner.push_str(&format!(
                "<div style=\"grid-row: 1;\"><span class=\"tc-pill\">{}</span></div>",
                escape_html(b)
            ));
        }
        inner.push_str(&format!(
            "<h3 class=\"tc-h3\" style=\"grid-row: {title_row};\">{}</h3><p class=\"tc-body\" style=\"grid-row: {body_row};\">{}</p>",
            escape_html(&feat.title),
            escape_html(&feat.body)
        ));
        if let Some(m) = feat.meta.as_deref() {
            inner.push_str(&format!(
                "<div class=\"tc-meta\" style=\"grid-row: {meta_row};\">{}</div>",
                escape_html(m)
            ));
        }
        cards.push_str(&format!(
            "<article class=\"tc-surface {span_cls}\"{tint_attr}>{inner}</article>"
        ));
    }

    let heading_html = match opt_str(slots, "title") {
        Some(t) => format!("<h2 class=\"tc-h2\">{}</h2>", escape_html(&t)),
        None => String::new(),
    };

    Ok(format!(
        "    <section class=\"tc-section-block\" id=\"sec-{sec_idx}\" data-testid=\"sec-{sec_idx}-feature-grid\">{heading_html}<div class=\"tc-feature-grid tc-cols-{cols}\">{cards}</div></section>"
    ))
}

fn render_record_list(
    sec_idx: usize,
    slots: &JsonValue,
    contracts: &mut Vec<AppliedContract>,
) -> Result<String, String> {
    let items = slots
        .get("items")
        .and_then(JsonValue::as_array)
        .ok_or_else(|| format!("sections[{sec_idx}] (record_list) requires 'items' array"))?;
    if items.is_empty() {
        return Err(format!(
            "sections[{sec_idx}] (record_list) 'items' array cannot be empty"
        ));
    }

    let mut stack_all = false;
    for item in items {
        for key in ["title", "subtitle", "value"] {
            if let Some(val) = opt_str(item, key) {
                if max_unbroken_token_chars(&val) > 36 || val.chars().count() > 88 {
                    stack_all = true;
                }
            }
        }
    }

    if stack_all {
        contracts.push(AppliedContract {
            section_index: sec_idx,
            component: "record_list".into(),
            rule: "auto_stack_long_token_records".into(),
            detail: "detected unbroken token >36 chars or >88-char field; switched record rows to 1-column anywhere-wrap stack".into(),
        });
    }

    let row_cls = if stack_all {
        "tc-record-row tc-record-row--stacked"
    } else {
        "tc-record-row"
    };

    let mut rows_html = String::new();
    for (i_idx, item) in items.iter().enumerate() {
        let title = opt_str(item, "title").ok_or_else(|| {
            format!("sections[{sec_idx}] (record_list) items[{i_idx}] requires 'title'")
        })?;
        let subtitle = opt_str(item, "subtitle");
        let tag = opt_str(item, "tag");
        let value = opt_str(item, "value");
        let action = opt_str(item, "action");

        let mut left = format!(
            "<div class=\"tc-record-title\">{}</div>",
            escape_html(&title)
        );
        if let Some(sub) = subtitle {
            left.push_str(&format!(
                "<div class=\"tc-meta tc-wrap-anywhere\">{}</div>",
                escape_html(&sub)
            ));
        }

        let mut right = String::new();
        if let Some(t) = tag {
            right.push_str(&format!(
                "<span class=\"tc-pill\">{}</span>",
                escape_html(&t)
            ));
        }
        if let Some(v) = value {
            right.push_str(&format!(
                "<span class=\"tc-record-val tc-wrap-anywhere\">{}</span>",
                escape_html(&v)
            ));
        }
        if let Some(act) = action {
            right.push_str(&format!(
                "<button type=\"button\" class=\"tc-btn tc-btn--secondary\">{}</button>",
                escape_html(&act)
            ));
        }

        let right_block = if right.is_empty() {
            String::new()
        } else {
            format!("<div class=\"tc-record-side\">{right}</div>")
        };

        rows_html.push_str(&format!(
            "<div class=\"{row_cls}\"><div class=\"tc-record-main\">{left}</div>{right_block}</div>"
        ));
    }

    let heading_html = match opt_str(slots, "title") {
        Some(t) => format!("<h2 class=\"tc-h2\">{}</h2>", escape_html(&t)),
        None => String::new(),
    };

    Ok(format!(
        "    <section class=\"tc-surface tc-stack-md\" id=\"sec-{sec_idx}\" data-testid=\"sec-{sec_idx}-record-list\">{heading_html}<div class=\"tc-record-list\">{rows_html}</div></section>"
    ))
}

fn format_table_cell(
    sec_idx: usize,
    r_idx: usize,
    c_idx: usize,
    val: &JsonValue,
) -> Result<String, String> {
    match val {
        JsonValue::Str(s) => Ok(s.trim().to_string()),
        JsonValue::Number(n) if n.is_finite() => {
            if *n == 0.0 {
                Ok("0".to_string())
            } else {
                Ok(format!("{n}"))
            }
        }
        JsonValue::Bool(b) => Ok(b.to_string()),
        _ => Err(format!(
            "sections[{sec_idx}] (data_table) rows[{r_idx}][{c_idx}] must be a string, number, or boolean"
        )),
    }
}

fn render_data_table(sec_idx: usize, slots: &JsonValue) -> Result<String, String> {
    let cols = slots
        .get("columns")
        .and_then(JsonValue::as_array)
        .ok_or_else(|| format!("sections[{sec_idx}] (data_table) requires 'columns' array"))?;
    if cols.len() < 2 || cols.len() > 6 {
        return Err(format!(
            "sections[{sec_idx}] (data_table) 'columns' must contain between 2 and 6 headers"
        ));
    }
    let rows = slots
        .get("rows")
        .and_then(JsonValue::as_array)
        .ok_or_else(|| format!("sections[{sec_idx}] (data_table) requires 'rows' array"))?;
    if rows.is_empty() {
        return Err(format!(
            "sections[{sec_idx}] (data_table) 'rows' array cannot be empty"
        ));
    }

    let col_count = cols.len();
    let mut headers = Vec::with_capacity(col_count);
    for (c_idx, col) in cols.iter().enumerate() {
        let label = col
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                format!(
                    "sections[{sec_idx}] (data_table) columns[{c_idx}] must be a non-empty string"
                )
            })?;
        headers.push(label.to_string());
    }

    let grid_cls = format!("tc-ledger-row tc-tcols-{col_count}");

    let mut body_rows = String::new();
    for (r_idx, row_val) in rows.iter().enumerate() {
        let cells = row_val.as_array().ok_or_else(|| {
            format!(
                "sections[{sec_idx}] (data_table) rows[{r_idx}] must be an array of {col_count} cells"
            )
        })?;
        if cells.len() != col_count {
            return Err(format!(
                "sections[{sec_idx}] (data_table) rows[{r_idx}] has {} cells, expected {col_count} matching 'columns'",
                cells.len()
            ));
        }
        let mut row_cells = String::new();
        for (c_idx, cell_val) in cells.iter().enumerate() {
            let cell_text = format_table_cell(sec_idx, r_idx, c_idx, cell_val)?;
            row_cells.push_str(&format!(
                "<div class=\"tc-ledger-cell\" role=\"cell\"><div class=\"tc-kpi-label tc-wrap-anywhere\">{}</div><div class=\"tc-ledger-td tc-wrap-anywhere\">{}</div></div>",
                escape_html(&headers[c_idx]),
                escape_html(&cell_text)
            ));
        }
        body_rows.push_str(&format!(
            "<div class=\"{grid_cls}\" role=\"row\">{row_cells}</div>"
        ));
    }

    let heading_html = match opt_str(slots, "title") {
        Some(t) => format!("<h2 class=\"tc-h2\">{}</h2>", escape_html(&t)),
        None => String::new(),
    };

    Ok(format!(
        "    <section id=\"sec-{sec_idx}\" class=\"tc-surface tc-stack-md\" data-testid=\"sec-{sec_idx}-data-table\">{heading_html}<div class=\"tc-ledger\" role=\"table\">{body_rows}</div></section>"
    ))
}

fn render_form_section(
    sec_idx: usize,
    slots: &JsonValue,
    contracts: &mut Vec<AppliedContract>,
) -> Result<String, String> {
    let fields = slots
        .get("fields")
        .and_then(JsonValue::as_array)
        .ok_or_else(|| format!("sections[{sec_idx}] (form_section) requires 'fields' array"))?;
    if fields.is_empty() {
        return Err(format!(
            "sections[{sec_idx}] (form_section) 'fields' array cannot be empty"
        ));
    }

    struct FormField {
        label: String,
        value: String,
        hint: Option<String>,
        multiline: bool,
    }

    let mut parsed = Vec::with_capacity(fields.len());
    let mut any_hint = false;

    for (f_idx, item) in fields.iter().enumerate() {
        let label = opt_str(item, "label").ok_or_else(|| {
            format!("sections[{sec_idx}] (form_section) fields[{f_idx}] requires 'label'")
        })?;
        let value = opt_str(item, "value").unwrap_or_default();
        let hint = opt_str(item, "hint");
        if hint.is_some() {
            any_hint = true;
        }
        let explicit_full = item
            .get("span_full")
            .and_then(JsonValue::as_bool)
            .unwrap_or(false);
        let needs_wrap = value.chars().count() > 32 || max_unbroken_token_chars(&value) > 24;
        if needs_wrap {
            contracts.push(AppliedContract {
                section_index: sec_idx,
                component: "form_section".into(),
                rule: "auto_multiline_textbox_for_long_value".into(),
                detail: format!(
                    "field '{}' value ({} chars) upgraded from <input> to full-span wrapping textbox to prevent mobile clip",
                    label,
                    value.chars().count()
                ),
            });
        }
        parsed.push(FormField {
            label,
            value,
            hint,
            multiline: explicit_full || needs_wrap,
        });
    }

    let mut fields_html = String::new();
    for (f_idx, f) in parsed.iter().enumerate() {
        let input_id = format!("tc-field-{sec_idx}-{f_idx}");
        if f.multiline {
            let hint_html = match f.hint.as_deref() {
                Some(h) => format!("<div class=\"tc-meta\">{}</div>", escape_html(h)),
                None => String::new(),
            };
            fields_html.push_str(&format!(
                "<div class=\"tc-field tc-field--full\"><label class=\"tc-label\" id=\"{input_id}-lbl\">{}</label><div class=\"tc-textbox tc-wrap-anywhere\" role=\"textbox\" aria-labelledby=\"{input_id}-lbl\" aria-readonly=\"true\">{}</div>{hint_html}</div>",
                escape_html(&f.label),
                escape_html(&f.value)
            ));
        } else {
            let span_cls = if any_hint {
                "tc-field tc-subcard--3"
            } else {
                "tc-field tc-subcard--2"
            };
            let hint_html = match f.hint.as_deref() {
                Some(h) => format!(
                    "<div class=\"tc-meta\" style=\"grid-row: 3;\">{}</div>",
                    escape_html(h)
                ),
                None => String::new(),
            };
            fields_html.push_str(&format!(
                "<div class=\"{span_cls}\"><label class=\"tc-label\" style=\"grid-row: 1;\" for=\"{input_id}\">{}</label><input id=\"{input_id}\" class=\"tc-input\" style=\"grid-row: 2;\" type=\"text\" value=\"{}\" readonly>{hint_html}</div>",
                escape_html(&f.label),
                escape_html(&f.value)
            ));
        }
    }

    let mut header = String::new();
    if let Some(t) = opt_str(slots, "title") {
        header.push_str(&format!("<h2 class=\"tc-h2\">{}</h2>", escape_html(&t)));
    }
    if let Some(desc) = opt_str(slots, "description") {
        header.push_str(&format!(
            "<p class=\"tc-body tc-measure\">{}</p>",
            escape_html(&desc)
        ));
    }

    let mut actions = String::new();
    if let Some(sub) = opt_str(slots, "submit_label") {
        actions.push_str(&format!(
            "<button type=\"button\" class=\"tc-btn tc-btn--primary\">{}</button>",
            escape_html(&sub)
        ));
    }
    if let Some(can) = opt_str(slots, "cancel_label") {
        actions.push_str(&format!(
            "<button type=\"button\" class=\"tc-btn tc-btn--secondary\">{}</button>",
            escape_html(&can)
        ));
    }
    let actions_block = if actions.is_empty() {
        String::new()
    } else {
        format!("<div class=\"tc-actions\">{actions}</div>")
    };

    Ok(format!(
        "    <section class=\"tc-surface tc-stack-md\" id=\"sec-{sec_idx}\" data-testid=\"sec-{sec_idx}-form-section\">{header}<div class=\"tc-form-grid\">{fields_html}</div>{actions_block}</section>"
    ))
}

fn render_key_value_panel(
    sec_idx: usize,
    slots: &JsonValue,
    contracts: &mut Vec<AppliedContract>,
) -> Result<String, String> {
    let items = slots
        .get("items")
        .and_then(JsonValue::as_array)
        .ok_or_else(|| format!("sections[{sec_idx}] (key_value_panel) requires 'items' array"))?;
    if items.is_empty() {
        return Err(format!(
            "sections[{sec_idx}] (key_value_panel) 'items' array cannot be empty"
        ));
    }

    let mut single_col = false;
    for item in items {
        if let Some(v) = opt_str(item, "value") {
            if v.chars().count() > 42 || max_unbroken_token_chars(&v) > 28 {
                single_col = true;
            }
        }
    }
    if single_col {
        contracts.push(AppliedContract {
            section_index: sec_idx,
            component: "key_value_panel".into(),
            rule: "auto_collapse_kv_to_1col".into(),
            detail: "detected >42-char or >28-char unbroken value; switched key_value_panel to 1-column stack".into(),
        });
    }

    let grid_cls = if single_col {
        "tc-kv-grid tc-kv-grid--1col"
    } else {
        "tc-kv-grid"
    };

    let mut entries_html = String::new();
    for (i_idx, item) in items.iter().enumerate() {
        let k = opt_str(item, "key").ok_or_else(|| {
            format!("sections[{sec_idx}] (key_value_panel) items[{i_idx}] requires 'key'")
        })?;
        let v = opt_str(item, "value").ok_or_else(|| {
            format!("sections[{sec_idx}] (key_value_panel) items[{i_idx}] requires 'value'")
        })?;
        let mono = item
            .get("mono")
            .and_then(JsonValue::as_bool)
            .unwrap_or(false);
        let val_cls = if mono {
            "tc-kv-val tc-mono tc-wrap-anywhere"
        } else {
            "tc-kv-val tc-wrap-anywhere"
        };
        entries_html.push_str(&format!(
            "<div class=\"tc-kv-item\"><div class=\"tc-kpi-label\">{}</div><div class=\"{val_cls}\">{}</div></div>",
            escape_html(&k),
            escape_html(&v)
        ));
    }

    let heading_html = match opt_str(slots, "title") {
        Some(t) => format!("<h2 class=\"tc-h2\">{}</h2>", escape_html(&t)),
        None => String::new(),
    };

    Ok(format!(
        "    <section class=\"tc-surface tc-stack-md\" id=\"sec-{sec_idx}\" data-testid=\"sec-{sec_idx}-key-value-panel\">{heading_html}<div class=\"{grid_cls}\">{entries_html}</div></section>"
    ))
}

fn render_step_timeline(sec_idx: usize, slots: &JsonValue) -> Result<String, String> {
    let steps = slots
        .get("steps")
        .and_then(JsonValue::as_array)
        .ok_or_else(|| format!("sections[{sec_idx}] (step_timeline) requires 'steps' array"))?;
    if steps.is_empty() {
        return Err(format!(
            "sections[{sec_idx}] (step_timeline) 'steps' array cannot be empty"
        ));
    }

    let mut rows = String::new();
    for (s_idx, item) in steps.iter().enumerate() {
        let step_num = opt_str(item, "step").unwrap_or_else(|| format!("{:02}", s_idx + 1));
        let title = opt_str(item, "title").ok_or_else(|| {
            format!("sections[{sec_idx}] (step_timeline) steps[{s_idx}] requires 'title'")
        })?;
        let detail = opt_str(item, "detail");
        let status = opt_str(item, "status");

        let mut mid = format!("<h3 class=\"tc-h3\">{}</h3>", escape_html(&title));
        if let Some(d) = detail {
            mid.push_str(&format!(
                "<p class=\"tc-body tc-measure\">{}</p>",
                escape_html(&d)
            ));
        }
        let status_html = match status {
            Some(st) => format!(
                "<div class=\"tc-step-status\"><span class=\"tc-pill\">{}</span></div>",
                escape_html(&st)
            ),
            None => String::new(),
        };
        rows.push_str(&format!(
            "<div class=\"tc-step-row\"><div class=\"tc-step-num\">{}</div><div class=\"tc-stack-xs\">{mid}</div>{status_html}</div>",
            escape_html(&step_num)
        ));
    }

    let heading_html = match opt_str(slots, "title") {
        Some(t) => format!("<h2 class=\"tc-h2\">{}</h2>", escape_html(&t)),
        None => String::new(),
    };

    Ok(format!(
        "    <section class=\"tc-surface tc-stack-md\" id=\"sec-{sec_idx}\" data-testid=\"sec-{sec_idx}-step-timeline\">{heading_html}<div class=\"tc-step-list\">{rows}</div></section>"
    ))
}

fn render_callout_footer(sec_idx: usize, slots: &JsonValue) -> Result<String, String> {
    let title = req_str(sec_idx, "callout_footer", slots, "title")?;
    let body = opt_str(slots, "body");
    let primary = opt_str(slots, "primary_action");
    let secondary = opt_str(slots, "secondary_action");
    let meta = opt_str(slots, "meta");

    let mut copy = format!("<h2 class=\"tc-h2\">{}</h2>", escape_html(&title));
    if let Some(b) = body {
        copy.push_str(&format!(
            "<p class=\"tc-body tc-measure\">{}</p>",
            escape_html(&b)
        ));
    }
    if let Some(m) = meta {
        copy.push_str(&format!("<div class=\"tc-meta\">{}</div>", escape_html(&m)));
    }

    let mut actions = String::new();
    if let Some(p) = primary {
        actions.push_str(&format!(
            "<button type=\"button\" class=\"tc-btn tc-btn--primary\">{}</button>",
            escape_html(&p)
        ));
    }
    if let Some(s) = secondary {
        actions.push_str(&format!(
            "<button type=\"button\" class=\"tc-btn tc-btn--secondary\">{}</button>",
            escape_html(&s)
        ));
    }

    if actions.is_empty() {
        Ok(format!(
            "    <footer class=\"tc-surface tc-callout tc-callout--single\" id=\"sec-{sec_idx}\" data-testid=\"sec-{sec_idx}-callout-footer\"><div class=\"tc-stack-xs\">{copy}</div></footer>"
        ))
    } else {
        Ok(format!(
            "    <footer class=\"tc-surface tc-callout\" id=\"sec-{sec_idx}\" data-testid=\"sec-{sec_idx}-callout-footer\"><div class=\"tc-stack-xs\">{copy}</div><div class=\"tc-actions\">{actions}</div></footer>"
        ))
    }
}

fn build_stylesheet(pack: &StylePack) -> String {
    let ctrl_transform = if pack.uppercase_controls {
        "uppercase"
    } else {
        "none"
    };
    let ctrl_tracking = if pack.uppercase_controls {
        "0.06em"
    } else {
        "normal"
    };

    let surface_rules = match pack.archetype {
        LayoutArchetype::EditorialRuled => {
            "background: transparent;\n      border: none;\n      border-top: var(--tc-rule-w) solid var(--tc-border);\n      border-radius: 0;\n      box-shadow: none;\n      padding: 20px 0 0 0;"
        }
        LayoutArchetype::SeamlessFluid => {
            "background: var(--tc-surface);\n      border: none;\n      border-radius: var(--tc-radius-card);\n      box-shadow: var(--tc-shadow);\n      padding: var(--tc-card-pad);"
        }
        _ => {
            "background: var(--tc-surface);\n      border: var(--tc-border-w) solid var(--tc-border);\n      border-radius: var(--tc-radius-card);\n      box-shadow: var(--tc-shadow);\n      padding: var(--tc-card-pad);"
        }
    };

    let subcard_extra = if pack.archetype == LayoutArchetype::EditorialRuled {
        "border-top: 1px solid var(--tc-border); padding: 16px 0 0 0;"
    } else {
        ""
    };

    let record_item_rules = match pack.archetype {
        LayoutArchetype::SeamlessFluid => {
            "background: var(--tc-surface-alt); border: none; border-radius: 16px; padding: 16px;"
        }
        LayoutArchetype::EditorialRuled => {
            "background: transparent; border: none; border-top: 1px solid var(--tc-border); border-radius: 0; padding: 16px 0 0 0;"
        }
        _ => {
            "background: var(--tc-surface-alt); border: var(--tc-border-w) solid var(--tc-border); border-radius: var(--tc-radius-ctrl); padding: 16px;"
        }
    };

    format!(
        r#"    :root {{
      --tc-bg: {bg};
      --tc-surface: {surface};
      --tc-surface-alt: {surface_alt};
      --tc-text: {text};
      --tc-muted: {muted};
      --tc-border: {border};
      --tc-primary-bg: {primary_bg};
      --tc-primary-fg: {primary_fg};
      --tc-secondary-bg: {secondary_bg};
      --tc-secondary-fg: {secondary_fg};
      --tc-banner-bg: {banner_bg};
      --tc-banner-fg: {banner_fg};
      --tc-banner-accent: {banner_accent};
      --tc-ok-bg: {ok_bg};
      --tc-ok-fg: {ok_fg};
      --tc-warn-bg: {warn_bg};
      --tc-warn-fg: {warn_fg};
      --tc-danger-bg: {danger_bg};
      --tc-danger-fg: {danger_fg};
      --tc-border-w: {border_px}px;
      --tc-rule-w: {rule_px}px;
      --tc-radius-card: {radius_card_px}px;
      --tc-radius-ctrl: {radius_control_px}px;
      --tc-radius-pill: {radius_pill_px}px;
      --tc-shell-max: {shell_max_width_px}px;
      --tc-shell-pad: {shell_pad_px}px;
      --tc-section-gap: {section_gap_px}px;
      --tc-card-pad: {card_pad_px}px;
      --tc-ctrl-h: {min_control_height_px}px;
      --tc-shadow: {shadow};
      --tc-font-body: {font_body};
      --tc-font-heading: {font_heading};
      --tc-font-mono: {font_mono};
    }}
    *, *::before, *::after {{ box-sizing: border-box; }}
    html, body {{
      margin: 0;
      padding: 0;
      background: var(--tc-bg);
      color: var(--tc-text);
      font-family: var(--tc-font-body);
      font-size: 14px;
      line-height: 20px;
      -webkit-text-size-adjust: 100%;
    }}
    h1, h2, h3, p {{ margin: 0; }}
    .tc-h1 {{
      font-family: var(--tc-font-heading);
      font-size: 28px;
      line-height: 40px;
      font-weight: 700;
      max-width: 680px;
      color: var(--tc-text);
    }}
    .tc-h2 {{
      font-family: var(--tc-font-heading);
      font-size: 20px;
      line-height: 28px;
      font-weight: 700;
      max-width: 680px;
      color: var(--tc-text);
    }}
    .tc-h3 {{
      font-family: var(--tc-font-heading);
      font-size: 16px;
      line-height: 24px;
      font-weight: 700;
      color: var(--tc-text);
    }}
    .tc-lead {{
      font-size: 16px;
      line-height: 24px;
      max-width: 680px;
      color: var(--tc-muted);
    }}
    .tc-body {{
      font-size: 14px;
      line-height: 20px;
      color: var(--tc-text);
    }}
    .tc-measure {{ max-width: 720px; }}
    .tc-meta {{
      font-size: 12px;
      line-height: 16px;
      color: var(--tc-muted);
    }}
    .tc-kicker {{
      font-size: 12px;
      line-height: 16px;
      font-weight: 700;
      letter-spacing: 0.04em;
      text-transform: uppercase;
    }}
    .tc-mono {{ font-family: var(--tc-font-mono); }}
    .tc-wrap-anywhere {{
      overflow-wrap: anywhere;
      word-break: break-word;
    }}
    .tc-topbar {{
      width: 100%;
      background: var(--tc-surface);
      border-bottom: var(--tc-rule-w) solid var(--tc-border);
    }}
    .tc-topbar-inner {{
      width: 100%;
      max-width: var(--tc-shell-max);
      margin: 0 auto;
      padding: 12px var(--tc-shell-pad);
      display: grid;
      grid-template-columns: minmax(0, 1fr) auto;
      gap: 16px;
      align-items: center;
    }}
    .tc-nav-card {{
      display: grid;
      grid-template-columns: minmax(0, 1fr) auto;
      gap: 16px;
      align-items: center;
    }}
    .tc-brand-row {{
      display: flex;
      flex-wrap: wrap;
      align-items: center;
      gap: 12px;
      min-width: 0;
    }}
    .tc-brand-title {{
      display: inline-flex;
      align-items: center;
      min-height: var(--tc-ctrl-h);
      font-family: var(--tc-font-heading);
      font-size: 16px;
      line-height: 24px;
      font-weight: 700;
    }}
    .tc-nav-actions {{
      display: flex;
      flex-wrap: wrap;
      align-items: center;
      gap: 8px;
    }}
    .tc-nav-link {{
      display: inline-flex;
      align-items: center;
      justify-content: center;
      min-height: var(--tc-ctrl-h);
      padding: 8px 16px;
      font-size: 14px;
      line-height: 20px;
      font-weight: 600;
      color: var(--tc-text);
      text-decoration: none;
      border-radius: var(--tc-radius-ctrl);
      background: transparent;
    }}
    .tc-nav-link--active {{
      background: var(--tc-secondary-bg);
      color: var(--tc-secondary-fg);
    }}
    .tc-shell {{
      width: 100%;
      max-width: var(--tc-shell-max);
      margin: 0 auto;
      padding: var(--tc-shell-pad);
      display: grid;
      grid-template-columns: minmax(0, 1fr);
      gap: var(--tc-section-gap);
    }}
    .tc-surface {{
      {surface_rules}
    }}
    .tc-section-block {{
      display: grid;
      grid-template-columns: minmax(0, 1fr);
      gap: 16px;
    }}
    .tc-stack-md {{
      display: grid;
      grid-template-columns: minmax(0, 1fr);
      gap: 16px;
    }}
    .tc-stack-sm {{
      display: grid;
      grid-template-columns: minmax(0, 1fr);
      gap: 12px;
    }}
    .tc-stack-xs {{
      display: grid;
      grid-template-columns: minmax(0, 1fr);
      gap: 8px;
      min-width: 0;
    }}
    .tc-hero {{
      display: grid;
      grid-template-columns: minmax(0, 1fr);
      gap: 16px;
    }}
    .tc-hero--single {{
      grid-template-columns: minmax(0, 1fr);
    }}
    .tc-hero--alt {{
      background: var(--tc-surface-alt);
    }}
    .tc-actions {{
      display: flex;
      flex-wrap: wrap;
      align-items: center;
      gap: 12px;
    }}
    .tc-btn {{
      display: inline-flex;
      align-items: center;
      justify-content: center;
      min-height: var(--tc-ctrl-h);
      padding: 8px 20px;
      font-family: inherit;
      font-size: 14px;
      line-height: 20px;
      font-weight: 700;
      text-transform: {ctrl_transform};
      letter-spacing: {ctrl_tracking};
      border-radius: var(--tc-radius-ctrl);
      border: var(--tc-border-w) solid var(--tc-border);
      cursor: pointer;
      text-decoration: none;
    }}
    .tc-btn--primary {{
      background: var(--tc-primary-bg);
      color: var(--tc-primary-fg);
      border-color: var(--tc-primary-bg);
    }}
    body[data-archetype="bento-pop"] .tc-btn--primary {{
      border-color: var(--tc-border);
      box-shadow: var(--tc-shadow);
    }}
    .tc-btn--secondary {{
      background: var(--tc-secondary-bg);
      color: var(--tc-secondary-fg);
    }}
    .tc-pill {{
      display: inline-flex;
      align-items: center;
      padding: 4px 12px;
      font-size: 12px;
      line-height: 16px;
      font-weight: 700;
      border-radius: var(--tc-radius-pill);
      background: var(--tc-secondary-bg);
      color: var(--tc-secondary-fg);
      border: var(--tc-border-w) solid var(--tc-border);
    }}
    .tc-pill--ok {{
      background: var(--tc-ok-bg);
      color: var(--tc-ok-fg);
    }}
    .tc-pill--warn {{
      background: var(--tc-warn-bg);
      color: var(--tc-warn-fg);
    }}
    .tc-pill--danger {{
      background: var(--tc-danger-bg);
      color: var(--tc-danger-fg);
    }}
    .tc-banner {{
      padding: 16px 20px;
      border-radius: var(--tc-radius-card);
      border: var(--tc-border-w) solid var(--tc-border);
      background: var(--tc-banner-bg);
      color: var(--tc-banner-fg);
      box-shadow: inset 4px 0 0 0 var(--tc-banner-accent);
      display: grid;
      grid-template-columns: minmax(0, 1fr);
      gap: 8px;
    }}
    .tc-banner .tc-body {{ color: inherit; }}
    .tc-banner--ok {{
      background: var(--tc-ok-bg);
      color: var(--tc-ok-fg);
      box-shadow: inset 4px 0 0 0 var(--tc-ok-fg);
    }}
    .tc-banner--warn {{
      background: var(--tc-warn-bg);
      color: var(--tc-warn-fg);
      box-shadow: inset 4px 0 0 0 var(--tc-warn-fg);
    }}
    .tc-banner--danger {{
      background: var(--tc-danger-bg);
      color: var(--tc-danger-fg);
      box-shadow: inset 4px 0 0 0 var(--tc-danger-fg);
    }}
    .tc-banner-title {{
      font-size: 16px;
      line-height: 24px;
      font-weight: 700;
      max-width: 720px;
    }}
    .tc-toolbar {{
      display: flex;
      flex-wrap: wrap;
      align-items: center;
      gap: 8px;
    }}
    .tc-search-box {{
      display: flex;
      align-items: center;
      flex: 1 1 220px;
      min-width: 180px;
      min-height: var(--tc-ctrl-h);
      padding: 8px 16px;
      font-size: 14px;
      line-height: 20px;
      background: var(--tc-surface-alt);
      color: var(--tc-text);
      border: var(--tc-border-w) solid var(--tc-border);
      border-radius: var(--tc-radius-ctrl);
      overflow-wrap: anywhere;
    }}
    .tc-kpi-grid, .tc-feature-grid {{
      display: grid;
      column-gap: 16px;
      row-gap: 16px;
    }}
    .tc-cols-1 {{ grid-template-columns: minmax(0, 1fr); }}
    .tc-cols-2 {{ grid-template-columns: repeat(2, minmax(0, 1fr)); }}
    .tc-cols-3 {{ grid-template-columns: repeat(3, minmax(0, 1fr)); }}
    .tc-cols-4 {{ grid-template-columns: repeat(4, minmax(0, 1fr)); }}
    .tc-subcard {{
      display: grid;
      align-items: stretch;
      min-width: 0;
      {subcard_extra}
    }}
    .tc-subcard--2 {{
      grid-row: span 2;
      grid-template-rows: subgrid;
      row-gap: 8px;
    }}
    .tc-subcard--3 {{
      grid-row: span 3;
      grid-template-rows: subgrid;
      row-gap: 8px;
    }}
    .tc-subcard--4 {{
      grid-row: span 4;
      grid-template-rows: subgrid;
      row-gap: 8px;
    }}
    .tc-kpi-label {{
      font-size: 12px;
      line-height: 16px;
      font-weight: 600;
      color: var(--tc-muted);
    }}
    .tc-kpi-val {{
      font-family: var(--tc-font-heading);
      font-size: 24px;
      line-height: 32px;
      font-weight: 700;
      font-variant-numeric: tabular-nums;
      color: var(--tc-text);
      overflow-wrap: anywhere;
    }}
    .tc-record-list {{
      display: grid;
      grid-template-columns: minmax(0, 1fr);
      gap: 12px;
    }}
    .tc-record-row {{
      display: grid;
      grid-template-columns: minmax(0, 1fr) auto;
      gap: 16px;
      align-items: center;
      {record_item_rules}
    }}
    .tc-record-row--stacked {{
      grid-template-columns: minmax(0, 1fr);
    }}
    .tc-record-main {{
      display: grid;
      grid-template-columns: minmax(0, 1fr);
      gap: 4px;
      min-width: 0;
      max-width: 720px;
    }}
    .tc-record-title {{
      font-size: 14px;
      line-height: 20px;
      font-weight: 700;
      overflow-wrap: anywhere;
    }}
    .tc-record-side {{
      display: flex;
      flex-wrap: wrap;
      align-items: center;
      gap: 8px;
    }}
    .tc-record-val {{
      font-size: 14px;
      line-height: 20px;
      font-weight: 700;
      font-variant-numeric: tabular-nums;
    }}
    .tc-ledger {{
      display: grid;
      grid-template-columns: minmax(0, 1fr);
      gap: 8px;
      width: 100%;
    }}
    .tc-ledger-row {{
      display: grid;
      column-gap: 12px;
      row-gap: 12px;
      padding: 12px 16px;
      background: var(--tc-surface-alt);
      border-radius: var(--tc-radius-ctrl);
      align-items: start;
    }}
    .tc-ledger-cell {{
      display: grid;
      grid-template-columns: minmax(0, 1fr);
      gap: 4px;
      min-width: 0;
    }}
    .tc-tcols-2 {{ grid-template-columns: repeat(2, minmax(0, 1fr)); }}
    .tc-tcols-3 {{ grid-template-columns: repeat(3, minmax(0, 1fr)); }}
    .tc-tcols-4 {{ grid-template-columns: repeat(4, minmax(0, 1fr)); }}
    .tc-tcols-5 {{ grid-template-columns: repeat(5, minmax(0, 1fr)); }}
    .tc-tcols-6 {{ grid-template-columns: repeat(6, minmax(0, 1fr)); }}
    .tc-ledger-th {{
      font-size: 12px;
      line-height: 16px;
      font-weight: 700;
      color: var(--tc-muted);
      min-width: 0;
    }}
    .tc-ledger-td {{
      font-size: 14px;
      line-height: 20px;
      color: var(--tc-text);
      min-width: 0;
    }}
    .tc-form-grid {{
      display: grid;
      grid-template-columns: repeat(2, minmax(0, 1fr));
      column-gap: 16px;
      row-gap: 16px;
    }}
    .tc-field {{
      display: grid;
      min-width: 0;
    }}
    .tc-field--full {{
      grid-column: 1 / -1;
      grid-row: auto;
      grid-template-rows: none;
      row-gap: 8px;
    }}
    .tc-label {{
      font-size: 14px;
      line-height: 20px;
      font-weight: 700;
      color: var(--tc-text);
    }}
    .tc-input, .tc-textbox {{
      width: 100%;
      min-height: var(--tc-ctrl-h);
      padding: 8px 16px;
      font-family: inherit;
      font-size: 14px;
      line-height: 20px;
      color: var(--tc-text);
      background: var(--tc-surface-alt);
      border: var(--tc-border-w) solid var(--tc-border);
      border-radius: var(--tc-radius-ctrl);
    }}
    .tc-textbox {{
      display: flex;
      align-items: center;
      padding: 12px 16px;
      max-width: 720px;
    }}
    .tc-kv-grid {{
      display: grid;
      grid-template-columns: repeat(2, minmax(0, 1fr));
      column-gap: 16px;
      row-gap: 12px;
    }}
    .tc-kv-grid--1col {{
      grid-template-columns: minmax(0, 1fr);
    }}
    .tc-kv-item {{
      padding: 12px 16px;
      background: var(--tc-surface-alt);
      border-radius: var(--tc-radius-ctrl);
      display: grid;
      grid-template-columns: minmax(0, 1fr);
      gap: 4px;
      min-width: 0;
    }}
    .tc-kv-val {{
      font-size: 14px;
      line-height: 20px;
      font-weight: 600;
    }}
    .tc-step-list {{
      display: grid;
      grid-template-columns: minmax(0, 1fr);
      gap: 12px;
    }}
    .tc-step-row {{
      display: grid;
      grid-template-columns: auto minmax(0, 1fr) auto;
      gap: 16px;
      align-items: start;
      {record_item_rules}
    }}
    .tc-step-num {{
      display: inline-flex;
      align-items: center;
      justify-content: center;
      min-width: 32px;
      height: 32px;
      padding: 0 8px;
      font-size: 12px;
      line-height: 16px;
      font-weight: 700;
      border-radius: var(--tc-radius-pill);
      background: var(--tc-primary-bg);
      color: var(--tc-primary-fg);
    }}
    .tc-callout {{
      display: grid;
      grid-template-columns: minmax(0, 1fr);
      gap: 16px;
    }}
    .tc-callout--single {{
      grid-template-columns: minmax(0, 1fr);
    }}
    @media (max-width: 900px) {{
      .tc-cols-4 {{ grid-template-columns: repeat(2, minmax(0, 1fr)); }}
      .tc-cols-3 {{ grid-template-columns: repeat(2, minmax(0, 1fr)); }}
    }}
    @media (max-width: 820px) {{
      .tc-topbar-inner,
      .tc-nav-card,
      .tc-hero,
      .tc-callout {{
        grid-template-columns: minmax(0, 1fr);
        gap: 12px;
      }}
    }}
    @media (max-width: 640px) {{
      .tc-topbar-inner {{ padding: 12px 16px; }}
      .tc-shell {{
        padding: 16px;
        gap: 16px;
      }}
      .tc-nav-actions,
      .tc-toolbar {{
        display: grid;
        grid-template-columns: repeat(2, minmax(0, 1fr));
        gap: 8px;
      }}
      .tc-search-box {{
        grid-column: 1 / -1;
      }}
      .tc-tcols-3,
      .tc-tcols-4,
      .tc-tcols-5,
      .tc-tcols-6 {{
        grid-template-columns: repeat(2, minmax(0, 1fr));
      }}
      .tc-cols-2,
      .tc-cols-3,
      .tc-cols-4,
      .tc-form-grid,
      .tc-kv-grid,
      .tc-record-row {{
        grid-template-columns: minmax(0, 1fr);
      }}
      .tc-step-row {{
        grid-template-columns: auto minmax(0, 1fr);
      }}
      .tc-step-status {{
        grid-column: 2;
      }}
      .tc-subcard--2,
      .tc-subcard--3,
      .tc-subcard--4 {{
        grid-row: auto;
        grid-template-rows: none;
        row-gap: 8px;
      }}
      .tc-subcard--2 > *,
      .tc-subcard--3 > *,
      .tc-subcard--4 > * {{
        grid-row: auto !important;
      }}
    }}"#,
        bg = pack.bg,
        surface = pack.surface,
        surface_alt = pack.surface_alt,
        text = pack.text,
        muted = pack.muted,
        border = pack.border,
        primary_bg = pack.primary_bg,
        primary_fg = pack.primary_fg,
        secondary_bg = pack.secondary_bg,
        secondary_fg = pack.secondary_fg,
        banner_bg = pack.banner_bg,
        banner_fg = pack.banner_fg,
        banner_accent = pack.banner_accent,
        ok_bg = pack.ok_bg,
        ok_fg = pack.ok_fg,
        warn_bg = pack.warn_bg,
        warn_fg = pack.warn_fg,
        danger_bg = pack.danger_bg,
        danger_fg = pack.danger_fg,
        border_px = pack.border_px,
        rule_px = pack.rule_px,
        radius_card_px = pack.radius_card_px,
        radius_control_px = pack.radius_control_px,
        radius_pill_px = pack.radius_pill_px,
        shell_max_width_px = pack.shell_max_width_px,
        shell_pad_px = pack.shell_pad_px,
        section_gap_px = pack.section_gap_px,
        card_pad_px = pack.card_pad_px,
        min_control_height_px = pack.min_control_height_px,
        shadow = pack.shadow,
        font_body = pack.font_body,
        font_heading = pack.font_heading,
        font_mono = pack.font_mono,
        ctrl_transform = ctrl_transform,
        ctrl_tracking = ctrl_tracking,
        surface_rules = surface_rules,
        subcard_extra = subcard_extra,
        record_item_rules = record_item_rules,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use packs::{builtin_style_packs, validate_style_pack};

    #[test]
    fn all_ten_builtin_mit_style_packs_pass_regulation_validator() {
        let packs = builtin_style_packs();
        assert_eq!(packs.len(), 10);
        for pack in &packs {
            assert_eq!(pack.license, "MIT");
            if let Err(errs) = validate_style_pack(pack) {
                panic!("builtin pack '{}' failed regulation: {:?}", pack.id, errs);
            }
        }
    }

    #[test]
    fn tag_switching_transforms_layout_archetype_on_identical_json_spec() {
        let spec = r#"{
            "title": "Unified Tag Switch Demo",
            "sections": [
                {"component": "top_nav", "slots": {"brand": "Trench Studio", "cta": "Deploy"}},
                {"component": "hero_header", "slots": {"title": "Zero-Prose Regulated UI"}},
                {"component": "kpi_grid", "slots": {"items": [
                    {"label": "Gate Score", "value": "1.00", "delta": "+0.84", "tone": "ok"},
                    {"label": "Fault Count", "value": "0", "delta": "-14", "tone": "ok"}
                ]}}
            ]
        }"#;

        let pop_doc = compose_from_json_str(
            spec,
            &ComposeOptions {
                pack_override: None,
                tag_override: Some("pop".into()),
            },
        )
        .expect("pop compose");
        assert_eq!(pop_doc.pack.id, "neobrutal-pop");
        assert_eq!(pop_doc.pack.archetype, LayoutArchetype::BentoPop);
        assert!(pop_doc.html.contains("data-archetype=\"bento-pop\""));

        let seamless_doc = compose_from_json_str(
            spec,
            &ComposeOptions {
                pack_override: None,
                tag_override: Some("seamless".into()),
            },
        )
        .expect("seamless compose");
        assert_eq!(seamless_doc.pack.id, "seamless-fluid");
        assert_eq!(seamless_doc.pack.archetype, LayoutArchetype::SeamlessFluid);
        assert!(seamless_doc
            .html
            .contains("data-archetype=\"seamless-fluid\""));

        let editorial_doc = compose_from_json_str(
            spec,
            &ComposeOptions {
                pack_override: None,
                tag_override: Some("editorial".into()),
            },
        )
        .expect("editorial compose");
        assert_eq!(editorial_doc.pack.id, "tufte-editorial");
        assert_eq!(
            editorial_doc.pack.archetype,
            LayoutArchetype::EditorialRuled
        );
        assert!(editorial_doc
            .html
            .contains("border-top: var(--tc-rule-w) solid var(--tc-border);"));
    }

    #[test]
    fn custom_pack_validator_rejects_low_contrast_off_grid_and_sub_44px_controls() {
        let low_contrast = r##"{
            "pack": "dads-civic-jp",
            "custom_pack": {"primary_bg": "#eeeeee", "primary_fg": "#ffffff"},
            "sections": [{"component": "hero_header", "slots": {"title": "Bad Contrast"}}]
        }"##;
        let err1 = compose_from_json_str(low_contrast, &ComposeOptions::default())
            .expect_err("must reject low contrast");
        assert!(err1.contains("WCAG AA contrast violation"));

        let off_grid = r#"{
            "pack": "dads-civic-jp",
            "custom_pack": {"card_pad_px": 19},
            "sections": [{"component": "hero_header", "slots": {"title": "Off Grid"}}]
        }"#;
        let err2 = compose_from_json_str(off_grid, &ComposeOptions::default())
            .expect_err("must reject off-4px-grid padding");
        assert!(err2.contains("card_pad_px=19"));

        let tiny_hit = r#"{
            "pack": "dads-civic-jp",
            "custom_pack": {"min_control_height_px": 32},
            "sections": [{"component": "hero_header", "slots": {"title": "Tiny Button"}}]
        }"#;
        let err3 = compose_from_json_str(tiny_hit, &ComposeOptions::default())
            .expect_err("must reject <44px hit target");
        assert!(err3.contains("min_control_height_px=32"));
    }

    #[test]
    fn enforces_zero_prose_escaping_and_triggers_automatic_slot_contracts() {
        let raw_inject = r#"{
            "raw_html": "<div>slop</div>",
            "sections": [{"component": "hero_header", "slots": {"title": "x"}}]
        }"#;
        assert!(
            compose_from_json_str(raw_inject, &ComposeOptions::default())
                .expect_err("reject raw_html")
                .contains("zero-prose violation")
        );

        let stress_spec = r#"{
            "tag": "dense-ops",
            "sections": [
                {"component": "hero_header", "slots": {"title": "Safe <script>alert(1)</script> Title"}},
                {"component": "kpi_grid", "slots": {"items": [
                    {"label": "Extremely Long Enterprise Metric Label", "value": "¥128,450,900"},
                    {"label": "Latency", "value": "1.2ms"},
                    {"label": "Uptime", "value": "99.99%"},
                    {"label": "Regions", "value": "14"}
                ]}},
                {"component": "record_list", "slots": {"items": [
                    {"title": "IAM Role", "subtitle": "arn:aws:iam::123456789012:role/production-trench-spatial-verifier-worker"}
                ]}},
                {"component": "form_section", "slots": {"fields": [
                    {"label": "Webhook", "value": "https://hooks.example.internal/services/T00000000/B00000000/XXXXXXXXXXXXXXXXXXXXXXXX"}
                ]}}
            ]
        }"#;

        let doc =
            compose_from_json_str(stress_spec, &ComposeOptions::default()).expect("stress compose");
        assert!(!doc.html.contains("<script>alert(1)</script>"));
        assert!(doc.html.contains("&lt;script&gt;alert(1)&lt;/script&gt;"));
        assert_eq!(doc.applied_contracts.len(), 3);
        assert!(doc.html.contains("role=\"textbox\""));
    }

    #[test]
    fn nav_links_resolve_to_existing_section_ids_and_optional_slots_never_fabricate_text() {
        let spec = r#"{
            "sections": [
                {"component": "top_nav", "slots": {"brand": "Brand", "links": ["Hero", "Metrics", "Table"]}},
                {"component": "hero_header", "slots": {"title": "Heading"}},
                {"component": "kpi_grid", "slots": {"items": [
                    {"label": "Sales", "value": "100", "delta": "+10%"},
                    {"label": "Error Rate", "value": "0.01%"}
                ]}},
                {"component": "feature_grid", "slots": {"items": [
                    {"badge": "NEW", "title": "Feature A", "body": "Desc A", "meta": "v1"},
                    {"title": "Feature B", "body": "Desc B"}
                ]}},
                {"component": "data_table", "slots": {
                    "columns": ["Item", "Stock", "Active"],
                    "rows": [["Pen", 24, true]]
                }}
            ]
        }"#;
        let doc = compose_from_json_str(spec, &ComposeOptions::default()).expect("compose");
        assert!(doc.html.contains(r##"href="#sec-1""##));
        assert!(doc.html.contains(r##"href="#sec-2""##));
        assert!(doc.html.contains(r##"href="#sec-3""##));
        assert!(doc.html.contains(r##"id="sec-1""##));
        assert!(doc.html.contains(r##"id="sec-2""##));
        assert!(doc.html.contains(r##"id="sec-3""##));
        assert!(!doc.html.contains("Stable"));
        assert!(!doc.html.contains("Module"));
        assert!(!doc.html.contains("Verified"));
        assert!(doc.html.contains(">24<"));
        assert!(doc.html.contains(">true<"));

        let bad_table = r#"{
            "sections": [
                {"component": "data_table", "slots": {
                    "columns": ["A", "B"],
                    "rows": [["only_one"]]
                }}
            ]
        }"#;
        assert!(compose_from_json_str(bad_table, &ComposeOptions::default()).is_err());

        let semitransparent_custom = r##"{
            "custom_pack": {"primary_bg": "#ffffff", "primary_fg": "rgba(0, 0, 0, 0.99)"},
            "sections": [{"component": "hero_header", "slots": {"title": "AlphaCheck"}}]
        }"##;
        assert!(
            compose_from_json_str(semitransparent_custom, &ComposeOptions::default())
                .expect_err("must reject alpha 0.99")
                .contains("alpha == 1.0")
        );
    }
}
