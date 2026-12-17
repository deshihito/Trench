use std::borrow::Cow;

const MAX_NESTING_DEPTH: usize = 128;

#[derive(Debug, Clone, PartialEq)]
pub enum JsonValue {
    Null,
    Bool(bool),
    Number(f64),
    Str(String),
    Array(Vec<JsonValue>),
    Object(Vec<(String, JsonValue)>),
}

impl JsonValue {
    pub fn parse(input: &str) -> Result<Self, String> {
        let mut p = Parser {
            input,
            bytes: input.as_bytes(),
            pos: 0,
            depth: 0,
        };
        p.skip_ws();
        let val = p.parse_value()?;
        p.skip_ws();
        if p.pos != p.bytes.len() {
            return Err(format!("trailing characters at byte {}", p.pos));
        }
        Ok(val)
    }

    pub fn stringify(&self) -> String {
        let mut out = String::new();
        self.write_compact(&mut out);
        out
    }

    pub fn stringify_pretty(&self, indent: usize) -> String {
        let mut out = String::new();
        self.write_pretty(&mut out, indent, 0);
        out
    }

    pub fn get(&self, key: &str) -> Option<&JsonValue> {
        match self {
            JsonValue::Object(entries) => entries.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    pub fn pointer(&self, path: &str) -> Option<&JsonValue> {
        if path.is_empty() {
            return Some(self);
        }
        let rest = path.strip_prefix('/')?;
        let mut current = self;
        for raw_token in rest.split('/') {
            let token = decode_pointer_token(raw_token)?;
            match current {
                JsonValue::Object(entries) => {
                    current = entries
                        .iter()
                        .find(|(k, _)| k == token.as_ref())
                        .map(|(_, v)| v)?;
                }
                JsonValue::Array(items) => {
                    let idx = parse_array_index(token.as_ref())?;
                    current = items.get(idx)?;
                }
                _ => return None,
            }
        }
        Some(current)
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            JsonValue::Str(s) => Some(s.as_str()),
            _ => None,
        }
    }

    pub fn as_f64(&self) -> Option<f64> {
        match self {
            JsonValue::Number(n) => Some(*n),
            _ => None,
        }
    }

    pub fn as_i64(&self) -> Option<i64> {
        self.as_f64().map(|n| n as i64)
    }

    pub fn as_usize(&self) -> Option<usize> {
        self.as_f64()
            .and_then(|n| if n >= 0.0 { Some(n as usize) } else { None })
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self {
            JsonValue::Bool(b) => Some(*b),
            _ => None,
        }
    }

    pub fn as_array(&self) -> Option<&[JsonValue]> {
        match self {
            JsonValue::Array(a) => Some(a.as_slice()),
            _ => None,
        }
    }

    pub fn as_object(&self) -> Option<&[(String, JsonValue)]> {
        match self {
            JsonValue::Object(o) => Some(o.as_slice()),
            _ => None,
        }
    }

    fn write_number(n: f64, out: &mut String) {
        if n.is_finite() {
            if n.fract() == 0.0 && n.abs() < 1e15 {
                out.push_str(&format!("{}", n as i64));
            } else {
                out.push_str(&format!("{n}"));
            }
        } else {
            out.push_str("null");
        }
    }

    fn write_escaped_str(s: &str, out: &mut String) {
        out.push('"');
        for ch in s.chars() {
            match ch {
                '"' => out.push_str("\\\""),
                '\\' => out.push_str("\\\\"),
                '\u{0008}' => out.push_str("\\b"),
                '\u{000c}' => out.push_str("\\f"),
                '\n' => out.push_str("\\n"),
                '\r' => out.push_str("\\r"),
                '\t' => out.push_str("\\t"),
                c if (c as u32) < 0x20 => {
                    out.push_str(&format!("\\u{:04x}", c as u32));
                }
                c => out.push(c),
            }
        }
        out.push('"');
    }

    fn write_compact(&self, out: &mut String) {
        match self {
            JsonValue::Null => out.push_str("null"),
            JsonValue::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
            JsonValue::Number(n) => Self::write_number(*n, out),
            JsonValue::Str(s) => Self::write_escaped_str(s, out),
            JsonValue::Array(items) => {
                out.push('[');
                for (i, item) in items.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    item.write_compact(out);
                }
                out.push(']');
            }
            JsonValue::Object(entries) => {
                out.push('{');
                for (i, (k, v)) in entries.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    Self::write_escaped_str(k, out);
                    out.push(':');
                    v.write_compact(out);
                }
                out.push('}');
            }
        }
    }

    fn write_pretty(&self, out: &mut String, indent: usize, level: usize) {
        match self {
            JsonValue::Null => out.push_str("null"),
            JsonValue::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
            JsonValue::Number(n) => Self::write_number(*n, out),
            JsonValue::Str(s) => Self::write_escaped_str(s, out),
            JsonValue::Array(items) => {
                if items.is_empty() {
                    out.push_str("[]");
                    return;
                }
                out.push_str("[\n");
                let child_pad = " ".repeat((level + 1) * indent);
                for (i, item) in items.iter().enumerate() {
                    if i > 0 {
                        out.push_str(",\n");
                    }
                    out.push_str(&child_pad);
                    item.write_pretty(out, indent, level + 1);
                }
                out.push('\n');
                for _ in 0..(level * indent) {
                    out.push(' ');
                }
                out.push(']');
            }
            JsonValue::Object(entries) => {
                if entries.is_empty() {
                    out.push_str("{}");
                    return;
                }
                out.push_str("{\n");
                let child_pad = " ".repeat((level + 1) * indent);
                for (i, (k, v)) in entries.iter().enumerate() {
                    if i > 0 {
                        out.push_str(",\n");
                    }
                    out.push_str(&child_pad);
                    Self::write_escaped_str(k, out);
                    out.push_str(": ");
                    v.write_pretty(out, indent, level + 1);
                }
                out.push('\n');
                for _ in 0..(level * indent) {
                    out.push(' ');
                }
                out.push('}');
            }
        }
    }
}

fn decode_pointer_token(raw: &str) -> Option<Cow<'_, str>> {
    if !raw.contains('~') {
        return Some(Cow::Borrowed(raw));
    }
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars();
    while let Some(ch) = chars.next() {
        if ch == '~' {
            match chars.next() {
                Some('0') => out.push('~'),
                Some('1') => out.push('/'),
                _ => return None,
            }
        } else {
            out.push(ch);
        }
    }
    Some(Cow::Owned(out))
}

fn parse_array_index(token: &str) -> Option<usize> {
    if token == "0" {
        return Some(0);
    }
    let bytes = token.as_bytes();
    if bytes.is_empty() || bytes[0] == b'0' || !bytes.iter().all(u8::is_ascii_digit) {
        return None;
    }
    token.parse::<usize>().ok()
}

struct Parser<'a> {
    input: &'a str,
    bytes: &'a [u8],
    pos: usize,
    depth: usize,
}

impl<'a> Parser<'a> {
    fn skip_ws(&mut self) {
        while self.pos < self.bytes.len()
            && matches!(self.bytes[self.pos], b' ' | b'\t' | b'\r' | b'\n')
        {
            self.pos += 1;
        }
    }

    fn parse_value(&mut self) -> Result<JsonValue, String> {
        self.skip_ws();
        let Some(&b) = self.bytes.get(self.pos) else {
            return Err("unexpected end of JSON".to_string());
        };
        match b {
            b'n' => self.consume_literal(b"null", JsonValue::Null),
            b't' => self.consume_literal(b"true", JsonValue::Bool(true)),
            b'f' => self.consume_literal(b"false", JsonValue::Bool(false)),
            b'"' => self.parse_string().map(JsonValue::Str),
            b'[' => self.parse_array(),
            b'{' => self.parse_object(),
            b'-' | b'0'..=b'9' => self.parse_number(),
            _ => Err(format!("unexpected byte '{}' at {}", b as char, self.pos)),
        }
    }

    fn consume_literal(&mut self, lit: &[u8], val: JsonValue) -> Result<JsonValue, String> {
        if self.bytes.get(self.pos..self.pos + lit.len()) == Some(lit) {
            self.pos += lit.len();
            Ok(val)
        } else {
            Err(format!("invalid literal at {}", self.pos))
        }
    }

    fn parse_hex4(&mut self) -> Result<u16, String> {
        let slice = self
            .bytes
            .get(self.pos..self.pos + 4)
            .ok_or_else(|| format!("short unicode escape at byte {}", self.pos))?;
        let mut val: u16 = 0;
        for &b in slice {
            let digit = match b {
                b'0'..=b'9' => b - b'0',
                b'a'..=b'f' => b - b'a' + 10,
                b'A'..=b'F' => b - b'A' + 10,
                _ => {
                    return Err(format!(
                        "invalid hex digit in unicode escape at byte {}",
                        self.pos
                    ))
                }
            };
            val = (val << 4) | u16::from(digit);
        }
        self.pos += 4;
        Ok(val)
    }

    fn parse_string(&mut self) -> Result<String, String> {
        self.pos += 1;
        let mut out = String::new();
        loop {
            let chunk_start = self.pos;
            while self.pos < self.bytes.len() {
                let b = self.bytes[self.pos];
                if b < 0x20 || b == b'"' || b == b'\\' {
                    break;
                }
                self.pos += 1;
            }
            if self.pos > chunk_start {
                out.push_str(&self.input[chunk_start..self.pos]);
            }
            let Some(&b) = self.bytes.get(self.pos) else {
                return Err("unterminated JSON string".to_string());
            };
            if b == b'"' {
                self.pos += 1;
                return Ok(out);
            }
            if b < 0x20 {
                return Err(format!(
                    "unescaped control character 0x{b:02x} at byte {}",
                    self.pos
                ));
            }
            // b == b'\\'
            self.pos += 1;
            let Some(&esc) = self.bytes.get(self.pos) else {
                return Err("unterminated escape".to_string());
            };
            self.pos += 1;
            match esc {
                b'"' => out.push('"'),
                b'\\' => out.push('\\'),
                b'/' => out.push('/'),
                b'n' => out.push('\n'),
                b'r' => out.push('\r'),
                b't' => out.push('\t'),
                b'b' => out.push('\u{0008}'),
                b'f' => out.push('\u{000c}'),
                b'u' => {
                    let code = self.parse_hex4()?;
                    match code {
                        0xD800..=0xDBFF => {
                            if self.bytes.get(self.pos..self.pos + 2) != Some(b"\\u") {
                                return Err(format!(
                                    "unpaired high surrogate \\u{code:04X} at byte {}",
                                    self.pos
                                ));
                            }
                            self.pos += 2;
                            let low = self.parse_hex4()?;
                            if !(0xDC00..=0xDFFF).contains(&low) {
                                return Err(format!(
                                    "invalid low surrogate \\u{low:04X} following \\u{code:04X} at byte {}",
                                    self.pos
                                ));
                            }
                            let scalar = 0x10000
                                + (((u32::from(code) - 0xD800) << 10) | (u32::from(low) - 0xDC00));
                            let ch = char::from_u32(scalar).ok_or_else(|| {
                                format!("invalid decoded surrogate scalar 0x{scalar:X}")
                            })?;
                            out.push(ch);
                        }
                        0xDC00..=0xDFFF => {
                            return Err(format!(
                                "unpaired low surrogate \\u{code:04X} at byte {}",
                                self.pos
                            ));
                        }
                        _ => {
                            let ch = char::from_u32(u32::from(code))
                                .ok_or_else(|| format!("invalid unicode scalar \\u{code:04X}"))?;
                            out.push(ch);
                        }
                    }
                }
                _ => return Err(format!("invalid escape \\{}", esc as char)),
            }
        }
    }

    fn parse_array(&mut self) -> Result<JsonValue, String> {
        if self.depth >= MAX_NESTING_DEPTH {
            return Err(format!(
                "maximum nesting depth ({MAX_NESTING_DEPTH}) exceeded at byte {}",
                self.pos
            ));
        }
        self.depth += 1;
        let res = self.parse_array_inner();
        self.depth -= 1;
        res
    }

    fn parse_array_inner(&mut self) -> Result<JsonValue, String> {
        self.pos += 1;
        let mut items = Vec::new();
        self.skip_ws();
        if self.bytes.get(self.pos) == Some(&b']') {
            self.pos += 1;
            return Ok(JsonValue::Array(items));
        }
        loop {
            items.push(self.parse_value()?);
            self.skip_ws();
            match self.bytes.get(self.pos) {
                Some(b',') => self.pos += 1,
                Some(b']') => {
                    self.pos += 1;
                    return Ok(JsonValue::Array(items));
                }
                _ => return Err(format!("expected ',' or ']' at {}", self.pos)),
            }
        }
    }

    fn parse_object(&mut self) -> Result<JsonValue, String> {
        if self.depth >= MAX_NESTING_DEPTH {
            return Err(format!(
                "maximum nesting depth ({MAX_NESTING_DEPTH}) exceeded at byte {}",
                self.pos
            ));
        }
        self.depth += 1;
        let res = self.parse_object_inner();
        self.depth -= 1;
        res
    }

    fn parse_object_inner(&mut self) -> Result<JsonValue, String> {
        self.pos += 1;
        let mut entries = Vec::new();
        self.skip_ws();
        if self.bytes.get(self.pos) == Some(&b'}') {
            self.pos += 1;
            return Ok(JsonValue::Object(entries));
        }
        loop {
            self.skip_ws();
            if self.bytes.get(self.pos) != Some(&b'"') {
                return Err(format!("expected string key at {}", self.pos));
            }
            let key = self.parse_string()?;
            self.skip_ws();
            if self.bytes.get(self.pos) != Some(&b':') {
                return Err(format!("expected ':' at {}", self.pos));
            }
            self.pos += 1;
            let val = self.parse_value()?;
            entries.push((key, val));
            self.skip_ws();
            match self.bytes.get(self.pos) {
                Some(b',') => self.pos += 1,
                Some(b'}') => {
                    self.pos += 1;
                    return Ok(JsonValue::Object(entries));
                }
                _ => return Err(format!("expected ',' or '}}' at {}", self.pos)),
            }
        }
    }

    fn parse_number(&mut self) -> Result<JsonValue, String> {
        let start = self.pos;
        if self.bytes.get(self.pos) == Some(&b'-') {
            self.pos += 1;
        }
        match self.bytes.get(self.pos) {
            Some(b'0') => {
                self.pos += 1;
                if matches!(self.bytes.get(self.pos), Some(b'0'..=b'9')) {
                    return Err(format!(
                        "leading zeros are not allowed in JSON number at byte {start}"
                    ));
                }
            }
            Some(b'1'..=b'9') => {
                self.pos += 1;
                while matches!(self.bytes.get(self.pos), Some(b'0'..=b'9')) {
                    self.pos += 1;
                }
            }
            _ => {
                return Err(format!("expected digit in number at byte {}", self.pos));
            }
        }
        if self.bytes.get(self.pos) == Some(&b'.') {
            self.pos += 1;
            if !matches!(self.bytes.get(self.pos), Some(b'0'..=b'9')) {
                return Err(format!(
                    "expected digit after decimal point at byte {}",
                    self.pos
                ));
            }
            while matches!(self.bytes.get(self.pos), Some(b'0'..=b'9')) {
                self.pos += 1;
            }
        }
        if matches!(self.bytes.get(self.pos), Some(b'e' | b'E')) {
            self.pos += 1;
            if matches!(self.bytes.get(self.pos), Some(b'+' | b'-')) {
                self.pos += 1;
            }
            if !matches!(self.bytes.get(self.pos), Some(b'0'..=b'9')) {
                return Err(format!("expected digit in exponent at byte {}", self.pos));
            }
            while matches!(self.bytes.get(self.pos), Some(b'0'..=b'9')) {
                self.pos += 1;
            }
        }
        let s = &self.input[start..self.pos];
        let n = s
            .parse::<f64>()
            .map_err(|_| format!("invalid number '{s}'"))?;
        if !n.is_finite() {
            return Err(format!(
                "number '{s}' out of finite f64 range at byte {start}"
            ));
        }
        Ok(JsonValue::Number(n))
    }
}

#[cfg(test)]
mod tests {
    use super::JsonValue;

    #[test]
    fn primitives_and_accessors() {
        let doc = JsonValue::parse(
            r#"{"null_v":null,"bool_v":true,"int_v":42,"neg_v":-7,"str_v":"trench","arr":[1,2]}"#,
        )
        .expect("valid json");

        assert_eq!(doc.get("null_v"), Some(&JsonValue::Null));
        assert_eq!(doc.get("bool_v").and_then(JsonValue::as_bool), Some(true));
        assert_eq!(doc.get("int_v").and_then(JsonValue::as_i64), Some(42));
        assert_eq!(doc.get("int_v").and_then(JsonValue::as_usize), Some(42));
        assert_eq!(doc.get("neg_v").and_then(JsonValue::as_i64), Some(-7));
        assert_eq!(doc.get("neg_v").and_then(JsonValue::as_usize), None);
        assert_eq!(doc.get("str_v").and_then(JsonValue::as_str), Some("trench"));
        assert_eq!(
            doc.get("arr").and_then(JsonValue::as_array).map(<[_]>::len),
            Some(2)
        );
        assert_eq!(doc.as_object().map(<[_]>::len), Some(6));
    }

    #[test]
    fn utf16_surrogate_pairs_decode() {
        let val = JsonValue::parse(r#""\uD83D\uDE80 Trench \u3042 \uD83C\uDF89""#)
            .expect("surrogate pair should decode");
        assert_eq!(val.as_str(), Some("🚀 Trench あ 🎉"));

        let roundtrip = JsonValue::parse(&val.stringify()).expect("roundtrip");
        assert_eq!(roundtrip, val);
    }

    #[test]
    fn invalid_lone_surrogates_and_bad_hex_rejected() {
        let invalid_inputs = [
            r#""\uD83D""#,
            r#""\uD83Dx""#,
            r#""\uD83D\u0041""#,
            r#""\uD83D\uD83D""#,
            r#""\uDE80""#,
            r#""\uDC00\uD800""#,
            r#""\u12""#,
            r#""\u+123""#,
            r#""\u123G""#,
        ];
        for src in invalid_inputs {
            assert!(
                JsonValue::parse(src).is_err(),
                "expected error for invalid unicode escape: {src}"
            );
        }
    }

    #[test]
    fn control_character_escapes_and_roundtrip() {
        let parsed = JsonValue::parse(r#""quote:\" slash:\\ solidus:\/ \b\f\n\r\t\u0000\u001f""#)
            .expect("valid escapes");
        let expected = "quote:\" slash:\\ solidus:/ \u{0008}\u{000c}\n\r\t\u{0000}\u{001f}";
        assert_eq!(parsed.as_str(), Some(expected));

        let encoded = parsed.stringify();
        assert!(encoded.contains(r#"\b"#));
        assert!(encoded.contains(r#"\f"#));
        assert!(encoded.contains(r#"\u0000"#));
        assert!(encoded.contains(r#"\u001f"#));
        assert_eq!(JsonValue::parse(&encoded).expect("re-parse"), parsed);
    }

    #[test]
    fn unescaped_control_characters_in_strings_rejected() {
        let raw_newline = "\"line1\nline2\"";
        let raw_tab = "\"col1\tcol2\"";
        let raw_nul = "\"nul\0byte\"";
        let raw_us = "\"unit\x1fsep\"";

        for bad in [raw_newline, raw_tab, raw_nul, raw_us] {
            assert!(
                JsonValue::parse(bad).is_err(),
                "unescaped control char must be rejected"
            );
        }
    }

    #[test]
    fn rfc8259_numbers_and_exponent_notation() {
        let cases: &[(&str, f64)] = &[
            ("0", 0.0),
            ("-0", 0.0),
            ("-42", -42.0),
            ("0.25", 0.25),
            ("-0.125", -0.125),
            ("1.25e-4", 1.25e-4),
            ("3E+5", 300_000.0),
            ("1e0", 1.0),
            ("-2.5E-3", -0.0025),
            ("9007199254740991", 9_007_199_254_740_991.0),
        ];

        for &(src, expected) in cases {
            let v = JsonValue::parse(src).unwrap_or_else(|e| panic!("failed on {src}: {e}"));
            let actual = v.as_f64().expect("number");
            assert!(
                (actual - expected).abs() <= 1e-12,
                "mismatch for {src}: got {actual}, expected {expected}"
            );
        }
    }

    #[test]
    fn rfc8259_invalid_numbers_rejected() {
        let invalid_numbers = [
            "01",
            "-01",
            "00",
            "+1",
            "+0",
            "-",
            ".5",
            "-.5",
            "1.",
            "1.e5",
            "1e",
            "1e+",
            "1E-",
            "1.2.3",
            "1e500",
            "-1e500",
            "NaN",
            "Infinity",
            "-Infinity",
        ];
        for src in invalid_numbers {
            assert!(
                JsonValue::parse(src).is_err(),
                "expected invalid number rejection for: {src}"
            );
        }
    }

    #[test]
    fn malformed_json_syntax_rejected() {
        let invalid_docs = [
            "",
            "   \n\t ",
            "true false",
            "[1, 2,]",
            "[,]",
            r#"{"a": 1,}"#,
            r#"{1: "a"}"#,
            r#"{"a" 1}"#,
            r#"{"a": 1"#,
            "[1, 2",
            r#""unterminated"#,
            r#""bad \x41 escape""#,
            "tru",
            "nul",
            "fals",
        ];
        for src in invalid_docs {
            assert!(
                JsonValue::parse(src).is_err(),
                "expected syntax error for: {src}"
            );
        }
    }

    #[test]
    fn nesting_depth_allows_up_to_128() {
        let open = "[".repeat(128);
        let close = "]".repeat(128);
        let input = format!("{open}7{close}");
        let parsed = JsonValue::parse(&input).expect("depth 128 should succeed");
        assert!(parsed.as_array().is_some());

        // Sibling arrays at exact depth 128 should also succeed (depth counter properly balanced).
        let outer_open = "[".repeat(127);
        let outer_close = "]".repeat(127);
        let siblings = format!("{outer_open}[1],[2]{outer_close}");
        assert!(JsonValue::parse(&siblings).is_ok());
    }

    #[test]
    fn nesting_depth_exceeding_128_returns_err_without_overflow() {
        let arr_129 = format!("{}0{}", "[".repeat(129), "]".repeat(129));
        assert!(JsonValue::parse(&arr_129).is_err());

        let obj_129 = format!("{}0{}", r#"{"k":"#.repeat(129), "}".repeat(129));
        assert!(JsonValue::parse(&obj_129).is_err());

        // Extreme malicious input must fail immediately at depth 129 without stack overflow.
        let deep_attack = "[".repeat(10_000);
        assert!(JsonValue::parse(&deep_attack).is_err());
    }

    #[test]
    fn json_pointer_resolves_trench_paths_and_rfc6901_escapes() {
        let doc = JsonValue::parse(
            r##"{
                "vector": { "alignment": 0.94 },
                "faults": [
                    { "hint": "align left edge to 8px grid", "targets": ["#hero", ".cta"] }
                ],
                "": "empty-key",
                "a/b": "slash-key",
                "m~n": "tilde-key",
                "~1": "literal-tilde-one"
            }"##,
        )
        .expect("valid json");

        assert_eq!(doc.pointer(""), Some(&doc));
        assert_eq!(
            doc.pointer("/vector/alignment").and_then(JsonValue::as_f64),
            Some(0.94)
        );
        assert_eq!(
            doc.pointer("/faults/0/hint").and_then(JsonValue::as_str),
            Some("align left edge to 8px grid")
        );
        assert_eq!(
            doc.pointer("/faults/0/targets/1")
                .and_then(JsonValue::as_str),
            Some(".cta")
        );
        assert_eq!(
            doc.pointer("/").and_then(JsonValue::as_str),
            Some("empty-key")
        );
        assert_eq!(
            doc.pointer("/a~1b").and_then(JsonValue::as_str),
            Some("slash-key")
        );
        assert_eq!(
            doc.pointer("/m~0n").and_then(JsonValue::as_str),
            Some("tilde-key")
        );
        // RFC 6901 §4: "~01" must unescape to "~1", never "/".
        assert_eq!(
            doc.pointer("/~01").and_then(JsonValue::as_str),
            Some("literal-tilde-one")
        );
    }

    #[test]
    fn json_pointer_rejects_invalid_tokens_and_missing_paths() {
        let doc = JsonValue::parse(r#"{"faults":[{"hint":"ok"}]}"#).expect("valid");

        assert_eq!(doc.pointer("faults/0/hint"), None);
        assert_eq!(doc.pointer("/faults/00/hint"), None);
        assert_eq!(doc.pointer("/faults/01/hint"), None);
        assert_eq!(doc.pointer("/faults/-/hint"), None);
        assert_eq!(doc.pointer("/faults/5"), None);
        assert_eq!(doc.pointer("/faults/0/hint/deep"), None);
        assert_eq!(doc.pointer("/bad~2escape"), None);
        assert_eq!(doc.pointer("/trailing~"), None);
    }

    #[test]
    fn stringify_pretty_formatting_and_roundtrip() {
        let doc = JsonValue::Object(vec![
            ("overall".into(), JsonValue::Number(0.92)),
            (
                "vector".into(),
                JsonValue::Object(vec![("alignment".into(), JsonValue::Number(1.0))]),
            ),
            ("empty_arr".into(), JsonValue::Array(vec![])),
            ("empty_obj".into(), JsonValue::Object(vec![])),
            (
                "tags".into(),
                JsonValue::Array(vec![
                    JsonValue::Str("🚀".into()),
                    JsonValue::Bool(true),
                    JsonValue::Null,
                ]),
            ),
        ]);

        let pretty2 = doc.stringify_pretty(2);
        let expected = "{\n  \"overall\": 0.92,\n  \"vector\": {\n    \"alignment\": 1\n  },\n  \"empty_arr\": [],\n  \"empty_obj\": {},\n  \"tags\": [\n    \"🚀\",\n    true,\n    null\n  ]\n}";
        assert_eq!(pretty2, expected);

        let reparsed2 = JsonValue::parse(&pretty2).expect("roundtrip indent 2");
        assert_eq!(reparsed2, doc);

        let pretty4 = doc.stringify_pretty(4);
        assert!(pretty4.contains("\n    \"vector\": {\n        \"alignment\": 1\n    }"));
        let reparsed4 = JsonValue::parse(&pretty4).expect("roundtrip indent 4");
        assert_eq!(reparsed4, doc);
    }

    #[test]
    fn non_finite_numbers_serialize_safely_as_null() {
        let v = JsonValue::Array(vec![
            JsonValue::Number(f64::NAN),
            JsonValue::Number(f64::INFINITY),
            JsonValue::Number(f64::NEG_INFINITY),
        ]);
        assert_eq!(v.stringify(), "[null,null,null]");
        assert_eq!(v.stringify_pretty(2), "[\n  null,\n  null,\n  null\n]");
    }
}
