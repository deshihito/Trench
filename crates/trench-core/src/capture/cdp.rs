use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use crate::capture::loader::stabilization_script;
use crate::capture::ws::WsStream;
use crate::config::{TrenchConfig, ViewportSpec};
use crate::ir::{
    ComputedStyleSubset, DomNodeSnapshot, OverflowMode, PositionMode, RectF64, Rgba, TextBoxRect,
    ViewportSnapshot,
};
use crate::json::JsonValue;

pub const REQUIRED_COMPUTED_STYLES: [&str; 17] = [
    "display",
    "visibility",
    "opacity",
    "position",
    "z-index",
    "overflow-x",
    "overflow-y",
    "font-size",
    "font-weight",
    "line-height",
    "color",
    "background-color",
    "padding-top",
    "padding-right",
    "padding-bottom",
    "padding-left",
    "gap",
];

const DEFAULT_CHROME_CANDIDATES: &[&str] = &[
    "/usr/bin/chromium",
    "/usr/bin/google-chrome",
    "/usr/bin/chromium-browser",
    "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
    "/Applications/Chromium.app/Contents/MacOS/Chromium",
];

struct ManagedChromium {
    child: Child,
    user_data_dir: PathBuf,
}

impl Drop for ManagedChromium {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.user_data_dir);
    }
}

struct CdpSession {
    ws: WsStream,
    next_id: i64,
    timeout: Duration,
}

impl CdpSession {
    fn new(ws: WsStream, timeout_ms: u64) -> Self {
        Self {
            ws,
            next_id: 0,
            timeout: Duration::from_millis(timeout_ms.max(1_000)),
        }
    }

    fn call(&mut self, method: &str, params: JsonValue) -> Result<JsonValue, String> {
        self.next_id += 1;
        let req_id = self.next_id;
        let request = JsonValue::Object(vec![
            ("id".to_string(), JsonValue::Number(req_id as f64)),
            ("method".to_string(), JsonValue::Str(method.to_string())),
            ("params".to_string(), params),
        ]);
        self.ws.send_text(&request.stringify())?;

        let deadline = Instant::now() + self.timeout;
        loop {
            if Instant::now() > deadline {
                return Err(format!("CDP request '{method}' timed out"));
            }
            let raw = self.ws.recv_text()?;
            let msg = JsonValue::parse(&raw)?;
            if msg.get("id").and_then(JsonValue::as_i64) == Some(req_id) {
                if let Some(err) = msg.get("error") {
                    return Err(format!("CDP '{method}' error: {}", err.stringify()));
                }
                return Ok(msg.get("result").cloned().unwrap_or(JsonValue::Null));
            }
        }
    }
}

pub fn capture_viewports(
    target_url: &str,
    config: &TrenchConfig,
) -> Result<Vec<ViewportSnapshot>, String> {
    let trimmed_url = target_url.trim();
    if trimmed_url.is_empty() {
        return Err("target_url must not be empty".to_string());
    }
    if config.viewports.is_empty() {
        return Ok(Vec::new());
    }

    let mut _chromium_guard: Option<ManagedChromium> = None;
    let ws_url = match config
        .cdp_ws_url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(explicit_ws_url) => explicit_ws_url.to_string(),
        None => {
            let env_bin = std::env::var("CHROME_BIN").ok();
            let binary = resolve_chrome_binary(
                config.chrome_binary.as_deref(),
                env_bin.as_deref(),
                DEFAULT_CHROME_CANDIDATES,
            )?;
            let (mut managed, port) = spawn_headless_chromium(&binary)?;
            let discovered_url = poll_page_ws_url(&mut managed.child, port, config.timeout_ms)?;
            _chromium_guard = Some(managed);
            discovered_url
        }
    };

    let ws = WsStream::connect(&ws_url)?;
    let mut session = CdpSession::new(ws, config.timeout_ms);
    let computed_styles_param = JsonValue::Array(
        REQUIRED_COMPUTED_STYLES
            .iter()
            .map(|name| JsonValue::Str((*name).to_string()))
            .collect(),
    );

    let mut snapshots = Vec::with_capacity(config.viewports.len());
    for viewport in &config.viewports {
        session.call(
            "Emulation.setDeviceMetricsOverride",
            JsonValue::Object(vec![
                (
                    "width".to_string(),
                    JsonValue::Number(f64::from(viewport.width)),
                ),
                (
                    "height".to_string(),
                    JsonValue::Number(f64::from(viewport.height)),
                ),
                ("deviceScaleFactor".to_string(), JsonValue::Number(1.0)),
                ("mobile".to_string(), JsonValue::Bool(false)),
            ]),
        )?;

        let mut effective_url = trimmed_url.to_string();
        let nav_result = session.call(
            "Page.navigate",
            JsonValue::Object(vec![(
                "url".to_string(),
                JsonValue::Str(effective_url.clone()),
            )]),
        )?;
        if let Some(err_text) = nav_result
            .get("errorText")
            .and_then(JsonValue::as_str)
            .filter(|s| !s.is_empty())
        {
            if let Some(data_url) = fallback_file_url_to_data_url(&effective_url, err_text) {
                effective_url = data_url;
                let retry_nav = session.call(
                    "Page.navigate",
                    JsonValue::Object(vec![(
                        "url".to_string(),
                        JsonValue::Str(effective_url.clone()),
                    )]),
                )?;
                if let Some(retry_err) = retry_nav
                    .get("errorText")
                    .and_then(JsonValue::as_str)
                    .filter(|s| !s.is_empty())
                {
                    return Err(format!(
                        "Page.navigate failed for '{trimmed_url}': {retry_err}"
                    ));
                }
            } else {
                return Err(format!(
                    "Page.navigate failed for '{trimmed_url}': {err_text}"
                ));
            }
        }

        let eval_result = session.call(
            "Runtime.evaluate",
            JsonValue::Object(vec![
                (
                    "expression".to_string(),
                    JsonValue::Str(stabilization_script().to_string()),
                ),
                ("awaitPromise".to_string(), JsonValue::Bool(true)),
            ]),
        )?;
        if let Some(exc) = eval_result.get("exceptionDetails") {
            return Err(format!(
                "Runtime.evaluate stabilization script failed: {}",
                exc.stringify()
            ));
        }

        let snap_result = session.call(
            "DOMSnapshot.captureSnapshot",
            JsonValue::Object(vec![
                ("computedStyles".to_string(), computed_styles_param.clone()),
                ("includePaintOrder".to_string(), JsonValue::Bool(true)),
                ("includeDOMRects".to_string(), JsonValue::Bool(true)),
            ]),
        )?;

        snapshots.push(parse_dom_snapshot_payload(viewport, &snap_result)?);
    }

    Ok(snapshots)
}

fn resolve_chrome_binary(
    config_bin: Option<&str>,
    env_bin: Option<&str>,
    fallback_candidates: &[&str],
) -> Result<PathBuf, String> {
    let mut ordered: Vec<&str> = Vec::with_capacity(2 + fallback_candidates.len());
    if let Some(b) = config_bin.map(str::trim).filter(|s| !s.is_empty()) {
        ordered.push(b);
    }
    if let Some(b) = env_bin.map(str::trim).filter(|s| !s.is_empty()) {
        ordered.push(b);
    }
    ordered.extend_from_slice(fallback_candidates);

    for cand in ordered {
        if let Some(found) = locate_executable_candidate(cand) {
            return Ok(found);
        }
    }

    Err(
        "Headless Chromium/Chrome binary not found; configure chrome_binary or set CHROME_BIN"
            .to_string(),
    )
}

fn locate_executable_candidate(candidate: &str) -> Option<PathBuf> {
    let direct = Path::new(candidate);
    if direct.is_file() {
        return Some(direct.to_path_buf());
    }
    if !candidate.contains('/') && !candidate.contains(std::path::MAIN_SEPARATOR) {
        if let Some(path_os) = std::env::var_os("PATH") {
            for dir in std::env::split_paths(&path_os) {
                let full = dir.join(candidate);
                if full.is_file() {
                    return Some(full);
                }
            }
        }
    }
    None
}

fn allocate_ephemeral_port() -> Result<u16, String> {
    let listener = TcpListener::bind("127.0.0.1:0")
        .map_err(|e| format!("failed to bind local ephemeral TCP port: {e}"))?;
    let port = listener
        .local_addr()
        .map_err(|e| format!("failed to read local TCP port: {e}"))?
        .port();
    Ok(port)
}

fn spawn_headless_chromium(binary: &Path) -> Result<(ManagedChromium, u16), String> {
    let port = allocate_ephemeral_port()?;
    let pid = std::process::id();
    let user_data_dir = PathBuf::from(format!("/tmp/trench-cdp-{pid}-{port}"));
    let _ = std::fs::remove_dir_all(&user_data_dir);
    std::fs::create_dir_all(&user_data_dir)
        .map_err(|e| format!("failed to create temporary Chromium profile directory: {e}"))?;

    let child = match Command::new(binary)
        .arg("--headless")
        .arg("--no-sandbox")
        .arg("--disable-gpu")
        .arg("--disable-dev-shm-usage")
        .arg("--no-first-run")
        .arg("--no-default-browser-check")
        .arg(format!("--user-data-dir={}", user_data_dir.display()))
        .arg(format!("--remote-debugging-port={port}"))
        .arg("about:blank")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    {
        Ok(child) => child,
        Err(e) => {
            let _ = std::fs::remove_dir_all(&user_data_dir);
            return Err(format!(
                "failed to spawn Chromium binary '{}': {e}",
                binary.display()
            ));
        }
    };

    Ok((
        ManagedChromium {
            child,
            user_data_dir,
        },
        port,
    ))
}

fn poll_page_ws_url(child: &mut Child, port: u16, timeout_ms: u64) -> Result<String, String> {
    let timeout = Duration::from_millis(timeout_ms.max(500));
    let deadline = Instant::now() + timeout;

    loop {
        if let Ok(Some(status)) = child.try_wait() {
            return Err(format!(
                "Chromium exited prematurely before CDP endpoint became ready: {status}"
            ));
        }

        let remaining = deadline.saturating_duration_since(Instant::now());
        let io_timeout = Duration::from_millis(300).min(remaining.max(Duration::from_millis(50)));
        if let Ok(body) = fetch_http_json_list(port, io_timeout) {
            if let Ok(Some(ws_url)) = extract_page_debugger_ws_url(&body) {
                return Ok(ws_url);
            }
        }

        if Instant::now() >= deadline {
            return Err(format!(
                "timed out waiting for CDP page target at http://127.0.0.1:{port}/json/list"
            ));
        }
        std::thread::sleep(Duration::from_millis(40));
    }
}

fn fetch_http_json_list(port: u16, io_timeout: Duration) -> Result<String, String> {
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let mut stream = TcpStream::connect_timeout(&addr, io_timeout).map_err(|e| e.to_string())?;
    let _ = stream.set_read_timeout(Some(io_timeout));
    let _ = stream.set_write_timeout(Some(io_timeout));

    let req = format!(
        "GET /json/list HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAccept: application/json\r\nConnection: close\r\n\r\n"
    );
    stream
        .write_all(req.as_bytes())
        .map_err(|e| e.to_string())?;

    let mut raw = Vec::with_capacity(4096);
    let mut chunk = [0_u8; 4096];
    let mut header_end: Option<usize> = None;
    let mut expected_body_len: Option<usize> = None;

    loop {
        if raw.len() > 4 * 1024 * 1024 {
            return Err("HTTP /json/list response exceeded 4 MiB limit".to_string());
        }
        let n = stream.read(&mut chunk).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        raw.extend_from_slice(&chunk[..n]);

        if header_end.is_none() {
            if let Some(pos) = find_header_boundary(&raw) {
                let end = pos + 4;
                header_end = Some(end);
                let header_text =
                    std::str::from_utf8(&raw[..pos]).map_err(|_| "invalid HTTP header UTF-8")?;
                expected_body_len = parse_http_content_length(header_text)?;
            }
        }

        if let (Some(h_end), Some(body_len)) = (header_end, expected_body_len) {
            if raw.len() >= h_end + body_len {
                break;
            }
        }
    }

    let Some(h_end) = header_end else {
        return Err("incomplete HTTP response from /json/list".to_string());
    };
    let body_bytes = match expected_body_len {
        Some(len) if raw.len() >= h_end + len => &raw[h_end..h_end + len],
        _ => &raw[h_end..],
    };
    String::from_utf8(body_bytes.to_vec()).map_err(|_| "invalid UTF-8 in /json/list body".into())
}

fn find_header_boundary(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|w| w == b"\r\n\r\n")
}

fn parse_http_content_length(header_text: &str) -> Result<Option<usize>, String> {
    let mut lines = header_text.lines();
    let status_line = lines.next().unwrap_or("");
    if !status_line.contains(" 200 ") && !status_line.ends_with(" 200") {
        return Err(format!(
            "unexpected HTTP status from /json/list: {status_line}"
        ));
    }
    for line in lines {
        if let Some((name, value)) = line.split_once(':') {
            if name.trim().eq_ignore_ascii_case("content-length") {
                if let Ok(len) = value.trim().parse::<usize>() {
                    return Ok(Some(len));
                }
            }
        }
    }
    Ok(None)
}

fn extract_page_debugger_ws_url(json_body: &str) -> Result<Option<String>, String> {
    let parsed = JsonValue::parse(json_body)?;
    let entries = parsed
        .as_array()
        .ok_or_else(|| "/json/list payload must be a JSON array".to_string())?;
    for entry in entries {
        let is_page = entry.get("type").and_then(JsonValue::as_str) == Some("page");
        if !is_page {
            continue;
        }
        if let Some(ws_url) = entry
            .get("webSocketDebuggerUrl")
            .and_then(JsonValue::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return Ok(Some(ws_url.to_string()));
        }
    }
    Ok(None)
}

pub fn parse_dom_snapshot_payload(
    viewport: &ViewportSpec,
    result: &JsonValue,
) -> Result<ViewportSnapshot, String> {
    let payload = if result.get("documents").is_none() {
        result.get("result").unwrap_or(result)
    } else {
        result
    };

    let raw_strings = payload
        .get("strings")
        .and_then(JsonValue::as_array)
        .ok_or_else(|| "DOMSnapshot payload missing 'strings' array".to_string())?;

    let mut strings: Vec<&str> = Vec::with_capacity(raw_strings.len());
    for (idx, item) in raw_strings.iter().enumerate() {
        let s = item
            .as_str()
            .ok_or_else(|| format!("DOMSnapshot strings[{idx}] is not a string"))?;
        strings.push(s);
    }

    let documents = payload
        .get("documents")
        .and_then(JsonValue::as_array)
        .ok_or_else(|| "DOMSnapshot payload missing 'documents' array".to_string())?;
    let doc0 = documents
        .first()
        .ok_or_else(|| "DOMSnapshot payload contains empty 'documents' array".to_string())?;

    let nodes_obj = doc0
        .get("nodes")
        .ok_or_else(|| "DOMSnapshot documents[0] missing 'nodes' object".to_string())?;
    let layout_obj = doc0
        .get("layout")
        .ok_or_else(|| "DOMSnapshot documents[0] missing 'layout' object".to_string())?;

    let node_names = nodes_obj
        .get("nodeName")
        .and_then(JsonValue::as_array)
        .ok_or_else(|| "DOMSnapshot nodes missing 'nodeName' array".to_string())?;
    let raw_node_count = node_names.len();

    let parent_indices = nodes_obj.get("parentIndex").and_then(JsonValue::as_array);
    let node_types = nodes_obj.get("nodeType").and_then(JsonValue::as_array);
    let node_values = nodes_obj.get("nodeValue").and_then(JsonValue::as_array);
    let attributes_col = nodes_obj.get("attributes").and_then(JsonValue::as_array);

    let mut pseudo_flags = vec![false; raw_node_count];
    if let Some(pseudo_indices) = nodes_obj
        .get("pseudoType")
        .and_then(|p| p.get("index"))
        .and_then(JsonValue::as_array)
    {
        for idx_val in pseudo_indices {
            if let Some(i) = idx_val.as_usize() {
                if i < raw_node_count {
                    pseudo_flags[i] = true;
                }
            }
        }
    }

    let mut raw_to_elem_id: Vec<Option<usize>> = vec![None; raw_node_count];
    let mut elem_raw_indices: Vec<usize> = Vec::new();

    for (raw_idx, name_val) in node_names.iter().enumerate() {
        if pseudo_flags[raw_idx] {
            continue;
        }
        let raw_name = name_val
            .as_i64()
            .and_then(|si| resolve_str(&strings, si))
            .unwrap_or("");
        let ntype = node_type_at(node_types, raw_idx, raw_name);
        if ntype == 1
            && !raw_name.is_empty()
            && !raw_name.starts_with('#')
            && !raw_name.starts_with(':')
        {
            let elem_id = elem_raw_indices.len();
            raw_to_elem_id[raw_idx] = Some(elem_id);
            elem_raw_indices.push(raw_idx);
        }
    }

    let elem_count = elem_raw_indices.len();
    let mut elements: Vec<DomNodeSnapshot> = Vec::with_capacity(elem_count);

    for (elem_id, &raw_idx) in elem_raw_indices.iter().enumerate() {
        let tag_name = node_names[raw_idx]
            .as_i64()
            .and_then(|si| resolve_str(&strings, si))
            .unwrap_or("div")
            .to_ascii_lowercase();

        let parent_id = find_parent_element_id(raw_idx, parent_indices, &raw_to_elem_id);
        let (id_attr, classes, test_id, role, href) =
            extract_node_attributes(attributes_col, raw_idx, &strings);

        let no_layout_style = ComputedStyleSubset {
            display: "none".to_string(),
            ..ComputedStyleSubset::default()
        };

        elements.push(DomNodeSnapshot {
            node_id: elem_id,
            parent_id,
            tag_name,
            id_attr,
            classes,
            test_id,
            role,
            href,
            text_content: String::new(),
            bounds: RectF64::new(0.0, 0.0, 0.0, 0.0),
            scroll_width: 0.0,
            scroll_height: 0.0,
            client_width: 0.0,
            client_height: 0.0,
            paint_order: 0,
            style: no_layout_style,
            text_boxes: Vec::new(),
        });
    }

    let layout_node_indices = layout_obj
        .get("nodeIndex")
        .and_then(JsonValue::as_array)
        .ok_or_else(|| "DOMSnapshot layout missing 'nodeIndex' array".to_string())?;
    let layout_styles = layout_obj.get("styles").and_then(JsonValue::as_array);
    let layout_bounds = layout_obj.get("bounds").and_then(JsonValue::as_array);
    let layout_texts = layout_obj.get("text").and_then(JsonValue::as_array);
    let layout_paint_orders = layout_obj.get("paintOrders").and_then(JsonValue::as_array);
    let layout_scroll_rects = layout_obj.get("scrollRects").and_then(JsonValue::as_array);
    let layout_client_rects = layout_obj.get("clientRects").and_then(JsonValue::as_array);

    let mut has_layout = vec![false; elem_count];
    let mut layout_text_by_raw_node: Vec<Option<&str>> = vec![None; raw_node_count];

    for (layout_idx, node_idx_val) in layout_node_indices.iter().enumerate() {
        let Some(raw_idx) = node_idx_val.as_usize().filter(|&i| i < raw_node_count) else {
            continue;
        };

        if let Some(t_str) = layout_texts
            .and_then(|arr| arr.get(layout_idx))
            .and_then(JsonValue::as_i64)
            .and_then(|si| resolve_str(&strings, si))
        {
            if layout_text_by_raw_node[raw_idx].is_none() {
                layout_text_by_raw_node[raw_idx] = Some(t_str);
            }
        }

        let Some(elem_id) = raw_to_elem_id[raw_idx] else {
            continue;
        };

        let bounds = layout_bounds
            .and_then(|arr| arr.get(layout_idx))
            .and_then(parse_rect)
            .unwrap_or_else(|| RectF64::new(0.0, 0.0, 0.0, 0.0));

        if !has_layout[elem_id] {
            has_layout[elem_id] = true;
            let elem = &mut elements[elem_id];
            elem.bounds = bounds;
            elem.style =
                parse_computed_style(layout_styles.and_then(|arr| arr.get(layout_idx)), &strings);
            elem.paint_order = layout_paint_orders
                .and_then(|arr| arr.get(layout_idx))
                .and_then(JsonValue::as_usize)
                .unwrap_or(0);

            if let Some(sr) = layout_scroll_rects
                .and_then(|arr| arr.get(layout_idx))
                .and_then(parse_rect)
            {
                elem.scroll_width = sr.width;
                elem.scroll_height = sr.height;
            }
            if let Some(cr) = layout_client_rects
                .and_then(|arr| arr.get(layout_idx))
                .and_then(parse_rect)
            {
                elem.client_width = cr.width;
                elem.client_height = cr.height;
            }
        } else if bounds.width > 0.0 || bounds.height > 0.0 {
            elements[elem_id].bounds = union_rects(elements[elem_id].bounds, bounds);
        }
    }

    let mut raw_text_buffers: Vec<String> = vec![String::new(); elem_count];
    for (raw_idx, name_val) in node_names.iter().enumerate() {
        let raw_name = name_val
            .as_i64()
            .and_then(|si| resolve_str(&strings, si))
            .unwrap_or("");
        let ntype = node_type_at(node_types, raw_idx, raw_name);
        let node_val_str = node_values
            .and_then(|arr| arr.get(raw_idx))
            .and_then(JsonValue::as_i64)
            .and_then(|si| resolve_str(&strings, si));

        if ntype == 3 {
            if let Some(text) = layout_text_by_raw_node[raw_idx].or(node_val_str) {
                if let Some(owner_elem_id) =
                    find_parent_element_id(raw_idx, parent_indices, &raw_to_elem_id)
                {
                    raw_text_buffers[owner_elem_id].push_str(text);
                }
            }
        } else if ntype == 1 {
            if let Some(elem_id) = raw_to_elem_id[raw_idx] {
                if let Some(text) = layout_text_by_raw_node[raw_idx].or(node_val_str) {
                    raw_text_buffers[elem_id].push_str(text);
                }
            }
        }
    }

    for (elem, raw_buf) in elements.iter_mut().zip(raw_text_buffers) {
        elem.text_content = raw_buf.trim().to_string();
    }

    if let Some(tb_obj) = doc0.get("textBoxes") {
        if let (Some(tb_layout_indices), Some(tb_bounds)) = (
            tb_obj.get("layoutIndex").and_then(JsonValue::as_array),
            tb_obj.get("bounds").and_then(JsonValue::as_array),
        ) {
            let tb_starts = tb_obj.get("start").and_then(JsonValue::as_array);
            let tb_lengths = tb_obj.get("length").and_then(JsonValue::as_array);

            for (tb_idx, layout_idx_val) in tb_layout_indices.iter().enumerate() {
                let Some(layout_idx) = layout_idx_val
                    .as_usize()
                    .filter(|&li| li < layout_node_indices.len())
                else {
                    continue;
                };
                let Some(rect) = tb_bounds.get(tb_idx).and_then(parse_rect) else {
                    continue;
                };
                let Some(raw_idx) = layout_node_indices[layout_idx]
                    .as_usize()
                    .filter(|&ni| ni < raw_node_count)
                else {
                    continue;
                };
                let owner_elem_id = raw_to_elem_id[raw_idx]
                    .or_else(|| find_parent_element_id(raw_idx, parent_indices, &raw_to_elem_id));
                let Some(elem_id) = owner_elem_id else {
                    continue;
                };

                let base_text = layout_texts
                    .and_then(|arr| arr.get(layout_idx))
                    .and_then(JsonValue::as_i64)
                    .and_then(|si| resolve_str(&strings, si))
                    .or_else(|| {
                        node_values
                            .and_then(|arr| arr.get(raw_idx))
                            .and_then(JsonValue::as_i64)
                            .and_then(|si| resolve_str(&strings, si))
                    })
                    .unwrap_or(elements[elem_id].text_content.as_str());

                let start_opt = tb_starts
                    .and_then(|arr| arr.get(tb_idx))
                    .and_then(JsonValue::as_usize);
                let len_opt = tb_lengths
                    .and_then(|arr| arr.get(tb_idx))
                    .and_then(JsonValue::as_usize);

                let box_text = match (start_opt, len_opt) {
                    (Some(start), Some(len)) => slice_utf16_or_full(base_text, start, len),
                    _ => base_text.to_string(),
                };

                elements[elem_id].text_boxes.push(TextBoxRect {
                    bounds: rect,
                    text: box_text,
                });
            }
        }
    }

    let (doc_scroll_width, doc_scroll_height) =
        compute_document_scroll_size(viewport, doc0, &elements);

    Ok(ViewportSnapshot {
        viewport: viewport.clone(),
        doc_scroll_width,
        doc_scroll_height,
        nodes: elements,
    })
}

fn resolve_str<'a>(strings: &[&'a str], idx: i64) -> Option<&'a str> {
    if idx < 0 {
        None
    } else {
        strings.get(idx as usize).copied()
    }
}

fn node_type_at(node_types: Option<&[JsonValue]>, raw_idx: usize, raw_name: &str) -> i64 {
    if let Some(t) = node_types
        .and_then(|arr| arr.get(raw_idx))
        .and_then(JsonValue::as_i64)
    {
        return t;
    }
    match raw_name {
        "#text" => 3,
        "#comment" => 8,
        "#document" => 9,
        _ => 1,
    }
}

fn find_parent_element_id(
    raw_idx: usize,
    parent_indices: Option<&[JsonValue]>,
    raw_to_elem_id: &[Option<usize>],
) -> Option<usize> {
    let parents = parent_indices?;
    let max_hops = raw_to_elem_id.len();
    let mut current = parents.get(raw_idx).and_then(JsonValue::as_i64)?;
    let mut hops = 0;

    while current >= 0 && (current as usize) < max_hops && hops < max_hops {
        let cur_usize = current as usize;
        if cur_usize == raw_idx {
            break;
        }
        if let Some(elem_id) = raw_to_elem_id[cur_usize] {
            return Some(elem_id);
        }
        let Some(next) = parents.get(cur_usize).and_then(JsonValue::as_i64) else {
            break;
        };
        if next == current {
            break;
        }
        current = next;
        hops += 1;
    }
    None
}

type ParsedAttributes = (
    Option<String>,
    Vec<String>,
    Option<String>,
    Option<String>,
    Option<String>,
);

fn extract_node_attributes(
    attributes_col: Option<&[JsonValue]>,
    raw_idx: usize,
    strings: &[&str],
) -> ParsedAttributes {
    let mut id_attr = None;
    let mut classes = Vec::new();
    let mut test_id = None;
    let mut role = None;
    let mut href = None;

    let Some(pairs) = attributes_col
        .and_then(|arr| arr.get(raw_idx))
        .and_then(JsonValue::as_array)
    else {
        return (id_attr, classes, test_id, role, href);
    };

    let mut idx = 0;
    while idx + 1 < pairs.len() {
        let Some(name) = pairs[idx].as_i64().and_then(|si| resolve_str(strings, si)) else {
            idx += 2;
            continue;
        };
        let val = pairs[idx + 1]
            .as_i64()
            .and_then(|si| resolve_str(strings, si))
            .unwrap_or("");
        idx += 2;

        if name.eq_ignore_ascii_case("id") {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                id_attr = Some(trimmed.to_string());
            }
        } else if name.eq_ignore_ascii_case("class") {
            classes = val.split_whitespace().map(ToString::to_string).collect();
        } else if name.eq_ignore_ascii_case("data-testid") {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                test_id = Some(trimmed.to_string());
            }
        } else if name.eq_ignore_ascii_case("role") {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                role = Some(trimmed.to_string());
            }
        } else if name.eq_ignore_ascii_case("href") && !val.is_empty() {
            href = Some(val.to_string());
        }
    }

    (id_attr, classes, test_id, role, href)
}

fn parse_rect(val: &JsonValue) -> Option<RectF64> {
    let arr = val.as_array()?;
    if arr.len() < 4 {
        return None;
    }
    let x = arr[0].as_f64()?;
    let y = arr[1].as_f64()?;
    let w = arr[2].as_f64()?;
    let h = arr[3].as_f64()?;
    Some(RectF64::new(x, y, w, h))
}

fn union_rects(a: RectF64, b: RectF64) -> RectF64 {
    if a.width <= 0.0 && a.height <= 0.0 {
        return b;
    }
    let x1 = a.x.min(b.x);
    let y1 = a.y.min(b.y);
    let x2 = a.right().max(b.right());
    let y2 = a.bottom().max(b.bottom());
    RectF64::new(x1, y1, (x2 - x1).max(0.0), (y2 - y1).max(0.0))
}

fn parse_computed_style(style_row: Option<&JsonValue>, strings: &[&str]) -> ComputedStyleSubset {
    let Some(indices) = style_row.and_then(JsonValue::as_array) else {
        return ComputedStyleSubset::default();
    };
    if indices.is_empty() {
        return ComputedStyleSubset::default();
    }

    let slot_str = |slot: usize| -> Option<&str> {
        indices
            .get(slot)
            .and_then(JsonValue::as_i64)
            .and_then(|si| resolve_str(strings, si))
    };

    let display = slot_str(0)
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "block".to_string());
    let visibility = slot_str(1)
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "visible".to_string());
    let opacity = slot_str(2)
        .and_then(|s| s.trim().parse::<f64>().ok())
        .filter(|v| v.is_finite())
        .map(|v| v.clamp(0.0, 1.0))
        .unwrap_or(1.0);
    let position = slot_str(3)
        .map(PositionMode::from_css)
        .unwrap_or(PositionMode::Static);
    let z_index = slot_str(4).and_then(parse_z_index).unwrap_or(0);
    let overflow_x = slot_str(5)
        .map(OverflowMode::from_css)
        .unwrap_or(OverflowMode::Visible);
    let overflow_y = slot_str(6)
        .map(OverflowMode::from_css)
        .unwrap_or(OverflowMode::Visible);
    let font_size_px = slot_str(7).and_then(parse_css_px).unwrap_or(16.0);
    let font_weight = slot_str(8).and_then(parse_font_weight).unwrap_or(400);
    let line_height_px = slot_str(9)
        .and_then(|s| parse_line_height(s, font_size_px))
        .unwrap_or(font_size_px * 1.5);
    let color = slot_str(10)
        .and_then(parse_css_color)
        .unwrap_or(Rgba::BLACK);
    let background_color = slot_str(11)
        .and_then(parse_css_color)
        .unwrap_or(Rgba::TRANSPARENT);
    let padding_top = slot_str(12).and_then(parse_css_px).unwrap_or(0.0);
    let padding_right = slot_str(13).and_then(parse_css_px).unwrap_or(0.0);
    let padding_bottom = slot_str(14).and_then(parse_css_px).unwrap_or(0.0);
    let padding_left = slot_str(15).and_then(parse_css_px).unwrap_or(0.0);
    let gap_px = slot_str(16).and_then(parse_css_px).unwrap_or(0.0);

    ComputedStyleSubset {
        display,
        visibility,
        opacity,
        position,
        z_index,
        overflow_x,
        overflow_y,
        font_size_px,
        font_weight,
        line_height_px,
        color,
        background_color,
        padding_top,
        padding_right,
        padding_bottom,
        padding_left,
        gap_px,
    }
}

fn parse_css_px(raw: &str) -> Option<f64> {
    let token = raw.split_whitespace().next()?;
    let lower = token.to_ascii_lowercase();
    if matches!(lower.as_str(), "normal" | "none" | "auto") {
        return None;
    }
    let numeric = lower.strip_suffix("px").unwrap_or(&lower);
    numeric.parse::<f64>().ok().filter(|v| v.is_finite())
}

fn parse_z_index(raw: &str) -> Option<i32> {
    let trimmed = raw.trim();
    if trimmed.eq_ignore_ascii_case("auto") || trimmed.is_empty() {
        return Some(0);
    }
    if let Ok(v) = trimmed.parse::<i32>() {
        return Some(v);
    }
    trimmed
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite())
        .map(|v| v.round() as i32)
}

fn parse_font_weight(raw: &str) -> Option<u16> {
    let lower = raw.trim().to_ascii_lowercase();
    match lower.as_str() {
        "normal" => Some(400),
        "bold" | "bolder" => Some(700),
        "lighter" => Some(300),
        _ => lower
            .parse::<f64>()
            .ok()
            .filter(|v| v.is_finite())
            .map(|v| v.round().clamp(1.0, 1000.0) as u16),
    }
}

fn parse_line_height(raw: &str, font_size_px: f64) -> Option<f64> {
    let lower = raw.trim().to_ascii_lowercase();
    if lower == "normal" {
        return Some(font_size_px * 1.2);
    }
    if let Some(px) = lower.strip_suffix("px") {
        return px.trim().parse::<f64>().ok().filter(|v| v.is_finite());
    }
    lower
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite())
        .map(|mult| mult * font_size_px)
}

fn parse_css_color(raw: &str) -> Option<Rgba> {
    if let Some(rgba) = Rgba::from_css_str(raw) {
        return Some(rgba);
    }
    let lower = raw.trim().to_ascii_lowercase();
    let inner = lower
        .strip_prefix("rgba(")
        .or_else(|| lower.strip_prefix("rgb("))?
        .strip_suffix(')')?;
    let (rgb_part, alpha_part) = match inner.split_once('/') {
        Some((lhs, rhs)) => (lhs, Some(rhs.trim())),
        None => (inner, None),
    };
    let chans: Vec<&str> = rgb_part.split_whitespace().collect();
    if chans.len() < 3 {
        return None;
    }
    let r = chans[0].parse::<f64>().ok()?.clamp(0.0, 255.0) as u8;
    let g = chans[1].parse::<f64>().ok()?.clamp(0.0, 255.0) as u8;
    let b = chans[2].parse::<f64>().ok()?.clamp(0.0, 255.0) as u8;
    let a = match alpha_part {
        Some(a_str) => {
            if let Some(pct) = a_str.strip_suffix('%') {
                (pct.trim().parse::<f64>().ok()? / 100.0).clamp(0.0, 1.0)
            } else {
                a_str.parse::<f64>().ok()?.clamp(0.0, 1.0)
            }
        }
        None => 1.0,
    };
    Some(Rgba { r, g, b, a })
}

fn slice_utf16_or_full(text: &str, start: usize, len: usize) -> String {
    let units: Vec<u16> = text.encode_utf16().collect();
    let Some(end) = start.checked_add(len) else {
        return text.to_string();
    };
    if end <= units.len() {
        String::from_utf16_lossy(&units[start..end])
    } else {
        text.to_string()
    }
}

fn compute_document_scroll_size(
    viewport: &ViewportSpec,
    doc0: &JsonValue,
    elements: &[DomNodeSnapshot],
) -> (f64, f64) {
    let content_w = doc0
        .get("contentWidth")
        .and_then(JsonValue::as_f64)
        .unwrap_or(0.0);
    let content_h = doc0
        .get("contentHeight")
        .and_then(JsonValue::as_f64)
        .unwrap_or(0.0);

    let mut root_w = content_w;
    let mut root_h = content_h;

    for el in elements {
        if matches!(el.tag_name.as_str(), "html" | "body") {
            root_w = root_w.max(el.scroll_width);
            root_h = root_h.max(el.scroll_height);
        }
    }

    if root_w > 0.0 || root_h > 0.0 {
        let w = if root_w > 0.0 {
            root_w
        } else {
            f64::from(viewport.width)
        };
        let h = if root_h > 0.0 {
            root_h
        } else {
            f64::from(viewport.height)
        };
        return (w, h);
    }

    let max_node_w = elements
        .iter()
        .map(|n| n.scroll_width.max(n.bounds.right()))
        .fold(0.0_f64, f64::max);
    let max_node_h = elements
        .iter()
        .map(|n| n.scroll_height.max(n.bounds.bottom()))
        .fold(0.0_f64, f64::max);

    (
        f64::from(viewport.width).max(max_node_w),
        f64::from(viewport.height).max(max_node_h),
    )
}

fn percent_decode_path(encoded: &str) -> Result<String, String> {
    let bytes = encoded.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).map_err(|_| "invalid hex")?;
            let val = u8::from_str_radix(hex, 16).map_err(|_| "invalid percent byte")?;
            out.push(val);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).map_err(|_| "invalid utf-8 file path".to_string())
}

fn fallback_file_url_to_data_url(url: &str, err_text: &str) -> Option<String> {
    if !err_text.contains("ERR_BLOCKED_BY_ADMINISTRATOR") && !err_text.contains("ERR_ACCESS_DENIED")
    {
        return None;
    }
    let raw_path = url.strip_prefix("file://")?;
    let decoded = percent_decode_path(raw_path).ok()?;
    let html = std::fs::read_to_string(decoded).ok()?;
    Some(crate::capture::loader::inline_html_to_data_url(&html))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_real_chromium_cdp_domsnapshot_capture_payload() {
        let real_chromium_payload = r##"{
            "documents": [{
                "documentURL": 0,
                "title": -1,
                "baseURL": 0,
                "contentLanguage": -1,
                "encodingName": 1,
                "publicId": -1,
                "systemId": -1,
                "frameId": 2,
                "nodes": {
                    "parentIndex": [-1, 0, 0, 2, 2, 4, 5, 6],
                    "nodeType": [9, 10, 1, 1, 1, 1, 1, 3],
                    "shadowRootType": {"index": [], "value": []},
                    "nodeName": [3, 4, 5, 17, 18, 21, 33, 39],
                    "nodeValue": [-1, -1, -1, -1, -1, -1, -1, 40],
                    "backendNodeId": [2, 3, 4, 5, 6, 7, 8, 9],
                    "attributes": [
                        [], [], [], [],
                        [19, 20],
                        [22, 23, 24, 25, 26, 27, 28, 29, 19, 30],
                        [34, 35, 24, 36],
                        []
                    ]
                },
                "layout": {
                    "nodeIndex": [0, 2, 4, 5, 6, 7],
                    "styles": [
                        [],
                        [6, 7, 8, 9, 10, 7, 7, 11, 12, 13, 14, 15, 16, 16, 16, 16, 13],
                        [6, 7, 8, 9, 10, 7, 7, 11, 12, 13, 14, 15, 16, 16, 16, 16, 13],
                        [6, 7, 8, 9, 10, 7, 7, 11, 12, 13, 14, 31, 11, 11, 11, 11, 32],
                        [37, 7, 8, 9, 10, 7, 7, 11, 12, 13, 38, 15, 16, 16, 16, 16, 13],
                        [37, 7, 8, 9, 10, 7, 7, 11, 12, 13, 38, 15, 16, 16, 16, 16, 13]
                    ],
                    "bounds": [
                        [0, 0, 1280, 800],
                        [0, 0, 1280, 50],
                        [0, 0, 1280, 50],
                        [0, 0, 1280, 50],
                        [16, 16, 78.859375, 17],
                        [16, 16, 78.859375, 17]
                    ],
                    "text": [-1, -1, -1, -1, -1, 40],
                    "stackingContexts": {"index": [0, 1]},
                    "paintOrders": [0, 1, 1, 1, 1, 1],
                    "offsetRects": [[], [0, 0, 1280, 50], [0, 0, 1280, 50], [0, 0, 1280, 50], [16, 16, 79, 17], []],
                    "scrollRects": [[], [0, 0, 1280, 800], [0, 0, 1280, 50], [0, 0, 1280, 50], [0, 0, 0, 0], []],
                    "clientRects": [[], [0, 0, 1280, 800], [0, 0, 1280, 50], [0, 0, 1280, 50], [0, 0, 0, 0], []]
                },
                "textBoxes": {
                    "layoutIndex": [5],
                    "bounds": [[16, 16, 78.859375, 17]],
                    "start": [0],
                    "length": [11]
                },
                "scrollOffsetX": 0,
                "scrollOffsetY": 0,
                "contentWidth": 1280,
                "contentHeight": 800
            }],
            "strings": [
                "about:blank", "UTF-8", "FRAME1", "#document", "html", "HTML",
                "block", "visible", "1", "static", "auto", "16px", "400", "normal",
                "rgb(0, 0, 0)", "rgba(0, 0, 0, 0)", "0px", "HEAD", "BODY", "style",
                "margin:0", "DIV", "id", "hero", "class", "card primary",
                "data-testid", "hero-box", "role", "region",
                "padding:16px;gap:8px;background:rgb(240,240,240)",
                "rgb(240, 240, 240)", "8px", "A", "href", "https://example.com",
                "cta", "inline", "rgb(0, 0, 238)", "#text", "Hello World"
            ]
        }"##;

        let parsed = JsonValue::parse(real_chromium_payload).expect("valid Chromium JSON");
        let vp = ViewportSpec::new("desktop", 1280, 800);
        let snap = parse_dom_snapshot_payload(&vp, &parsed).expect("decoded snapshot");

        assert_eq!(snap.doc_scroll_width, 1280.0);
        assert_eq!(snap.doc_scroll_height, 800.0);
        assert_eq!(snap.nodes.len(), 5);

        let hero = &snap.nodes[3];
        assert_eq!(hero.tag_name, "div");
        assert_eq!(hero.id_attr.as_deref(), Some("hero"));
        assert_eq!(hero.classes, vec!["card", "primary"]);
        assert_eq!(hero.test_id.as_deref(), Some("hero-box"));
        assert_eq!(hero.role.as_deref(), Some("region"));
        assert_eq!(hero.style.padding_top, 16.0);
        assert_eq!(hero.style.gap_px, 8.0);
        assert_eq!(
            hero.style.background_color,
            Rgba {
                r: 240,
                g: 240,
                b: 240,
                a: 1.0
            }
        );

        let link = &snap.nodes[4];
        assert_eq!(link.tag_name, "a");
        assert_eq!(link.parent_id, Some(hero.node_id));
        assert_eq!(link.href.as_deref(), Some("https://example.com"));
        assert_eq!(link.text_content, "Hello World");
        assert_eq!(link.text_boxes.len(), 1);
        assert_eq!(link.text_boxes[0].text, "Hello World");
    }

    #[test]
    fn decodes_dom_hierarchy_and_parent_relationships() {
        let raw_json = r##"{
            "documents": [{
                "nodes": {
                    "parentIndex": [-1, 0, 0, 2, 2, 4, 5, 6, 5],
                    "nodeType": [9, 10, 1, 1, 1, 1, 1, 3, 1],
                    "nodeName": [0, 1, 2, 3, 4, 5, 6, 7, 8],
                    "nodeValue": [-1, -1, -1, -1, -1, -1, -1, 9, -1],
                    "attributes": [[], [], [], [], [], [], [], [], []],
                    "pseudoType": { "index": [8], "value": [8] }
                },
                "layout": {
                    "nodeIndex": [0, 2, 4, 5, 6, 7],
                    "styles": [[], [], [], [], [], []],
                    "bounds": [
                        [0, 0, 1280, 800],
                        [0, 0, 1280, 800],
                        [0, 0, 1280, 600],
                        [24, 24, 960, 400],
                        [48, 48, 160, 44],
                        [64, 60, 128, 20]
                    ],
                    "text": [-1, -1, -1, -1, -1, 9],
                    "paintOrders": [0, 1, 2, 3, 4, 5],
                    "scrollRects": [[], [0, 0, 1280, 800], [0, 0, 1280, 600], [0, 0, 960, 400], [0, 0, 160, 44], []],
                    "clientRects": [[], [0, 0, 1280, 800], [0, 0, 1280, 600], [0, 0, 960, 400], [0, 0, 160, 44], []]
                },
                "textBoxes": { "layoutIndex": [], "bounds": [] }
            }],
            "strings": [
                "#document", "html", "HTML", "HEAD", "BODY", "MAIN", "BUTTON", "#text", "::before", "Submit"
            ]
        }"##;

        let parsed = JsonValue::parse(raw_json).expect("valid JSON");
        let vp = ViewportSpec::new("desktop", 1280, 800);
        let snap = parse_dom_snapshot_payload(&vp, &parsed).expect("valid snapshot");

        assert_eq!(snap.nodes.len(), 5);
        assert_eq!(snap.nodes[0].tag_name, "html");
        assert_eq!(snap.nodes[0].node_id, 0);
        assert_eq!(snap.nodes[0].parent_id, None);

        assert_eq!(snap.nodes[1].tag_name, "head");
        assert_eq!(snap.nodes[1].parent_id, Some(0));
        assert_eq!(snap.nodes[1].bounds, RectF64::new(0.0, 0.0, 0.0, 0.0));
        assert_eq!(snap.nodes[1].style.display, "none");

        assert_eq!(snap.nodes[2].tag_name, "body");
        assert_eq!(snap.nodes[2].parent_id, Some(0));

        assert_eq!(snap.nodes[3].tag_name, "main");
        assert_eq!(snap.nodes[3].parent_id, Some(2));
        assert_eq!(snap.nodes[3].text_content, "");

        assert_eq!(snap.nodes[4].tag_name, "button");
        assert_eq!(snap.nodes[4].parent_id, Some(3));
        assert_eq!(snap.nodes[4].text_content, "Submit");
    }

    #[test]
    fn extracts_element_attributes_from_string_table() {
        let raw_json = r##"{
            "documents": [{
                "nodes": {
                    "parentIndex": [-1, 0, 1],
                    "nodeType": [9, 1, 1],
                    "nodeName": [0, 1, 2],
                    "nodeValue": [-1, -1, -1],
                    "attributes": [
                        [],
                        [3, 4, 5, 6, 7, 8, 9, 10],
                        [11, 12, 5, 13, 9, 14]
                    ]
                },
                "layout": {
                    "nodeIndex": [1, 2],
                    "styles": [[], []],
                    "bounds": [[0, 0, 800, 200], [16, 16, 180, 44]],
                    "text": [-1, -1],
                    "paintOrders": [1, 2],
                    "scrollRects": [[0, 0, 800, 200], [0, 0, 180, 44]],
                    "clientRects": [[0, 0, 800, 200], [0, 0, 180, 44]]
                },
                "textBoxes": { "layoutIndex": [], "bounds": [] }
            }],
            "strings": [
                "#document",
                "NAV",
                "A",
                "id",
                "top-nav",
                "class",
                "navbar   sticky-header  px-6",
                "data-testid",
                "primary-navigation",
                "role",
                "navigation",
                "href",
                "https://example.com/pricing",
                "cta-link btn",
                "button"
            ]
        }"##;

        let parsed = JsonValue::parse(raw_json).expect("valid JSON");
        let vp = ViewportSpec::new("desktop", 1280, 800);
        let snap = parse_dom_snapshot_payload(&vp, &parsed).expect("valid snapshot");

        assert_eq!(snap.nodes.len(), 2);
        let nav = &snap.nodes[0];
        assert_eq!(nav.tag_name, "nav");
        assert_eq!(nav.id_attr.as_deref(), Some("top-nav"));
        assert_eq!(nav.classes, vec!["navbar", "sticky-header", "px-6"]);
        assert_eq!(nav.test_id.as_deref(), Some("primary-navigation"));
        assert_eq!(nav.role.as_deref(), Some("navigation"));
        assert_eq!(nav.href, None);

        let link = &snap.nodes[1];
        assert_eq!(link.tag_name, "a");
        assert_eq!(link.parent_id, Some(0));
        assert_eq!(link.id_attr, None);
        assert_eq!(link.classes, vec!["cta-link", "btn"]);
        assert_eq!(link.role.as_deref(), Some("button"));
        assert_eq!(link.href.as_deref(), Some("https://example.com/pricing"));
    }

    #[test]
    fn decodes_all_17_computed_styles_and_paint_order() {
        let raw_json = r##"{
            "documents": [{
                "nodes": {
                    "parentIndex": [-1, 0, 1],
                    "nodeType": [9, 1, 1],
                    "nodeName": [0, 1, 2],
                    "nodeValue": [-1, -1, -1],
                    "attributes": [[], [], []]
                },
                "layout": {
                    "nodeIndex": [1, 2],
                    "styles": [
                        [3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19],
                        [20, 4, 21, 22, 23, 4, 4, 24, 25, 26, 27, 28, 29, 29, 29, 29, 26]
                    ],
                    "bounds": [[0, 0, 1280, 72], [24, 16, 240, 40]],
                    "text": [-1, -1],
                    "paintOrders": [10, 14],
                    "scrollRects": [[0, 0, 1280, 72], [0, 0, 240, 40]],
                    "clientRects": [[0, 0, 1280, 72], [0, 0, 240, 40]]
                },
                "textBoxes": { "layoutIndex": [], "bounds": [] }
            }],
            "strings": [
                "#document",
                "HEADER",
                "H1",
                "flex",
                "visible",
                "0.95",
                "sticky",
                "50",
                "hidden",
                "auto",
                "16px",
                "600",
                "24px",
                "rgb(15, 23, 42)",
                "rgba(255, 255, 255, 0.8)",
                "12px",
                "24px",
                "14px",
                "20px",
                "16px 24px",
                "block",
                "1",
                "static",
                "auto",
                "20px",
                "bold",
                "normal",
                "#111827",
                "transparent",
                "0px"
            ]
        }"##;

        let parsed = JsonValue::parse(raw_json).expect("valid JSON");
        let vp = ViewportSpec::new("desktop", 1280, 800);
        let snap = parse_dom_snapshot_payload(&vp, &parsed).expect("valid snapshot");

        assert_eq!(REQUIRED_COMPUTED_STYLES.len(), 17);
        let header = &snap.nodes[0];
        assert_eq!(header.paint_order, 10);
        assert_eq!(header.style.display, "flex");
        assert_eq!(header.style.visibility, "visible");
        assert!((header.style.opacity - 0.95).abs() < 1e-9);
        assert_eq!(header.style.position, PositionMode::Sticky);
        assert_eq!(header.style.z_index, 50);
        assert_eq!(header.style.overflow_x, OverflowMode::Hidden);
        assert_eq!(header.style.overflow_y, OverflowMode::Auto);
        assert!((header.style.font_size_px - 16.0).abs() < 1e-9);
        assert_eq!(header.style.font_weight, 600);
        assert!((header.style.line_height_px - 24.0).abs() < 1e-9);
        assert_eq!(
            header.style.color,
            Rgba {
                r: 15,
                g: 23,
                b: 42,
                a: 1.0
            }
        );
        assert_eq!(
            header.style.background_color,
            Rgba {
                r: 255,
                g: 255,
                b: 255,
                a: 0.8
            }
        );
        assert!((header.style.padding_top - 12.0).abs() < 1e-9);
        assert!((header.style.padding_right - 24.0).abs() < 1e-9);
        assert!((header.style.padding_bottom - 14.0).abs() < 1e-9);
        assert!((header.style.padding_left - 20.0).abs() < 1e-9);
        assert!((header.style.gap_px - 16.0).abs() < 1e-9);

        let h1 = &snap.nodes[1];
        assert_eq!(h1.paint_order, 14);
        assert_eq!(h1.style.position, PositionMode::Static);
        assert_eq!(h1.style.z_index, 0);
        assert_eq!(h1.style.font_weight, 700);
        assert!((h1.style.line_height_px - 24.0).abs() < 1e-9);
        assert!((h1.style.gap_px - 0.0).abs() < 1e-9);
        assert_eq!(h1.style.background_color, Rgba::TRANSPARENT);
    }

    #[test]
    fn reconstructs_multiline_text_boxes_and_utf16_slices() {
        let raw_json = r##"{
            "documents": [{
                "nodes": {
                    "parentIndex": [-1, 0, 1, 2],
                    "nodeType": [9, 1, 1, 3],
                    "nodeName": [0, 1, 2, 3],
                    "nodeValue": [-1, -1, -1, 4],
                    "attributes": [[], [], [], []]
                },
                "layout": {
                    "nodeIndex": [1, 2, 3],
                    "styles": [[], [], []],
                    "bounds": [
                        [0, 0, 390, 200],
                        [16, 20, 120, 48],
                        [16, 20, 118, 44]
                    ],
                    "text": [-1, -1, 4],
                    "paintOrders": [1, 2, 3],
                    "scrollRects": [[0, 0, 390, 200], [0, 0, 120, 48], []],
                    "clientRects": [[0, 0, 390, 200], [0, 0, 120, 48], []]
                },
                "textBoxes": {
                    "layoutIndex": [2, 2],
                    "bounds": [
                        [16, 20, 84.5, 22],
                        [16, 42, 76.25, 22]
                    ],
                    "start": [0, 5],
                    "length": [4, 6]
                }
            }],
            "strings": ["#document", "DIV", "P", "#text", "UI検証 Engine"]
        }"##;

        let parsed = JsonValue::parse(raw_json).expect("valid JSON");
        let vp = ViewportSpec::new("mobile", 390, 844);
        let snap = parse_dom_snapshot_payload(&vp, &parsed).expect("valid snapshot");

        assert_eq!(snap.nodes.len(), 2);
        assert_eq!(snap.nodes[0].text_content, "");
        assert!(snap.nodes[0].text_boxes.is_empty());

        let paragraph = &snap.nodes[1];
        assert_eq!(paragraph.tag_name, "p");
        assert_eq!(paragraph.text_content, "UI検証 Engine");
        assert_eq!(paragraph.text_boxes.len(), 2);
        assert_eq!(paragraph.text_boxes[0].text, "UI検証");
        assert_eq!(
            paragraph.text_boxes[0].bounds,
            RectF64::new(16.0, 20.0, 84.5, 22.0)
        );
        assert_eq!(paragraph.text_boxes[1].text, "Engine");
        assert_eq!(
            paragraph.text_boxes[1].bounds,
            RectF64::new(16.0, 42.0, 76.25, 22.0)
        );
    }

    #[test]
    fn extracts_scroll_rects_client_rects_and_document_scroll_dimensions() {
        let raw_json = r##"{
            "documents": [{
                "contentWidth": 390,
                "contentHeight": 844,
                "nodes": {
                    "parentIndex": [-1, 0, 1, 2],
                    "nodeType": [9, 1, 1, 1],
                    "nodeName": [0, 1, 2, 3],
                    "nodeValue": [-1, -1, -1, -1],
                    "attributes": [[], [], [], [4, 5]]
                },
                "layout": {
                    "nodeIndex": [1, 2, 3],
                    "styles": [[], [], []],
                    "bounds": [
                        [0, 0, 390, 844],
                        [0, 0, 390, 1420],
                        [16, 80, 358, 240]
                    ],
                    "text": [-1, -1, -1],
                    "paintOrders": [1, 2, 3],
                    "scrollRects": [
                        [0, 0, 620, 1420],
                        [0, 0, 620, 1420],
                        [0, 0, 720, 240]
                    ],
                    "clientRects": [
                        [0, 0, 390, 844],
                        [0, 0, 390, 1420],
                        [0, 0, 358, 224]
                    ]
                },
                "textBoxes": { "layoutIndex": [], "bounds": [] }
            }],
            "strings": ["#document", "HTML", "BODY", "DIV", "id", "data-table-wrap"]
        }"##;

        let parsed = JsonValue::parse(raw_json).expect("valid JSON");
        let vp = ViewportSpec::new("mobile", 390, 844);
        let snap = parse_dom_snapshot_payload(&vp, &parsed).expect("valid snapshot");

        assert!((snap.doc_scroll_width - 620.0).abs() < 1e-9);
        assert!((snap.doc_scroll_height - 1420.0).abs() < 1e-9);

        let table_wrap = &snap.nodes[2];
        assert_eq!(table_wrap.id_attr.as_deref(), Some("data-table-wrap"));
        assert!((table_wrap.scroll_width - 720.0).abs() < 1e-9);
        assert!((table_wrap.scroll_height - 240.0).abs() < 1e-9);
        assert!((table_wrap.client_width - 358.0).abs() < 1e-9);
        assert!((table_wrap.client_height - 224.0).abs() < 1e-9);
    }

    #[test]
    fn rejects_malformed_dom_snapshot_payloads_safely() {
        let vp = ViewportSpec::new("desktop", 1280, 800);

        let missing_strings = JsonValue::parse(r#"{"documents": []}"#).expect("json");
        assert!(parse_dom_snapshot_payload(&vp, &missing_strings).is_err());

        let empty_docs = JsonValue::parse(r#"{"strings": [], "documents": []}"#).expect("json");
        assert!(parse_dom_snapshot_payload(&vp, &empty_docs).is_err());

        let missing_layout = JsonValue::parse(
            r#"{"strings": ["DIV"], "documents": [{"nodes": {"nodeName": [0]}}]}"#,
        )
        .expect("json");
        assert!(parse_dom_snapshot_payload(&vp, &missing_layout).is_err());
    }

    #[test]
    fn parses_devtools_json_list_for_page_target_ws_url() {
        let waiting_body = r#"[
            {
                "id": "sw-1",
                "type": "service_worker",
                "webSocketDebuggerUrl": "ws://127.0.0.1:9222/devtools/page/sw-1"
            }
        ]"#;
        assert_eq!(extract_page_debugger_ws_url(waiting_body), Ok(None));

        let ready_body = r#"[
            {
                "id": "sw-1",
                "type": "service_worker",
                "webSocketDebuggerUrl": "ws://127.0.0.1:9222/devtools/page/sw-1"
            },
            {
                "id": "page-1",
                "type": "page",
                "url": "about:blank",
                "webSocketDebuggerUrl": "ws://127.0.0.1:9222/devtools/page/page-1"
            }
        ]"#;
        assert_eq!(
            extract_page_debugger_ws_url(ready_body),
            Ok(Some("ws://127.0.0.1:9222/devtools/page/page-1".to_string()))
        );
    }

    #[test]
    fn fetches_json_list_over_tcp_stream_with_content_length() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock devtools listener");
        let port = listener.local_addr().expect("local addr").port();

        let server = std::thread::spawn(move || {
            let (mut conn, _) = listener.accept().expect("accept client");
            let mut req_buf = [0_u8; 512];
            let _ = conn.read(&mut req_buf);
            let body = format!(
                r#"[{{"type":"page","webSocketDebuggerUrl":"ws://127.0.0.1:{port}/devtools/page/mock"}}]"#
            );
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
                body.len(),
                body
            );
            conn.write_all(resp.as_bytes()).expect("write response");
        });

        let body =
            fetch_http_json_list(port, Duration::from_millis(1_000)).expect("HTTP /json/list");
        let ws_url = extract_page_debugger_ws_url(&body)
            .expect("parse /json/list")
            .expect("page ws url");
        assert_eq!(ws_url, format!("ws://127.0.0.1:{port}/devtools/page/mock"));
        server.join().expect("server thread");
    }

    #[test]
    fn resolves_chrome_binary_in_configured_priority_order() {
        let base = std::env::temp_dir().join(format!("trench-bin-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).expect("create temp test dir");

        let cfg_bin = base.join("custom-chrome");
        let env_bin = base.join("env-chrome");
        let sys_bin = base.join("sys-chromium");
        std::fs::write(&cfg_bin, b"").expect("write cfg_bin");
        std::fs::write(&env_bin, b"").expect("write env_bin");
        std::fs::write(&sys_bin, b"").expect("write sys_bin");

        let sys_str = sys_bin.to_string_lossy().to_string();
        let fallbacks = [sys_str.as_str()];

        let picked1 = resolve_chrome_binary(
            Some(cfg_bin.to_str().unwrap()),
            Some(env_bin.to_str().unwrap()),
            &fallbacks,
        )
        .expect("resolved cfg_bin");
        assert_eq!(picked1, cfg_bin);

        let picked2 = resolve_chrome_binary(None, Some(env_bin.to_str().unwrap()), &fallbacks)
            .expect("resolved env_bin");
        assert_eq!(picked2, env_bin);

        let picked3 = resolve_chrome_binary(None, None, &fallbacks).expect("resolved sys_bin");
        assert_eq!(picked3, sys_bin);

        assert!(resolve_chrome_binary(None, None, &["/nonexistent/trench-chrome"]).is_err());

        let _ = std::fs::remove_dir_all(&base);
    }

    #[cfg(unix)]
    #[test]
    fn managed_chromium_drop_kills_child_and_removes_profile_dir() {
        let profile_dir =
            std::env::temp_dir().join(format!("trench-drop-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&profile_dir);
        std::fs::create_dir_all(&profile_dir).expect("create temp profile dir");
        assert!(profile_dir.exists());

        let child = Command::new("sleep")
            .arg("30")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn sleep");

        {
            let _guard = ManagedChromium {
                child,
                user_data_dir: profile_dir.clone(),
            };
        }

        assert!(!profile_dir.exists());
    }

    #[test]
    fn percent_decode_path_handles_spaces_and_utf8_bytes() {
        let decoded = percent_decode_path("/tmp/my%20dir/%E6%97%A5%E6%9C%AC.html")
            .expect("valid percent-encoded path");
        assert_eq!(decoded, "/tmp/my dir/日本.html");
    }

    #[test]
    fn fallback_file_url_to_data_url_triggers_only_on_policy_block() {
        let tmp_file = "/tmp/trench_cdp_fallback_unit.html";
        std::fs::write(tmp_file, "<!doctype html><h1>Fallback</h1>").expect("write temp html");
        let file_url = format!("file://{tmp_file}");
        assert!(fallback_file_url_to_data_url(&file_url, "net::ERR_NAME_NOT_RESOLVED").is_none());
        let data = fallback_file_url_to_data_url(&file_url, "net::ERR_BLOCKED_BY_ADMINISTRATOR")
            .expect("fallback data url");
        assert!(data.starts_with("data:text/html;charset=utf-8,"));
        let _ = std::fs::remove_file(tmp_file);
    }
}
