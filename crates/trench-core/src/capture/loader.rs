use std::path::{Path, PathBuf};

const DATA_HTML_UTF8_PREFIX: &str = "data:text/html;charset=utf-8,";
const HEX_UPPER: &[u8; 16] = b"0123456789ABCDEF";

const STABILIZATION_JS: &str = r#"(() => {
  const styleId = "__trench_freeze";
  if (typeof document !== "undefined") {
    let style = document.getElementById(styleId);
    if (!style) {
      style = document.createElement("style");
      style.id = styleId;
      style.textContent =
        "*, *::before, *::after { " +
        "animation: none !important; " +
        "animation-duration: 0s !important; " +
        "animation-delay: 0s !important; " +
        "transition: none !important; " +
        "transition-duration: 0s !important; " +
        "transition-delay: 0s !important; " +
        "caret-color: transparent !important; " +
        "scroll-behavior: auto !important; " +
        "}";
      const root = document.head || document.documentElement;
      if (root) {
        root.appendChild(style);
      }
    }
    if (typeof document.getAnimations === "function") {
      for (const anim of document.getAnimations()) {
        anim.cancel();
      }
    }
  }
  if (typeof window !== "undefined") {
    window.scrollTo(0, 0);
  }
  let fontTimer = null;
  const fontsReady =
    typeof document !== "undefined" && document.fonts && document.fonts.ready
      ? Promise.race([
          Promise.resolve(document.fonts.ready).catch(() => {}),
          new Promise((resolve) => {
            fontTimer = setTimeout(resolve, 3000);
          }),
        ]).finally(() => {
          if (fontTimer !== null) {
            clearTimeout(fontTimer);
          }
        })
      : Promise.resolve();
  return fontsReady.then(() => {
    if (typeof window !== "undefined") {
      window.scrollTo(0, 0);
    }
    if (typeof document !== "undefined" && document.documentElement) {
      void document.documentElement.getBoundingClientRect();
    }
    return true;
  });
})()"#;

/// Resolves a measurement target (HTTP/HTTPS URL, `data:text/html` URL, `file://` URL,
/// or relative/absolute local filesystem path) into a validated, canonical URL suitable
/// for CDP navigation.
pub fn resolve_target_to_url(input: &str) -> Result<String, String> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err("empty target input".to_string());
    }
    if trimmed.contains('\0') {
        return Err("target input contains NUL byte".to_string());
    }

    if let Some((scheme, rest)) = extract_uri_scheme(trimmed) {
        let scheme_lower = scheme.to_ascii_lowercase();
        return match scheme_lower.as_str() {
            "http" | "https" => validate_http_url(&scheme_lower, rest),
            "data" => validate_data_html_url(rest),
            "file" => validate_file_url(rest),
            _ => Err(format!(
                "unsupported or dangerous URL scheme '{scheme_lower}:'"
            )),
        };
    }

    resolve_local_path_to_file_url(Path::new(trimmed))
}

/// Converts a raw HTML string into an RFC 3986 percent-encoded
/// `data:text/html;charset=utf-8,...` URL.
pub fn inline_html_to_data_url(html: &str) -> String {
    let bytes = html.as_bytes();
    let mut url = String::with_capacity(DATA_HTML_UTF8_PREFIX.len() + bytes.len() * 3);
    url.push_str(DATA_HTML_UTF8_PREFIX);
    for &b in bytes {
        if is_rfc3986_unreserved(b) {
            url.push(b as char);
        } else {
            push_percent_encoded(&mut url, b);
        }
    }
    url
}

/// Returns a deterministic Promise-based JavaScript snippet that disables CSS
/// animations, transitions, smooth scrolling, and caret blinking via
/// `<style id="__trench_freeze">`, resets scroll position to `(0, 0)`, and awaits
/// `document.fonts && document.fonts.ready` before layout snapshot capture.
pub fn stabilization_script() -> &'static str {
    STABILIZATION_JS
}

#[inline]
fn is_rfc3986_unreserved(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~')
}

#[inline]
fn push_percent_encoded(out: &mut String, byte: u8) {
    out.push('%');
    out.push(HEX_UPPER[(byte >> 4) as usize] as char);
    out.push(HEX_UPPER[(byte & 0x0F) as usize] as char);
}

fn extract_uri_scheme(s: &str) -> Option<(&str, &str)> {
    let colon_idx = s.find(':')?;
    let candidate = &s[..colon_idx];
    let rest = &s[colon_idx + 1..];
    let bytes = candidate.as_bytes();
    if bytes.is_empty() || !bytes[0].is_ascii_alphabetic() {
        return None;
    }
    if !bytes[1..]
        .iter()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'))
    {
        return None;
    }
    // Treat Windows drive letter prefixes such as `C:\...` or `C:/...` as local paths.
    if candidate.len() == 1 && (cfg!(windows) || rest.starts_with('/') || rest.starts_with('\\')) {
        return None;
    }
    Some((candidate, rest))
}

fn validate_http_url(scheme_lower: &str, rest: &str) -> Result<String, String> {
    let Some(after_slashes) = rest.strip_prefix("//") else {
        return Err(format!(
            "invalid {scheme_lower} URL: missing '//' authority prefix"
        ));
    };
    if rest
        .chars()
        .any(|c| c.is_ascii_whitespace() || c.is_ascii_control())
    {
        return Err(format!(
            "invalid {scheme_lower} URL: contains whitespace or control characters"
        ));
    }

    let authority_end = after_slashes
        .find(['/', '?', '#'])
        .unwrap_or(after_slashes.len());
    let authority = &after_slashes[..authority_end];
    if authority.is_empty() {
        return Err(format!("invalid {scheme_lower} URL: missing host"));
    }

    let host_port = match authority.split_once('@') {
        Some((userinfo, hp)) => {
            if userinfo.is_empty() || hp.contains('@') {
                return Err(format!(
                    "invalid {scheme_lower} URL: malformed userinfo in authority"
                ));
            }
            hp
        }
        None => authority,
    };

    if host_port.starts_with('[') {
        let Some(close_bracket) = host_port.find(']') else {
            return Err(format!("invalid {scheme_lower} URL: unclosed IPv6 bracket"));
        };
        let ipv6_body = &host_port[1..close_bracket];
        if ipv6_body.is_empty()
            || !ipv6_body.contains(':')
            || !ipv6_body
                .bytes()
                .all(|b| b.is_ascii_hexdigit() || b == b':' || b == b'.')
        {
            return Err(format!(
                "invalid {scheme_lower} URL: malformed IPv6 host literal"
            ));
        }
        let after_bracket = &host_port[close_bracket + 1..];
        if !after_bracket.is_empty() {
            let Some(port_str) = after_bracket.strip_prefix(':') else {
                return Err(format!(
                    "invalid {scheme_lower} URL: unexpected characters after IPv6 host"
                ));
            };
            validate_port(port_str, scheme_lower)?;
        }
    } else {
        if host_port.contains(['[', ']']) {
            return Err(format!(
                "invalid {scheme_lower} URL: unexpected bracket in host"
            ));
        }
        let host = match host_port.split_once(':') {
            Some((h, port_str)) => {
                validate_port(port_str, scheme_lower)?;
                h
            }
            None => host_port,
        };
        if host.is_empty()
            || host.starts_with('.')
            || host.contains("..")
            || host.chars().any(|c| {
                matches!(
                    c,
                    '\\' | '<' | '>' | '"' | '\'' | '`' | '{' | '}' | '|' | '^'
                )
            })
        {
            return Err(format!("invalid {scheme_lower} URL: invalid host '{host}'"));
        }
    }

    Ok(format!("{scheme_lower}:{rest}"))
}

fn validate_port(port_str: &str, scheme_lower: &str) -> Result<(), String> {
    if port_str.is_empty() || !port_str.bytes().all(|b| b.is_ascii_digit()) {
        return Err(format!(
            "invalid {scheme_lower} URL: invalid port '{port_str}'"
        ));
    }
    let port: u16 = port_str
        .parse()
        .map_err(|_| format!("invalid {scheme_lower} URL: port '{port_str}' out of range"))?;
    if port == 0 {
        return Err(format!("invalid {scheme_lower} URL: port cannot be 0"));
    }
    Ok(())
}

fn validate_data_html_url(rest: &str) -> Result<String, String> {
    if rest.chars().any(|c| c.is_ascii_control()) {
        return Err("invalid data URL: contains control characters".to_string());
    }
    let Some((meta, payload)) = rest.split_once(',') else {
        return Err("invalid data URL: missing ',' payload separator".to_string());
    };
    if meta.chars().any(|c| c.is_ascii_whitespace()) {
        return Err("invalid data URL: whitespace in media-type header".to_string());
    }

    let mut parts = meta.split(';');
    let media_type = parts.next().unwrap_or("");
    if !media_type.eq_ignore_ascii_case("text/html") {
        return Err(format!(
            "unsupported data URL media type '{media_type}': only 'data:text/html' is allowed"
        ));
    }

    let mut is_base64 = false;
    for param in parts {
        if param.is_empty() {
            return Err("invalid data URL: empty parameter in media-type header".to_string());
        }
        if param.eq_ignore_ascii_case("base64") {
            is_base64 = true;
        } else if let Some((k, v)) = param.split_once('=') {
            if k.is_empty() || v.is_empty() {
                return Err(format!("invalid data URL parameter '{param}'"));
            }
        } else {
            return Err(format!("invalid data URL parameter '{param}'"));
        }
    }

    if is_base64
        && !payload
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'=' | b'%'))
    {
        return Err("invalid data URL: malformed base64 payload".to_string());
    }

    Ok(format!("data:{rest}"))
}

fn validate_file_url(rest: &str) -> Result<String, String> {
    let Some(after_slashes) = rest.strip_prefix("//") else {
        return Err("invalid file URL: missing '//' authority prefix".to_string());
    };
    if after_slashes
        .chars()
        .any(|c| c.is_ascii_whitespace() || c.is_ascii_control())
    {
        return Err(
            "invalid file URL: contains unencoded whitespace or control characters".to_string(),
        );
    }

    let (before_fragment, fragment) = match after_slashes.split_once('#') {
        Some((b, f)) => (b, Some(f)),
        None => (after_slashes, None),
    };
    let (authority_and_path, query) = match before_fragment.split_once('?') {
        Some((ap, q)) => (ap, Some(q)),
        None => (before_fragment, None),
    };

    let Some(slash_idx) = authority_and_path.find('/') else {
        return Err("invalid file URL: missing path component".to_string());
    };
    let authority = &authority_and_path[..slash_idx];
    let encoded_path = &authority_and_path[slash_idx..];

    if !authority.is_empty() && !authority.eq_ignore_ascii_case("localhost") {
        return Err(format!(
            "invalid file URL: unsupported non-local host '{authority}'"
        ));
    }

    let decoded_bytes = percent_decode(encoded_path)?;
    if decoded_bytes.contains(&0) {
        return Err("invalid file URL: path contains NUL byte".to_string());
    }

    let local_path = decoded_file_bytes_to_path(decoded_bytes)?;
    let mut canonical_url = resolve_local_path_to_file_url(&local_path)?;
    if let Some(q) = query {
        canonical_url.push('?');
        canonical_url.push_str(q);
    }
    if let Some(f) = fragment {
        canonical_url.push('#');
        canonical_url.push_str(f);
    }
    Ok(canonical_url)
}

fn percent_decode(input: &str) -> Result<Vec<u8>, String> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            if i + 2 >= bytes.len() {
                return Err(format!("invalid percent-encoding in '{input}'"));
            }
            let hi = decode_hex_nibble(bytes[i + 1])
                .ok_or_else(|| format!("invalid percent-encoding in '{input}'"))?;
            let lo = decode_hex_nibble(bytes[i + 2])
                .ok_or_else(|| format!("invalid percent-encoding in '{input}'"))?;
            out.push((hi << 4) | lo);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    Ok(out)
}

#[inline]
fn decode_hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

#[cfg(unix)]
fn decoded_file_bytes_to_path(decoded_bytes: Vec<u8>) -> Result<PathBuf, String> {
    use std::os::unix::ffi::OsStrExt;
    Ok(PathBuf::from(std::ffi::OsStr::from_bytes(&decoded_bytes)))
}

#[cfg(not(unix))]
fn decoded_file_bytes_to_path(decoded_bytes: Vec<u8>) -> Result<PathBuf, String> {
    let path_str = String::from_utf8(decoded_bytes)
        .map_err(|_| "invalid file URL: path is not valid UTF-8".to_string())?;
    let bytes = path_str.as_bytes();
    let normalized = if bytes.len() >= 3
        && bytes[0] == b'/'
        && bytes[1].is_ascii_alphabetic()
        && bytes[2] == b':'
    {
        &path_str[1..]
    } else {
        &path_str
    };
    Ok(PathBuf::from(normalized))
}

fn resolve_local_path_to_file_url(path: &Path) -> Result<String, String> {
    if !path.exists() {
        return Err(format!(
            "local target file does not exist: '{}'",
            path.display()
        ));
    }
    let canonical = std::fs::canonicalize(path).map_err(|e| {
        format!(
            "failed to canonicalize local target path '{}': {e}",
            path.display()
        )
    })?;
    if !canonical.is_file() {
        return Err(format!(
            "local target path is not a regular file: '{}'",
            canonical.display()
        ));
    }
    canonical_path_to_file_url(&canonical)
}

#[cfg(unix)]
fn canonical_path_to_file_url(canonical: &Path) -> Result<String, String> {
    use std::os::unix::ffi::OsStrExt;
    let bytes = canonical.as_os_str().as_bytes();
    if !bytes.starts_with(b"/") {
        return Err(format!(
            "canonical path is not absolute: '{}'",
            canonical.display()
        ));
    }
    let mut url = String::with_capacity(7 + bytes.len() * 2);
    url.push_str("file://");
    for &b in bytes {
        if b == b'/' || is_rfc3986_unreserved(b) {
            url.push(b as char);
        } else {
            push_percent_encoded(&mut url, b);
        }
    }
    Ok(url)
}

#[cfg(not(unix))]
fn canonical_path_to_file_url(canonical: &Path) -> Result<String, String> {
    let raw = canonical
        .to_str()
        .ok_or_else(|| "canonical path contains invalid UTF-8".to_string())?;
    let stripped = raw.strip_prefix(r"\\?\").unwrap_or(raw);
    let normalized = stripped.replace('\\', "/");
    let mut url = String::with_capacity(8 + normalized.len() * 2);
    url.push_str("file:///");
    let bytes = normalized.as_bytes();
    for (i, &b) in bytes.iter().enumerate() {
        let is_drive_colon = i == 1 && b == b':' && bytes[0].is_ascii_alphabetic();
        if b == b'/' || is_drive_colon || is_rfc3986_unreserved(b) {
            url.push(b as char);
        } else {
            push_percent_encoded(&mut url, b);
        }
    }
    Ok(url)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Component;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static TEST_COUNTER: AtomicUsize = AtomicUsize::new(0);

    struct TempTestDir {
        path: PathBuf,
    }

    impl TempTestDir {
        fn new(label: &str) -> Self {
            let id = TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
            let dir_name = format!(
                "__trench_loader_test_{}_{}_{}",
                std::process::id(),
                id,
                label
            );
            let path = std::env::temp_dir().join(dir_name);
            std::fs::create_dir_all(&path).expect("failed to create temporary test directory");
            Self { path }
        }
    }

    impl Drop for TempTestDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.path);
        }
    }

    #[test]
    fn resolves_valid_http_and_https_urls() {
        assert_eq!(
            resolve_target_to_url("  http://localhost:3000  ").unwrap(),
            "http://localhost:3000"
        );
        assert_eq!(
            resolve_target_to_url("https://example.com/dashboard?view=grid&v=2#metrics").unwrap(),
            "https://example.com/dashboard?view=grid&v=2#metrics"
        );
        assert_eq!(
            resolve_target_to_url("HTTP://127.0.0.1:4173/index.html").unwrap(),
            "http://127.0.0.1:4173/index.html"
        );
        assert_eq!(
            resolve_target_to_url("http://[::1]:8080/ui").unwrap(),
            "http://[::1]:8080/ui"
        );
    }

    #[test]
    fn rejects_malformed_http_and_https_urls() {
        for bad in [
            "http://",
            "https:///missing-host",
            "http:localhost:3000",
            "http://:8080/app",
            "http://localhost:0",
            "http://localhost:70000",
            "http://localhost:notaport",
            "https://exa mple.com/page",
            "http://[::1/unclosed",
        ] {
            assert!(
                resolve_target_to_url(bad).is_err(),
                "expected malformed HTTP(S) URL '{bad}' to be rejected"
            );
        }
    }

    #[test]
    fn rejects_dangerous_and_unsupported_schemes() {
        for dangerous in [
            "javascript:alert(1)",
            "JAVASCRIPT:void(0)",
            "vbscript:MsgBox(1)",
            "ftp://ftp.example.com/index.html",
            "ftps://ftp.example.com/index.html",
            "about:blank",
            "chrome://settings",
            "mailto:test@example.com",
            "ws://localhost:9222/devtools/page/1",
        ] {
            let err = resolve_target_to_url(dangerous)
                .expect_err(&format!("scheme '{dangerous}' must be rejected"));
            assert!(
                err.contains("scheme"),
                "unexpected error message for '{dangerous}': {err}"
            );
        }
    }

    #[test]
    fn rejects_empty_whitespace_and_nul_inputs() {
        assert!(resolve_target_to_url("").is_err());
        assert!(resolve_target_to_url("   \t\n  ").is_err());
        assert!(resolve_target_to_url("https://example.com/\0bad").is_err());
    }

    #[test]
    fn validates_data_text_html_and_rejects_non_html_data_urls() {
        assert_eq!(
            resolve_target_to_url("data:text/html,<h1>Hello</h1>").unwrap(),
            "data:text/html,<h1>Hello</h1>"
        );
        assert_eq!(
            resolve_target_to_url("DATA:text/html;charset=utf-8,%3Ch1%3EOk%3C%2Fh1%3E").unwrap(),
            "data:text/html;charset=utf-8,%3Ch1%3EOk%3C%2Fh1%3E"
        );
        assert_eq!(
            resolve_target_to_url("data:text/html;base64,PGgxPk9rPC9oMT4=").unwrap(),
            "data:text/html;base64,PGgxPk9rPC9oMT4="
        );

        for invalid_data in [
            "data:text/plain,hello",
            "data:image/svg+xml,<svg></svg>",
            "data:application/javascript,alert(1)",
            "data:,hello",
            "data:text/html",
            "data:text/html;,<h1>empty-param</h1>",
        ] {
            assert!(
                resolve_target_to_url(invalid_data).is_err(),
                "expected data URL '{invalid_data}' to be rejected"
            );
        }
    }

    #[test]
    fn converts_local_path_with_spaces_japanese_utf8_and_symbols_to_file_url() {
        let tmp = TempTestDir::new("utf8_space_symbols");
        let nested_dir = tmp.path.join("UI 検証 dir");
        std::fs::create_dir_all(&nested_dir).unwrap();
        let file_path = nested_dir.join("日本語 画面 #1 & (test).html");
        std::fs::write(&file_path, "<!doctype html><h1>Trench</h1>").unwrap();

        let url = resolve_target_to_url(file_path.to_str().unwrap()).unwrap();
        assert!(url.starts_with("file:///"), "unexpected URL: {url}");
        assert!(
            url.contains("UI%20%E6%A4%9C%E8%A8%BC%20dir/"),
            "expected RFC 3986 encoded directory segment in {url}"
        );
        assert!(
            url.ends_with(
                "/%E6%97%A5%E6%9C%AC%E8%AA%9E%20%E7%94%BB%E9%9D%A2%20%231%20%26%20%28test%29.html"
            ),
            "expected RFC 3986 encoded filename in {url}"
        );
    }

    #[test]
    fn resolves_relative_local_path_and_canonicalizes_dot_segments() {
        let tmp = TempTestDir::new("relative");
        let sub = tmp.path.join("nested");
        std::fs::create_dir_all(&sub).unwrap();
        let target_file = sub.join("page.html");
        std::fs::write(&target_file, "<!doctype html><main>ok</main>").unwrap();

        let non_canonical = sub.join("..").join("nested").join(".").join("page.html");
        let expected = resolve_target_to_url(target_file.to_str().unwrap()).unwrap();
        assert_eq!(
            resolve_target_to_url(non_canonical.to_str().unwrap()).unwrap(),
            expected
        );

        let cwd = std::env::current_dir().unwrap().canonicalize().unwrap();
        let canonical_target = target_file.canonicalize().unwrap();
        if let Some(rel_path) = make_relative_path(&cwd, &canonical_target) {
            assert!(
                rel_path.is_relative(),
                "expected relative path, got {}",
                rel_path.display()
            );
            assert_eq!(
                resolve_target_to_url(rel_path.to_str().unwrap()).unwrap(),
                expected
            );
        }
    }

    fn make_relative_path(base: &Path, target: &Path) -> Option<PathBuf> {
        let mut base_comps = base.components();
        let mut target_comps = target.components();
        match (base_comps.next(), target_comps.next()) {
            (Some(a), Some(b)) if a == b => {}
            _ => return None,
        }
        let base_rest: Vec<Component<'_>> = base_comps.collect();
        let target_rest: Vec<Component<'_>> = target_comps.collect();
        let mut rel = PathBuf::new();
        for _ in &base_rest {
            rel.push("..");
        }
        for comp in target_rest {
            rel.push(comp.as_os_str());
        }
        Some(rel)
    }

    #[test]
    fn validates_and_roundtrips_file_urls_and_rejects_invalid_file_urls() {
        let tmp = TempTestDir::new("file_url");
        let file_path = tmp.path.join("sample ファイル.html");
        std::fs::write(&file_path, "<!doctype html><p>ok</p>").unwrap();

        let resolved = resolve_target_to_url(file_path.to_str().unwrap()).unwrap();
        assert_eq!(resolve_target_to_url(&resolved).unwrap(), resolved);

        let localhost_variant = resolved.replacen("file:///", "file://localhost/", 1);
        assert_eq!(resolve_target_to_url(&localhost_variant).unwrap(), resolved);

        let with_query_and_frag = format!("{resolved}?theme=dark#section-1");
        assert_eq!(
            resolve_target_to_url(&with_query_and_frag).unwrap(),
            with_query_and_frag
        );

        for bad_file_url in [
            "file://remote-host.example.com/share/index.html",
            "file:/missing-double-slash.html",
            "file:///tmp/unencoded space.html",
            "file:///tmp/bad%ZZencoding.html",
        ] {
            assert!(
                resolve_target_to_url(bad_file_url).is_err(),
                "expected invalid file URL '{bad_file_url}' to be rejected"
            );
        }
    }

    #[test]
    fn returns_error_for_nonexistent_files_and_directories() {
        let tmp = TempTestDir::new("missing");
        let missing = tmp.path.join("does_not_exist.html");
        assert!(resolve_target_to_url(missing.to_str().unwrap()).is_err());
        assert!(resolve_target_to_url("__definitely_nonexistent_relative_file__.html").is_err());

        // Directories must be rejected as non-file targets.
        assert!(resolve_target_to_url(tmp.path.to_str().unwrap()).is_err());
    }

    #[test]
    fn inline_html_to_data_url_encodes_html_utf8_and_reserved_characters() {
        let html =
            "<div id=\"hero\" style=\"width: 100%; color: #0f172a\">こんにちは Trench_v1.0-rc~1!</div>";
        let data_url = inline_html_to_data_url(html);

        assert!(data_url.starts_with("data:text/html;charset=utf-8,"));
        let payload = &data_url["data:text/html;charset=utf-8,".len()..];
        assert!(!payload.contains('#'), "'#' must be percent-encoded");
        assert!(!payload.contains(' '), "space must be percent-encoded");
        assert!(!payload.contains('<'), "'<' must be percent-encoded");
        assert!(payload.contains("%230f172a"));
        assert!(payload.contains("100%25"));
        assert!(payload.contains("Trench_v1.0-rc~1"));

        assert_eq!(resolve_target_to_url(&data_url).unwrap(), data_url);

        let decoded = percent_decode(payload).unwrap();
        assert_eq!(String::from_utf8(decoded).unwrap(), html);
    }

    #[test]
    fn stabilization_script_contains_freeze_style_scroll_reset_and_fonts_promise() {
        let script = stabilization_script();
        assert!(script.contains("__trench_freeze"));
        assert!(script.contains("createElement(\"style\")"));
        assert!(script.contains("animation: none !important"));
        assert!(script.contains("transition: none !important"));
        assert!(script.contains("caret-color: transparent !important"));
        assert!(script.contains("window.scrollTo(0, 0)"));
        assert!(script.contains("document.fonts && document.fonts.ready"));
        assert!(script.contains("Promise"));
        assert!(
            !script.trim_end().ends_with(';'),
            "script should be a pure Promise expression for CDP Runtime.evaluate"
        );
    }
}
