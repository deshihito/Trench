use crate::ir::Rgba;
use crate::json::JsonValue;

const WCAG_AA_NORMAL_MIN: f64 = 4.5;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayoutArchetype {
    CardGrid,
    BentoPop,
    SeamlessFluid,
    EditorialRuled,
    DenseConsole,
}

impl LayoutArchetype {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::CardGrid => "card-grid",
            Self::BentoPop => "bento-pop",
            Self::SeamlessFluid => "seamless-fluid",
            Self::EditorialRuled => "editorial-ruled",
            Self::DenseConsole => "dense-console",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match normalize_token(raw).as_str() {
            "card-grid" | "card" | "standard" => Some(Self::CardGrid),
            "bento-pop" | "bento" | "pop" => Some(Self::BentoPop),
            "seamless-fluid" | "seamless" | "fluid" => Some(Self::SeamlessFluid),
            "editorial-ruled" | "editorial" | "ruled" => Some(Self::EditorialRuled),
            "dense-console" | "dense" | "console" | "tui" => Some(Self::DenseConsole),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct StylePack {
    pub id: String,
    pub name: String,
    pub archetype: LayoutArchetype,
    pub tags: Vec<String>,
    pub source_repo: String,
    pub license: String,
    pub description: String,
    pub bg: String,
    pub surface: String,
    pub surface_alt: String,
    pub text: String,
    pub muted: String,
    pub border: String,
    pub primary_bg: String,
    pub primary_fg: String,
    pub secondary_bg: String,
    pub secondary_fg: String,
    pub banner_bg: String,
    pub banner_fg: String,
    pub banner_accent: String,
    pub ok_bg: String,
    pub ok_fg: String,
    pub warn_bg: String,
    pub warn_fg: String,
    pub danger_bg: String,
    pub danger_fg: String,
    pub card_tints: Vec<String>,
    pub border_px: u32,
    pub rule_px: u32,
    pub radius_card_px: u32,
    pub radius_control_px: u32,
    pub radius_pill_px: u32,
    pub shell_max_width_px: u32,
    pub shell_pad_px: u32,
    pub section_gap_px: u32,
    pub card_pad_px: u32,
    pub min_control_height_px: u32,
    pub uppercase_controls: bool,
    pub shadow: String,
    pub font_body: String,
    pub font_heading: String,
    pub font_mono: String,
}

impl StylePack {
    pub fn to_catalog_json(&self) -> JsonValue {
        JsonValue::Object(vec![
            ("id".into(), JsonValue::Str(self.id.clone())),
            ("name".into(), JsonValue::Str(self.name.clone())),
            (
                "archetype".into(),
                JsonValue::Str(self.archetype.as_str().to_string()),
            ),
            (
                "tags".into(),
                JsonValue::Array(self.tags.iter().cloned().map(JsonValue::Str).collect()),
            ),
            (
                "source_repo".into(),
                JsonValue::Str(self.source_repo.clone()),
            ),
            ("license".into(), JsonValue::Str(self.license.clone())),
            (
                "description".into(),
                JsonValue::Str(self.description.clone()),
            ),
        ])
    }
}

pub fn normalize_token(raw: &str) -> String {
    raw.trim().to_ascii_lowercase().replace('_', "-")
}

pub fn builtin_style_packs() -> Vec<StylePack> {
    let sans =
        "system-ui, -apple-system, \"Segoe UI\", \"Hiragino Sans\", \"Noto Sans JP\", sans-serif";
    let serif = "Georgia, \"Times New Roman\", \"Hiragino Mincho ProN\", \"Yu Mincho\", serif";
    let mono = "\"JetBrains Mono\", \"SFMono-Regular\", Consolas, \"Liberation Mono\", monospace";

    vec![
        StylePack {
            id: "dads-civic-jp".into(),
            name: "DADS Civic Accessible".into(),
            archetype: LayoutArchetype::CardGrid,
            tags: strs(&["civic-jp", "accessible", "gov", "clean", "standard", "dads"]),
            source_repo: "https://github.com/digital-go-jp/design-system-example-components-html"
                .into(),
            license: "MIT".into(),
            description: "High-contrast Japanese civic design tokens with 4px rhythm and AA+ contrast."
                .into(),
            bg: "#ffffff".into(),
            surface: "#ffffff".into(),
            surface_alt: "#f2f2f2".into(),
            text: "#1a1a1a".into(),
            muted: "#4d4d4d".into(),
            border: "#767676".into(),
            primary_bg: "#0017c1".into(),
            primary_fg: "#ffffff".into(),
            secondary_bg: "#f2f2f2".into(),
            secondary_fg: "#1a1a1a".into(),
            banner_bg: "#e8f1fe".into(),
            banner_fg: "#000060".into(),
            banner_accent: "#0017c1".into(),
            ok_bg: "#def7ec".into(),
            ok_fg: "#03543f".into(),
            warn_bg: "#fef3c7".into(),
            warn_fg: "#78350f".into(),
            danger_bg: "#fde8e8".into(),
            danger_fg: "#9b1c1c".into(),
            card_tints: Vec::new(),
            border_px: 1,
            rule_px: 2,
            radius_card_px: 16,
            radius_control_px: 8,
            radius_pill_px: 4,
            shell_max_width_px: 1120,
            shell_pad_px: 24,
            section_gap_px: 24,
            card_pad_px: 20,
            min_control_height_px: 44,
            uppercase_controls: false,
            shadow: "none".into(),
            font_body: sans.into(),
            font_heading: sans.into(),
            font_mono: mono.into(),
        },
        StylePack {
            id: "neobrutal-pop".into(),
            name: "Neobrutal Pop Bento".into(),
            archetype: LayoutArchetype::BentoPop,
            tags: strs(&["pop", "neobrutalism", "playful", "bento", "bold", "colorful"]),
            source_repo: "https://github.com/ekmas/neobrutalism-components".into(),
            license: "MIT".into(),
            description: "Bento card skeleton with 2px ink borders, 4px hard offset shadows, and playful high-contrast fills."
                .into(),
            bg: "#dcebfe".into(),
            surface: "#ffffff".into(),
            surface_alt: "#eef6ff".into(),
            text: "#000000".into(),
            muted: "#111827".into(),
            border: "#000000".into(),
            primary_bg: "#5294ff".into(),
            primary_fg: "#000000".into(),
            secondary_bg: "#ffffff".into(),
            secondary_fg: "#000000".into(),
            banner_bg: "#facc00".into(),
            banner_fg: "#000000".into(),
            banner_accent: "#000000".into(),
            ok_bg: "#05e17a".into(),
            ok_fg: "#000000".into(),
            warn_bg: "#facc00".into(),
            warn_fg: "#000000".into(),
            danger_bg: "#ff4d50".into(),
            danger_fg: "#000000".into(),
            card_tints: strs(&["#ffffff", "#facc00", "#05e17a", "#ffffff"]),
            border_px: 2,
            rule_px: 4,
            radius_card_px: 8,
            radius_control_px: 8,
            radius_pill_px: 8,
            shell_max_width_px: 1120,
            shell_pad_px: 24,
            section_gap_px: 24,
            card_pad_px: 20,
            min_control_height_px: 44,
            uppercase_controls: false,
            shadow: "4px 4px 0 0 #000000".into(),
            font_body: sans.into(),
            font_heading: sans.into(),
            font_mono: mono.into(),
        },
        StylePack {
            id: "retroui-yellow".into(),
            name: "RetroUI Poster Sharp".into(),
            archetype: LayoutArchetype::BentoPop,
            tags: strs(&["retro-pop", "poster", "yellow", "sharp"]),
            source_repo: "https://github.com/Logging-Stuff/RetroUI".into(),
            license: "MIT".into(),
            description: "Zero-radius poster Bento grid with warm cream canvas, solar yellow CTA, and hard ink shadows."
                .into(),
            bg: "#f5ece7".into(),
            surface: "#ffffff".into(),
            surface_alt: "#fae583".into(),
            text: "#000000".into(),
            muted: "#1c1917".into(),
            border: "#000000".into(),
            primary_bg: "#ffdb33".into(),
            primary_fg: "#000000".into(),
            secondary_bg: "#ffffff".into(),
            secondary_fg: "#000000".into(),
            banner_bg: "#fae583".into(),
            banner_fg: "#000000".into(),
            banner_accent: "#000000".into(),
            ok_bg: "#86efac".into(),
            ok_fg: "#052e16".into(),
            warn_bg: "#fde047".into(),
            warn_fg: "#000000".into(),
            danger_bg: "#fca5a5".into(),
            danger_fg: "#450a0a".into(),
            card_tints: strs(&["#ffffff", "#fae583", "#ffffff", "#fed7aa"]),
            border_px: 2,
            rule_px: 4,
            radius_card_px: 0,
            radius_control_px: 0,
            radius_pill_px: 0,
            shell_max_width_px: 1120,
            shell_pad_px: 24,
            section_gap_px: 24,
            card_pad_px: 20,
            min_control_height_px: 44,
            uppercase_controls: false,
            shadow: "4px 4px 0 0 #000000".into(),
            font_body: sans.into(),
            font_heading: sans.into(),
            font_mono: mono.into(),
        },
        StylePack {
            id: "seamless-fluid".into(),
            name: "Seamless Fluid Surface".into(),
            archetype: LayoutArchetype::SeamlessFluid,
            tags: strs(&["seamless", "fluid", "borderless", "minimal", "modern", "airy"]),
            source_repo: "https://github.com/argyleink/open-props".into(),
            license: "MIT".into(),
            description: "Borderless elevated surface bands with 24px curvature, soft ambient elevation, and airy 32px cadence."
                .into(),
            bg: "#f1f5f9".into(),
            surface: "#ffffff".into(),
            surface_alt: "#eef2ff".into(),
            text: "#0f172a".into(),
            muted: "#475569".into(),
            border: "#cbd5e1".into(),
            primary_bg: "#0f172a".into(),
            primary_fg: "#ffffff".into(),
            secondary_bg: "#eef2ff".into(),
            secondary_fg: "#1e1b4b".into(),
            banner_bg: "#eef2ff".into(),
            banner_fg: "#1e1b4b".into(),
            banner_accent: "#4338ca".into(),
            ok_bg: "#dcfce7".into(),
            ok_fg: "#14532d".into(),
            warn_bg: "#fef3c7".into(),
            warn_fg: "#78350f".into(),
            danger_bg: "#fee2e2".into(),
            danger_fg: "#7f1d1d".into(),
            card_tints: Vec::new(),
            border_px: 0,
            rule_px: 1,
            radius_card_px: 24,
            radius_control_px: 12,
            radius_pill_px: 999,
            shell_max_width_px: 1120,
            shell_pad_px: 24,
            section_gap_px: 32,
            card_pad_px: 24,
            min_control_height_px: 44,
            uppercase_controls: false,
            shadow: "0 4px 24px rgba(15, 23, 42, 0.06)".into(),
            font_body: sans.into(),
            font_heading: sans.into(),
            font_mono: mono.into(),
        },
        StylePack {
            id: "basecoat-luma".into(),
            name: "Basecoat Luma Capsule".into(),
            archetype: LayoutArchetype::CardGrid,
            tags: strs(&["soft-rounded", "shadcn", "saas", "luma", "friendly", "capsule"]),
            source_repo: "https://github.com/hunvreus/basecoat".into(),
            license: "MIT".into(),
            description: "Modern SaaS card grid with 16px rounded panels and 999px capsule buttons and badges."
                .into(),
            bg: "#f8fafc".into(),
            surface: "#ffffff".into(),
            surface_alt: "#f1f5f9".into(),
            text: "#09090b".into(),
            muted: "#52525b".into(),
            border: "#cbd5e1".into(),
            primary_bg: "#18181b".into(),
            primary_fg: "#fafafa".into(),
            secondary_bg: "#f1f5f9".into(),
            secondary_fg: "#09090b".into(),
            banner_bg: "#f1f5f9".into(),
            banner_fg: "#09090b".into(),
            banner_accent: "#18181b".into(),
            ok_bg: "#dcfce7".into(),
            ok_fg: "#14532d".into(),
            warn_bg: "#fef3c7".into(),
            warn_fg: "#78350f".into(),
            danger_bg: "#fee2e2".into(),
            danger_fg: "#7f1d1d".into(),
            card_tints: Vec::new(),
            border_px: 1,
            rule_px: 1,
            radius_card_px: 16,
            radius_control_px: 999,
            radius_pill_px: 999,
            shell_max_width_px: 1120,
            shell_pad_px: 24,
            section_gap_px: 24,
            card_pad_px: 20,
            min_control_height_px: 44,
            uppercase_controls: false,
            shadow: "0 1px 3px rgba(15, 23, 42, 0.06)".into(),
            font_body: sans.into(),
            font_heading: sans.into(),
            font_mono: mono.into(),
        },
        StylePack {
            id: "basecoat-sera".into(),
            name: "Basecoat Sera Architectural".into(),
            archetype: LayoutArchetype::EditorialRuled,
            tags: strs(&["architectural", "luxury", "monochrome", "sera", "editorial-sans"]),
            source_repo: "https://github.com/hunvreus/basecoat".into(),
            license: "MIT".into(),
            description: "Zero-radius monochrome architectural skeleton using horizontal structural rules and tracked uppercase controls."
                .into(),
            bg: "#fafafa".into(),
            surface: "#ffffff".into(),
            surface_alt: "#f4f4f5".into(),
            text: "#09090b".into(),
            muted: "#52525b".into(),
            border: "#18181b".into(),
            primary_bg: "#09090b".into(),
            primary_fg: "#fafafa".into(),
            secondary_bg: "#f4f4f5".into(),
            secondary_fg: "#09090b".into(),
            banner_bg: "#f4f4f5".into(),
            banner_fg: "#09090b".into(),
            banner_accent: "#09090b".into(),
            ok_bg: "#e4e4e7".into(),
            ok_fg: "#09090b".into(),
            warn_bg: "#fef3c7".into(),
            warn_fg: "#78350f".into(),
            danger_bg: "#fee2e2".into(),
            danger_fg: "#7f1d1d".into(),
            card_tints: Vec::new(),
            border_px: 1,
            rule_px: 2,
            radius_card_px: 0,
            radius_control_px: 0,
            radius_pill_px: 0,
            shell_max_width_px: 960,
            shell_pad_px: 24,
            section_gap_px: 24,
            card_pad_px: 20,
            min_control_height_px: 44,
            uppercase_controls: true,
            shadow: "none".into(),
            font_body: sans.into(),
            font_heading: sans.into(),
            font_mono: mono.into(),
        },
        StylePack {
            id: "basecoat-mira".into(),
            name: "Basecoat Mira Dense Ops".into(),
            archetype: LayoutArchetype::DenseConsole,
            tags: strs(&["dense-ops", "compact", "dashboard", "mira", "enterprise", "ops"]),
            source_repo: "https://github.com/hunvreus/basecoat".into(),
            license: "MIT".into(),
            description: "High-density operator console with 16px grid cadence, tabular metrics, and 44px-safe compact controls."
                .into(),
            bg: "#f8fafc".into(),
            surface: "#ffffff".into(),
            surface_alt: "#f1f5f9".into(),
            text: "#0f172a".into(),
            muted: "#475569".into(),
            border: "#cbd5e1".into(),
            primary_bg: "#1d4ed8".into(),
            primary_fg: "#ffffff".into(),
            secondary_bg: "#f1f5f9".into(),
            secondary_fg: "#0f172a".into(),
            banner_bg: "#eff6ff".into(),
            banner_fg: "#1e3a8a".into(),
            banner_accent: "#1d4ed8".into(),
            ok_bg: "#dcfce7".into(),
            ok_fg: "#14532d".into(),
            warn_bg: "#fef3c7".into(),
            warn_fg: "#78350f".into(),
            danger_bg: "#fee2e2".into(),
            danger_fg: "#7f1d1d".into(),
            card_tints: Vec::new(),
            border_px: 1,
            rule_px: 1,
            radius_card_px: 8,
            radius_control_px: 4,
            radius_pill_px: 999,
            shell_max_width_px: 1160,
            shell_pad_px: 16,
            section_gap_px: 16,
            card_pad_px: 16,
            min_control_height_px: 44,
            uppercase_controls: false,
            shadow: "none".into(),
            font_body: sans.into(),
            font_heading: sans.into(),
            font_mono: mono.into(),
        },
        StylePack {
            id: "tufte-editorial".into(),
            name: "Tufte Editorial Broadsheet".into(),
            archetype: LayoutArchetype::EditorialRuled,
            tags: strs(&["editorial", "serif", "academic", "tufte", "publishing", "paper"]),
            source_repo: "https://github.com/edwardtufte/tufte-css".into(),
            license: "MIT".into(),
            description: "Warm ivory broadsheet replacing 4-sided card boxes with horizontal ink rules, serif headings, and crimson accents."
                .into(),
            bg: "#fffff8".into(),
            surface: "#fffff8".into(),
            surface_alt: "#f3efe6".into(),
            text: "#111111".into(),
            muted: "#44403c".into(),
            border: "#111111".into(),
            primary_bg: "#991b1b".into(),
            primary_fg: "#fffff8".into(),
            secondary_bg: "#f3efe6".into(),
            secondary_fg: "#111111".into(),
            banner_bg: "#f3efe6".into(),
            banner_fg: "#111111".into(),
            banner_accent: "#991b1b".into(),
            ok_bg: "#e7e5e4".into(),
            ok_fg: "#1c1917".into(),
            warn_bg: "#fef3c7".into(),
            warn_fg: "#78350f".into(),
            danger_bg: "#fee2e2".into(),
            danger_fg: "#7f1d1d".into(),
            card_tints: Vec::new(),
            border_px: 1,
            rule_px: 2,
            radius_card_px: 0,
            radius_control_px: 0,
            radius_pill_px: 0,
            shell_max_width_px: 960,
            shell_pad_px: 24,
            section_gap_px: 24,
            card_pad_px: 20,
            min_control_height_px: 44,
            uppercase_controls: false,
            shadow: "none".into(),
            font_body: sans.into(),
            font_heading: serif.into(),
            font_mono: mono.into(),
        },
        StylePack {
            id: "webtui-gruvbox".into(),
            name: "WebTUI Gruvbox Console".into(),
            archetype: LayoutArchetype::DenseConsole,
            tags: strs(&["terminal-tui", "dark", "monospace", "gruvbox", "cli", "tui"]),
            source_repo: "https://github.com/webtui/webtui".into(),
            license: "MIT".into(),
            description: "Dark Gruvbox terminal operator interface with 2px box rules and full monospace typography."
                .into(),
            bg: "#1d2021".into(),
            surface: "#282828".into(),
            surface_alt: "#32302f".into(),
            text: "#ebdbb2".into(),
            muted: "#d5c4a1".into(),
            border: "#a89984".into(),
            primary_bg: "#b8bb26".into(),
            primary_fg: "#1d2021".into(),
            secondary_bg: "#3c3836".into(),
            secondary_fg: "#ebdbb2".into(),
            banner_bg: "#32302f".into(),
            banner_fg: "#fabd2f".into(),
            banner_accent: "#fabd2f".into(),
            ok_bg: "#8ec07c".into(),
            ok_fg: "#1d2021".into(),
            warn_bg: "#fabd2f".into(),
            warn_fg: "#1d2021".into(),
            danger_bg: "#fe8019".into(),
            danger_fg: "#1d2021".into(),
            card_tints: Vec::new(),
            border_px: 2,
            rule_px: 2,
            radius_card_px: 0,
            radius_control_px: 0,
            radius_pill_px: 0,
            shell_max_width_px: 1160,
            shell_pad_px: 16,
            section_gap_px: 16,
            card_pad_px: 16,
            min_control_height_px: 44,
            uppercase_controls: false,
            shadow: "none".into(),
            font_body: mono.into(),
            font_heading: mono.into(),
            font_mono: mono.into(),
        },
        StylePack {
            id: "nes-8bit".into(),
            name: "NES 8-Bit Arcade".into(),
            archetype: LayoutArchetype::BentoPop,
            tags: strs(&["retro-arcade", "8bit", "game", "pixel", "nes", "arcade"]),
            source_repo: "https://github.com/nostalgic-css/NES.css".into(),
            license: "MIT".into(),
            description: "Chunky 4px pixel-framed Bento layout with inset bevel shading and high-contrast arcade palette."
                .into(),
            bg: "#f8f8f8".into(),
            surface: "#ffffff".into(),
            surface_alt: "#e7e7e7".into(),
            text: "#212529".into(),
            muted: "#2b3035".into(),
            border: "#212529".into(),
            primary_bg: "#209cee".into(),
            primary_fg: "#000000".into(),
            secondary_bg: "#e7e7e7".into(),
            secondary_fg: "#212529".into(),
            banner_bg: "#f7d51d".into(),
            banner_fg: "#212529".into(),
            banner_accent: "#212529".into(),
            ok_bg: "#92cc41".into(),
            ok_fg: "#212529".into(),
            warn_bg: "#f7d51d".into(),
            warn_fg: "#212529".into(),
            danger_bg: "#ff7a7a".into(),
            danger_fg: "#000000".into(),
            card_tints: strs(&["#ffffff", "#f7d51d", "#92cc41", "#ffffff"]),
            border_px: 4,
            rule_px: 4,
            radius_card_px: 0,
            radius_control_px: 0,
            radius_pill_px: 0,
            shell_max_width_px: 1120,
            shell_pad_px: 24,
            section_gap_px: 24,
            card_pad_px: 20,
            min_control_height_px: 44,
            uppercase_controls: false,
            shadow: "inset -4px -4px 0 0 #adafbc".into(),
            font_body: mono.into(),
            font_heading: mono.into(),
            font_mono: mono.into(),
        },
    ]
}

fn strs(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| (*s).to_string()).collect()
}

pub fn find_style_pack(id: &str) -> Option<StylePack> {
    let needle = normalize_token(id);
    if needle.is_empty() {
        return None;
    }
    builtin_style_packs()
        .into_iter()
        .find(|p| normalize_token(&p.id) == needle)
}

pub fn resolve_style_pack(
    pack_id: Option<&str>,
    requested_tags: &[String],
) -> Result<StylePack, String> {
    let packs = builtin_style_packs();

    if let Some(raw_id) = pack_id.map(str::trim).filter(|s| !s.is_empty()) {
        let needle = normalize_token(raw_id);
        if let Some(found) = packs.iter().find(|p| normalize_token(&p.id) == needle) {
            return Ok(found.clone());
        }
        let available: Vec<&str> = packs.iter().map(|p| p.id.as_str()).collect();
        return Err(format!(
            "unknown style pack '{raw_id}' (available packs: {})",
            available.join(", ")
        ));
    }

    let clean_tags: Vec<String> = requested_tags
        .iter()
        .map(|t| normalize_token(t))
        .filter(|t| !t.is_empty())
        .collect();

    if clean_tags.is_empty() {
        return Ok(packs.into_iter().next().expect("at least one builtin pack"));
    }

    let mut best_idx: Option<usize> = None;
    let mut best_score: u32 = 0;

    for (idx, pack) in packs.iter().enumerate() {
        let mut score = 0_u32;
        for q in &clean_tags {
            if pack.tags.iter().any(|t| normalize_token(t) == *q) {
                score += 10;
            } else if normalize_token(&pack.id) == *q || pack.archetype.as_str() == *q {
                score += 8;
            } else if pack
                .tags
                .iter()
                .any(|t| t.contains(q.as_str()) || q.contains(t.as_str()))
            {
                score += 3;
            }
        }
        if score > best_score {
            best_score = score;
            best_idx = Some(idx);
        }
    }

    if let Some(idx) = best_idx {
        Ok(packs[idx].clone())
    } else {
        let mut all_tags: Vec<String> = Vec::new();
        for p in &packs {
            for t in &p.tags {
                if !all_tags.contains(t) {
                    all_tags.push(t.clone());
                }
            }
        }
        Err(format!(
            "no style pack matched tags [{}] (supported tags include: {})",
            clean_tags.join(", "),
            all_tags.join(", ")
        ))
    }
}

pub fn apply_custom_pack_overrides(
    pack: &mut StylePack,
    overrides: &JsonValue,
) -> Result<(), String> {
    let Some(entries) = overrides.as_object() else {
        return Err("'custom_pack' must be a JSON object of token overrides".to_string());
    };

    let mut explicit_id = false;
    for (key, val) in entries {
        match key.as_str() {
            "id" => {
                pack.id = expect_non_empty_str(key, val)?;
                explicit_id = true;
            }
            "name" => pack.name = expect_non_empty_str(key, val)?,
            "description" => pack.description = expect_non_empty_str(key, val)?,
            "archetype" => {
                let raw = expect_non_empty_str(key, val)?;
                pack.archetype = LayoutArchetype::parse(&raw).ok_or_else(|| {
                    format!(
                        "invalid custom_pack.archetype '{raw}' (expected card-grid, bento-pop, seamless-fluid, editorial-ruled, or dense-console)"
                    )
                })?;
            }
            "tags" => {
                let arr = val
                    .as_array()
                    .ok_or("custom_pack.tags must be an array of strings")?;
                let mut out = Vec::with_capacity(arr.len());
                for item in arr {
                    out.push(expect_non_empty_str("tags[]", item)?);
                }
                pack.tags = out;
            }
            "bg" => pack.bg = expect_non_empty_str(key, val)?,
            "surface" => pack.surface = expect_non_empty_str(key, val)?,
            "surface_alt" => pack.surface_alt = expect_non_empty_str(key, val)?,
            "text" => pack.text = expect_non_empty_str(key, val)?,
            "muted" => pack.muted = expect_non_empty_str(key, val)?,
            "border" => pack.border = expect_non_empty_str(key, val)?,
            "primary_bg" => pack.primary_bg = expect_non_empty_str(key, val)?,
            "primary_fg" => pack.primary_fg = expect_non_empty_str(key, val)?,
            "secondary_bg" => pack.secondary_bg = expect_non_empty_str(key, val)?,
            "secondary_fg" => pack.secondary_fg = expect_non_empty_str(key, val)?,
            "banner_bg" => pack.banner_bg = expect_non_empty_str(key, val)?,
            "banner_fg" => pack.banner_fg = expect_non_empty_str(key, val)?,
            "banner_accent" => pack.banner_accent = expect_non_empty_str(key, val)?,
            "ok_bg" => pack.ok_bg = expect_non_empty_str(key, val)?,
            "ok_fg" => pack.ok_fg = expect_non_empty_str(key, val)?,
            "warn_bg" => pack.warn_bg = expect_non_empty_str(key, val)?,
            "warn_fg" => pack.warn_fg = expect_non_empty_str(key, val)?,
            "danger_bg" => pack.danger_bg = expect_non_empty_str(key, val)?,
            "danger_fg" => pack.danger_fg = expect_non_empty_str(key, val)?,
            "card_tints" => {
                let arr = val
                    .as_array()
                    .ok_or("custom_pack.card_tints must be an array of CSS color strings")?;
                let mut tints = Vec::with_capacity(arr.len());
                for item in arr {
                    tints.push(expect_non_empty_str("card_tints[]", item)?);
                }
                pack.card_tints = tints;
            }
            "border_px" => pack.border_px = expect_u32(key, val)?,
            "rule_px" => pack.rule_px = expect_u32(key, val)?,
            "radius_card_px" => pack.radius_card_px = expect_u32(key, val)?,
            "radius_control_px" => pack.radius_control_px = expect_u32(key, val)?,
            "radius_pill_px" => pack.radius_pill_px = expect_u32(key, val)?,
            "shell_max_width_px" => pack.shell_max_width_px = expect_u32(key, val)?,
            "shell_pad_px" => pack.shell_pad_px = expect_u32(key, val)?,
            "section_gap_px" => pack.section_gap_px = expect_u32(key, val)?,
            "card_pad_px" => pack.card_pad_px = expect_u32(key, val)?,
            "min_control_height_px" => pack.min_control_height_px = expect_u32(key, val)?,
            "uppercase_controls" => {
                pack.uppercase_controls = val
                    .as_bool()
                    .ok_or("custom_pack.uppercase_controls must be a boolean")?;
            }
            "shadow" => pack.shadow = expect_non_empty_str(key, val)?,
            "font_body" => pack.font_body = expect_non_empty_str(key, val)?,
            "font_heading" => pack.font_heading = expect_non_empty_str(key, val)?,
            "font_mono" => pack.font_mono = expect_non_empty_str(key, val)?,
            other => {
                return Err(format!(
                    "unknown custom_pack token '{other}' (raw CSS injection is prohibited)"
                ));
            }
        }
    }

    if !explicit_id && !entries.is_empty() && !pack.id.ends_with("-custom") {
        pack.id = format!("{}-custom", pack.id);
    }

    validate_style_pack(pack).map_err(|errs| {
        format!(
            "custom_pack failed Trench regulation checks: {}",
            errs.join("; ")
        )
    })
}

fn expect_non_empty_str(key: &str, val: &JsonValue) -> Result<String, String> {
    let s = val
        .as_str()
        .ok_or_else(|| format!("custom_pack.{key} must be a string"))?
        .trim();
    if s.is_empty() {
        return Err(format!("custom_pack.{key} cannot be empty"));
    }
    if s.contains('<') || s.contains('>') || s.contains('{') || s.contains('}') || s.contains(';') {
        return Err(format!(
            "custom_pack.{key} contains prohibited raw CSS/HTML characters"
        ));
    }
    Ok(s.to_string())
}

fn expect_u32(key: &str, val: &JsonValue) -> Result<u32, String> {
    let n = val
        .as_f64()
        .ok_or_else(|| format!("custom_pack.{key} must be a non-negative integer"))?;
    if !n.is_finite() || n < 0.0 || n.fract() != 0.0 || n > 10_000.0 {
        return Err(format!(
            "custom_pack.{key} must be an integer within [0, 10000]"
        ));
    }
    Ok(n as u32)
}

pub fn validate_style_pack(pack: &StylePack) -> Result<(), Vec<String>> {
    let mut errors = Vec::new();

    if pack.id.trim().is_empty() {
        errors.push("pack id cannot be empty".to_string());
    }
    if pack.license.trim().is_empty() {
        errors.push("pack license cannot be empty".to_string());
    }

    let bg = parse_opaque_color("bg", &pack.bg, &mut errors);
    let surface = parse_opaque_color("surface", &pack.surface, &mut errors);
    let surface_alt = parse_opaque_color("surface_alt", &pack.surface_alt, &mut errors);
    let text = parse_opaque_color("text", &pack.text, &mut errors);
    let muted = parse_opaque_color("muted", &pack.muted, &mut errors);
    let _border = parse_opaque_color("border", &pack.border, &mut errors);
    let primary_bg = parse_opaque_color("primary_bg", &pack.primary_bg, &mut errors);
    let primary_fg = parse_opaque_color("primary_fg", &pack.primary_fg, &mut errors);
    let secondary_bg = parse_opaque_color("secondary_bg", &pack.secondary_bg, &mut errors);
    let secondary_fg = parse_opaque_color("secondary_fg", &pack.secondary_fg, &mut errors);
    let banner_bg = parse_opaque_color("banner_bg", &pack.banner_bg, &mut errors);
    let banner_fg = parse_opaque_color("banner_fg", &pack.banner_fg, &mut errors);
    let _banner_accent = parse_opaque_color("banner_accent", &pack.banner_accent, &mut errors);
    let ok_bg = parse_opaque_color("ok_bg", &pack.ok_bg, &mut errors);
    let ok_fg = parse_opaque_color("ok_fg", &pack.ok_fg, &mut errors);
    let warn_bg = parse_opaque_color("warn_bg", &pack.warn_bg, &mut errors);
    let warn_fg = parse_opaque_color("warn_fg", &pack.warn_fg, &mut errors);
    let danger_bg = parse_opaque_color("danger_bg", &pack.danger_bg, &mut errors);
    let danger_fg = parse_opaque_color("danger_fg", &pack.danger_fg, &mut errors);

    check_pair("text on bg", text, bg, &mut errors);
    check_pair("text on surface", text, surface, &mut errors);
    check_pair("text on surface_alt", text, surface_alt, &mut errors);
    check_pair("muted on bg", muted, bg, &mut errors);
    check_pair("muted on surface", muted, surface, &mut errors);
    check_pair("muted on surface_alt", muted, surface_alt, &mut errors);
    check_pair(
        "primary_fg on primary_bg",
        primary_fg,
        primary_bg,
        &mut errors,
    );
    check_pair(
        "secondary_fg on secondary_bg",
        secondary_fg,
        secondary_bg,
        &mut errors,
    );
    check_pair("banner_fg on banner_bg", banner_fg, banner_bg, &mut errors);
    check_pair("ok_fg on ok_bg", ok_fg, ok_bg, &mut errors);
    check_pair("warn_fg on warn_bg", warn_fg, warn_bg, &mut errors);
    check_pair("danger_fg on danger_bg", danger_fg, danger_bg, &mut errors);

    for (idx, tint_str) in pack.card_tints.iter().enumerate() {
        let label = format!("card_tints[{idx}]");
        let tint = parse_opaque_color(&label, tint_str, &mut errors);
        check_pair(&format!("text on {label}"), text, tint, &mut errors);
        check_pair(&format!("muted on {label}"), muted, tint, &mut errors);
    }

    if !matches!(pack.border_px, 0 | 1 | 2 | 4) {
        errors.push(format!(
            "border_px={} must be one of 0, 1, 2, or 4",
            pack.border_px
        ));
    }
    if !matches!(pack.rule_px, 1 | 2 | 4) {
        errors.push(format!(
            "rule_px={} must be one of 1, 2, or 4",
            pack.rule_px
        ));
    }
    check_radius("radius_card_px", pack.radius_card_px, &mut errors);
    check_radius("radius_control_px", pack.radius_control_px, &mut errors);
    check_radius("radius_pill_px", pack.radius_pill_px, &mut errors);

    if !(720..=1440).contains(&pack.shell_max_width_px)
        || !pack.shell_max_width_px.is_multiple_of(4)
    {
        errors.push(format!(
            "shell_max_width_px={} must be a multiple of 4 within [720, 1440]",
            pack.shell_max_width_px
        ));
    }
    if pack.shell_pad_px < 16 || pack.shell_pad_px > 64 || !pack.shell_pad_px.is_multiple_of(4) {
        errors.push(format!(
            "shell_pad_px={} must be a multiple of 4 within [16, 64]",
            pack.shell_pad_px
        ));
    }
    if pack.section_gap_px < 12
        || pack.section_gap_px > 64
        || !pack.section_gap_px.is_multiple_of(4)
    {
        errors.push(format!(
            "section_gap_px={} must be a multiple of 4 within [12, 64]",
            pack.section_gap_px
        ));
    }
    if pack.card_pad_px < 16 || pack.card_pad_px > 48 || !pack.card_pad_px.is_multiple_of(4) {
        errors.push(format!(
            "card_pad_px={} must be a multiple of 4 within [16, 48]",
            pack.card_pad_px
        ));
    }
    if pack.min_control_height_px < 44 || !pack.min_control_height_px.is_multiple_of(4) {
        errors.push(format!(
            "min_control_height_px={} must be >= 44 and a multiple of 4",
            pack.min_control_height_px
        ));
    }

    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors)
    }
}

fn parse_opaque_color(label: &str, raw: &str, errors: &mut Vec<String>) -> Option<Rgba> {
    match Rgba::from_css_str(raw) {
        Some(c) if (c.a - 1.0).abs() <= f64::EPSILON => Some(c),
        Some(_) => {
            errors.push(format!(
                "token '{label}' ('{raw}') must be an opaque color (alpha == 1.0)"
            ));
            None
        }
        None => {
            errors.push(format!(
                "token '{label}' ('{raw}') is not a valid hex/rgb CSS color"
            ));
            None
        }
    }
}

fn check_pair(pair_label: &str, fg: Option<Rgba>, bg: Option<Rgba>, errors: &mut Vec<String>) {
    if let (Some(f), Some(b)) = (fg, bg) {
        let ratio = f.contrast_ratio(&b);
        if ratio + 1e-6 < WCAG_AA_NORMAL_MIN {
            errors.push(format!(
                "WCAG AA contrast violation on {pair_label}: {:.2}:1 < {:.1}:1",
                ratio, WCAG_AA_NORMAL_MIN
            ));
        }
    }
}

fn check_radius(name: &str, px: u32, errors: &mut Vec<String>) {
    if !px.is_multiple_of(4) && px != 999 && px != 9999 {
        errors.push(format!(
            "{name}={px} must be a multiple of 4px (or 999 for capsule pill)"
        ));
    }
}
