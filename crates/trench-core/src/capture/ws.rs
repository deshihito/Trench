use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::io::{self, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const DEFAULT_WS_PORT: u16 = 80;
const DEFAULT_TIMEOUT_MS: u64 = 30_000;
const MAX_HANDSHAKE_BYTES: usize = 16 * 1024;
const MAX_MESSAGE_SIZE: usize = 64 * 1024 * 1024;
const WRITE_CHUNK_SIZE: usize = 8 * 1024;
const WS_GUID: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";
const BASE64_TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

const OPCODE_CONTINUATION: u8 = 0x0;
const OPCODE_TEXT: u8 = 0x1;
const OPCODE_BINARY: u8 = 0x2;
const OPCODE_CLOSE: u8 = 0x8;
const OPCODE_PING: u8 = 0x9;
const OPCODE_PONG: u8 = 0xA;

const CLOSE_NORMAL: u16 = 1000;
const CLOSE_PROTOCOL_ERROR: u16 = 1002;

static NONCE_COUNTER: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, PartialEq, Eq)]
struct ParsedWsUrl {
    host: String,
    port: u16,
    host_header: String,
    resource: String,
}

#[derive(Debug)]
struct Frame {
    fin: bool,
    opcode: u8,
    payload: Vec<u8>,
}

#[derive(Debug)]
pub struct WsStream {
    stream: TcpStream,
    read_buf: Vec<u8>,
    read_pos: usize,
    prng_state: u64,
    closed: bool,
}

impl WsStream {
    pub fn connect(ws_url: &str) -> Result<Self, String> {
        Self::connect_with_timeout(ws_url, DEFAULT_TIMEOUT_MS)
    }

    pub fn connect_with_timeout(ws_url: &str, timeout_ms: u64) -> Result<Self, String> {
        if timeout_ms == 0 {
            return Err("WebSocket timeout_ms must be greater than 0".to_string());
        }

        let parsed = parse_ws_url(ws_url)?;
        let timeout = Duration::from_millis(timeout_ms);
        let stream = connect_tcp(&parsed.host, parsed.port, timeout)?;

        stream
            .set_read_timeout(Some(timeout))
            .map_err(|e| format!("failed to set TCP read timeout: {e}"))?;
        stream
            .set_write_timeout(Some(timeout))
            .map_err(|e| format!("failed to set TCP write timeout: {e}"))?;
        let _ = stream.set_nodelay(true);

        let mut ws = Self {
            stream,
            read_buf: Vec::with_capacity(4096),
            read_pos: 0,
            prng_state: seed_prng(),
            closed: false,
        };

        ws.perform_handshake(&parsed)?;
        Ok(ws)
    }

    pub fn send_text(&mut self, msg: &str) -> Result<(), String> {
        if self.closed {
            return Err("WebSocket connection is closed".to_string());
        }
        let bytes = msg.as_bytes();
        if bytes.len() > MAX_MESSAGE_SIZE {
            return Err(format!(
                "outbound WebSocket message size {} exceeds limit of {} bytes",
                bytes.len(),
                MAX_MESSAGE_SIZE
            ));
        }
        self.write_frame(true, OPCODE_TEXT, bytes)
    }

    pub fn recv_text(&mut self) -> Result<String, String> {
        if self.closed {
            return Err("WebSocket connection is closed".to_string());
        }

        let mut message_buf: Vec<u8> = Vec::new();
        let mut assembling_fragments = false;

        loop {
            let remaining_budget = MAX_MESSAGE_SIZE.saturating_sub(message_buf.len());
            let frame = self.read_frame(remaining_budget)?;

            match frame.opcode {
                OPCODE_PING => {
                    self.write_frame(true, OPCODE_PONG, &frame.payload)?;
                }
                OPCODE_PONG => {
                    // Unsolicited heartbeat Pong frames are ignored per RFC 6455 Section 5.5.3.
                }
                OPCODE_CLOSE => {
                    return Err(self.handle_peer_close(&frame.payload));
                }
                OPCODE_TEXT => {
                    if assembling_fragments {
                        self.fail_protocol();
                        return Err(
                            "received new text frame before fragmented message completed"
                                .to_string(),
                        );
                    }
                    if frame.fin {
                        return String::from_utf8(frame.payload).map_err(|e| {
                            self.fail_protocol();
                            format!("invalid UTF-8 in WebSocket text frame: {e}")
                        });
                    }
                    message_buf = frame.payload;
                    assembling_fragments = true;
                }
                OPCODE_CONTINUATION => {
                    if !assembling_fragments {
                        self.fail_protocol();
                        return Err("received unexpected WebSocket continuation frame".to_string());
                    }
                    message_buf.extend_from_slice(&frame.payload);
                    if frame.fin {
                        return String::from_utf8(message_buf).map_err(|e| {
                            self.fail_protocol();
                            format!("invalid UTF-8 in fragmented WebSocket text message: {e}")
                        });
                    }
                }
                OPCODE_BINARY => {
                    return Err(
                        "received unexpected binary WebSocket frame while expecting text"
                            .to_string(),
                    );
                }
                other => {
                    self.fail_protocol();
                    return Err(format!("unsupported WebSocket opcode: 0x{other:x}"));
                }
            }
        }
    }

    pub fn close(&mut self) -> Result<(), String> {
        if self.closed {
            return Ok(());
        }
        let code_bytes = CLOSE_NORMAL.to_be_bytes();
        let write_res = self.write_frame(true, OPCODE_CLOSE, &code_bytes);
        self.closed = true;
        let _ = self.stream.shutdown(Shutdown::Write);
        write_res
    }

    fn perform_handshake(&mut self, parsed: &ParsedWsUrl) -> Result<(), String> {
        let mut nonce = [0u8; 16];
        let hi = self.next_u64().to_le_bytes();
        let lo = self.next_u64().to_le_bytes();
        nonce[..8].copy_from_slice(&hi);
        nonce[8..].copy_from_slice(&lo);

        let sec_key = base64_encode(&nonce);
        let expected_accept = compute_accept_key(&sec_key);

        let request = format!(
            "GET {} HTTP/1.1\r\n\
             Host: {}\r\n\
             Upgrade: websocket\r\n\
             Connection: Upgrade\r\n\
             Sec-WebSocket-Key: {}\r\n\
             Sec-WebSocket-Version: 13\r\n\r\n",
            parsed.resource, parsed.host_header, sec_key
        );

        self.stream
            .write_all(request.as_bytes())
            .map_err(|e| format!("failed to send WebSocket handshake request: {e}"))?;
        self.stream
            .flush()
            .map_err(|e| format!("failed to flush WebSocket handshake request: {e}"))?;

        let header_end = loop {
            if let Some(pos) = find_header_terminator(&self.read_buf) {
                break pos;
            }
            if self.read_buf.len() >= MAX_HANDSHAKE_BYTES {
                return Err("WebSocket handshake response headers exceeded 16 KiB".to_string());
            }

            let mut chunk = [0u8; 1024];
            let max_read = chunk
                .len()
                .min(MAX_HANDSHAKE_BYTES.saturating_sub(self.read_buf.len()));
            match self.stream.read(&mut chunk[..max_read]) {
                Ok(0) => {
                    return Err(
                        "unexpected EOF while reading WebSocket handshake response".to_string()
                    );
                }
                Ok(n) => self.read_buf.extend_from_slice(&chunk[..n]),
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => {
                    return Err(format!("failed to read WebSocket handshake response: {e}"));
                }
            }
        };

        validate_handshake_response(&self.read_buf[..header_end], &expected_accept)?;

        let consumed = header_end + 4;
        if consumed >= self.read_buf.len() {
            self.read_buf.clear();
            self.read_pos = 0;
        } else {
            self.read_pos = consumed;
        }

        Ok(())
    }

    fn write_frame(&mut self, fin: bool, opcode: u8, payload: &[u8]) -> Result<(), String> {
        let mut header = [0u8; 14];
        header[0] = (if fin { 0x80 } else { 0x00 }) | (opcode & 0x0F);

        let header_len = if payload.len() <= 125 {
            header[1] = 0x80 | (payload.len() as u8);
            2
        } else if payload.len() <= u16::MAX as usize {
            header[1] = 0x80 | 126;
            let len_bytes = (payload.len() as u16).to_be_bytes();
            header[2..4].copy_from_slice(&len_bytes);
            4
        } else {
            header[1] = 0x80 | 127;
            let len_bytes = (payload.len() as u64).to_be_bytes();
            header[2..10].copy_from_slice(&len_bytes);
            10
        };

        let mask = self.next_mask_key();
        header[header_len..header_len + 4].copy_from_slice(&mask);
        let wire_header_len = header_len + 4;

        if payload.len() <= WRITE_CHUNK_SIZE - wire_header_len {
            let mut packet = [0u8; WRITE_CHUNK_SIZE];
            packet[..wire_header_len].copy_from_slice(&header[..wire_header_len]);
            for (i, &byte) in payload.iter().enumerate() {
                packet[wire_header_len + i] = byte ^ mask[i & 3];
            }
            let total_len = wire_header_len + payload.len();
            self.stream
                .write_all(&packet[..total_len])
                .map_err(|e| format!("failed to write WebSocket frame: {e}"))?;
        } else {
            self.stream
                .write_all(&header[..wire_header_len])
                .map_err(|e| format!("failed to write WebSocket frame header: {e}"))?;

            let mut chunk_buf = [0u8; WRITE_CHUNK_SIZE];
            let mut offset = 0usize;
            while offset < payload.len() {
                let take = WRITE_CHUNK_SIZE.min(payload.len() - offset);
                for (i, &byte) in payload[offset..offset + take].iter().enumerate() {
                    chunk_buf[i] = byte ^ mask[(offset + i) & 3];
                }
                self.stream
                    .write_all(&chunk_buf[..take])
                    .map_err(|e| format!("failed to write WebSocket frame payload: {e}"))?;
                offset += take;
            }
        }

        self.stream
            .flush()
            .map_err(|e| format!("failed to flush WebSocket stream: {e}"))
    }

    fn read_frame(&mut self, remaining_budget: usize) -> Result<Frame, String> {
        let mut hdr = [0u8; 2];
        self.read_exact_bytes(&mut hdr)?;

        let fin = (hdr[0] & 0x80) != 0;
        let rsv = hdr[0] & 0x70;
        let opcode = hdr[0] & 0x0F;
        let masked = (hdr[1] & 0x80) != 0;
        let len7 = hdr[1] & 0x7F;

        if rsv != 0 {
            self.fail_protocol();
            return Err(format!(
                "non-zero WebSocket RSV bits (0x{rsv:x}) without negotiated extensions"
            ));
        }
        if masked {
            self.fail_protocol();
            return Err("received masked frame from server (RFC 6455 violation)".to_string());
        }

        let is_control = (opcode & 0x08) != 0;
        if is_control {
            if !fin {
                self.fail_protocol();
                return Err("fragmented WebSocket control frame violates RFC 6455".to_string());
            }
            if len7 > 125 {
                self.fail_protocol();
                return Err(
                    "WebSocket control frame payload exceeds 125 bytes (RFC 6455 violation)"
                        .to_string(),
                );
            }
        }

        let payload_len: usize = match len7 {
            0..=125 => usize::from(len7),
            126 => {
                let mut ext = [0u8; 2];
                self.read_exact_bytes(&mut ext)?;
                usize::from(u16::from_be_bytes(ext))
            }
            127 => {
                let mut ext = [0u8; 8];
                self.read_exact_bytes(&mut ext)?;
                let raw = u64::from_be_bytes(ext);
                if (raw >> 63) != 0 {
                    self.fail_protocol();
                    return Err("invalid 64-bit WebSocket payload length with MSB set".to_string());
                }
                usize::try_from(raw).map_err(|_| {
                    self.fail_protocol();
                    "WebSocket frame payload length overflows platform usize".to_string()
                })?
            }
            _ => unreachable!(),
        };

        if !is_control && payload_len > remaining_budget {
            self.fail_protocol();
            return Err(format!(
                "WebSocket message exceeds maximum allowed size of {MAX_MESSAGE_SIZE} bytes"
            ));
        }

        let mut payload = vec![0u8; payload_len];
        if payload_len > 0 {
            self.read_exact_bytes(&mut payload)?;
        }

        Ok(Frame {
            fin,
            opcode,
            payload,
        })
    }

    fn read_exact_bytes(&mut self, out: &mut [u8]) -> Result<(), String> {
        let mut filled = 0usize;

        while filled < out.len() {
            let buffered = self.read_buf.len().saturating_sub(self.read_pos);
            if buffered > 0 {
                let copy_len = buffered.min(out.len() - filled);
                out[filled..filled + copy_len]
                    .copy_from_slice(&self.read_buf[self.read_pos..self.read_pos + copy_len]);
                self.read_pos += copy_len;
                filled += copy_len;
                if self.read_pos >= self.read_buf.len() {
                    self.read_buf.clear();
                    self.read_pos = 0;
                }
                continue;
            }

            let needed = out.len() - filled;
            if needed >= 4096 {
                match self.stream.read(&mut out[filled..]) {
                    Ok(0) => {
                        self.closed = true;
                        return Err("unexpected EOF on WebSocket stream".to_string());
                    }
                    Ok(n) => filled += n,
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                    Err(e) => return Err(format!("WebSocket read error: {e}")),
                }
            } else {
                let mut temp = [0u8; 4096];
                match self.stream.read(&mut temp) {
                    Ok(0) => {
                        self.closed = true;
                        return Err("unexpected EOF on WebSocket stream".to_string());
                    }
                    Ok(n) => {
                        let copy_len = n.min(needed);
                        out[filled..filled + copy_len].copy_from_slice(&temp[..copy_len]);
                        filled += copy_len;
                        if n > copy_len {
                            self.read_buf.extend_from_slice(&temp[copy_len..n]);
                        }
                    }
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                    Err(e) => return Err(format!("WebSocket read error: {e}")),
                }
            }
        }

        Ok(())
    }

    fn handle_peer_close(&mut self, payload: &[u8]) -> String {
        if payload.len() == 1 {
            let err_code = CLOSE_PROTOCOL_ERROR.to_be_bytes();
            let _ = self.write_frame(true, OPCODE_CLOSE, &err_code);
            self.closed = true;
            let _ = self.stream.shutdown(Shutdown::Both);
            return "received invalid 1-byte WebSocket Close frame".to_string();
        }

        let reply_payload: &[u8] = if payload.len() >= 2 {
            &payload[..2]
        } else {
            &[]
        };
        if !self.closed {
            let _ = self.write_frame(true, OPCODE_CLOSE, reply_payload);
            self.closed = true;
            let _ = self.stream.shutdown(Shutdown::Both);
        }

        if payload.len() >= 2 {
            let code = u16::from_be_bytes([payload[0], payload[1]]);
            match std::str::from_utf8(&payload[2..]) {
                Ok(reason) if !reason.is_empty() => {
                    format!("WebSocket closed by peer (code {code}: {reason})")
                }
                Ok(_) => format!("WebSocket closed by peer (code {code})"),
                Err(_) => format!("WebSocket closed by peer (code {code}, invalid UTF-8 reason)"),
            }
        } else {
            "WebSocket closed by peer".to_string()
        }
    }

    fn fail_protocol(&mut self) {
        if !self.closed {
            let err_code = CLOSE_PROTOCOL_ERROR.to_be_bytes();
            let _ = self.write_frame(true, OPCODE_CLOSE, &err_code);
            self.closed = true;
            let _ = self.stream.shutdown(Shutdown::Both);
        }
    }

    fn next_u64(&mut self) -> u64 {
        self.prng_state = self.prng_state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        mix_u64(self.prng_state)
    }

    fn next_mask_key(&mut self) -> [u8; 4] {
        let mut raw = self.next_u64() as u32;
        if raw == 0 {
            raw = 0x9E37_79B9;
        }
        raw.to_le_bytes()
    }
}

fn parse_ws_url(ws_url: &str) -> Result<ParsedWsUrl, String> {
    if ws_url.is_empty() {
        return Err("WebSocket URL must not be empty".to_string());
    }
    if ws_url.bytes().any(|b| b <= 0x20 || b == 0x7F) {
        return Err("WebSocket URL contains invalid whitespace or control characters".to_string());
    }

    let Some((scheme, rest)) = ws_url.split_once("://") else {
        return Err("invalid WebSocket URL: missing scheme delimiter '://'".to_string());
    };
    if scheme.eq_ignore_ascii_case("wss") {
        return Err("wss:// (TLS) is not supported by zero-dependency WsStream".to_string());
    }
    if !scheme.eq_ignore_ascii_case("ws") {
        return Err(format!(
            "unsupported WebSocket URL scheme '{scheme}': expected 'ws'"
        ));
    }
    if rest.contains('#') {
        return Err("WebSocket URL must not contain a fragment ('#')".to_string());
    }

    let (authority, resource) = match (rest.find('/'), rest.find('?')) {
        (Some(slash), Some(query)) if query < slash => {
            (&rest[..query], format!("/{}", &rest[query..]))
        }
        (Some(slash), _) => (&rest[..slash], rest[slash..].to_string()),
        (None, Some(query)) => (&rest[..query], format!("/{}", &rest[query..])),
        (None, None) => (rest, "/".to_string()),
    };

    if authority.is_empty() {
        return Err("invalid WebSocket URL: empty authority".to_string());
    }
    if authority.contains('@') {
        return Err("WebSocket URL userinfo ('@') is not supported".to_string());
    }

    if let Some(after_open) = authority.strip_prefix('[') {
        let Some((ipv6_host, after_close)) = after_open.split_once(']') else {
            return Err("invalid WebSocket URL: unclosed IPv6 bracket".to_string());
        };
        if ipv6_host.is_empty() {
            return Err("invalid WebSocket URL: empty IPv6 host".to_string());
        }
        let port = if after_close.is_empty() {
            DEFAULT_WS_PORT
        } else if let Some(port_str) = after_close.strip_prefix(':') {
            parse_port(port_str)?
        } else {
            return Err(
                "invalid WebSocket URL: unexpected trailing characters after IPv6 host".to_string(),
            );
        };
        let host_header = if port == DEFAULT_WS_PORT {
            format!("[{ipv6_host}]")
        } else {
            format!("[{ipv6_host}]:{port}")
        };
        return Ok(ParsedWsUrl {
            host: ipv6_host.to_string(),
            port,
            host_header,
            resource,
        });
    }

    let (host, port) = match authority.split_once(':') {
        Some((h, port_str)) => {
            if port_str.contains(':') {
                return Err(
                    "IPv6 literal in WebSocket URL must be enclosed in brackets".to_string()
                );
            }
            (h, parse_port(port_str)?)
        }
        None => (authority, DEFAULT_WS_PORT),
    };

    if host.is_empty() {
        return Err("invalid WebSocket URL: empty host".to_string());
    }

    let host_header = if port == DEFAULT_WS_PORT {
        host.to_string()
    } else {
        format!("{host}:{port}")
    };

    Ok(ParsedWsUrl {
        host: host.to_string(),
        port,
        host_header,
        resource,
    })
}

fn parse_port(port_str: &str) -> Result<u16, String> {
    if port_str.is_empty() {
        return Err("invalid WebSocket URL: empty port".to_string());
    }
    let port: u16 = port_str
        .parse()
        .map_err(|_| format!("invalid WebSocket URL port: '{port_str}'"))?;
    if port == 0 {
        return Err("invalid WebSocket URL: port must not be 0".to_string());
    }
    Ok(port)
}

fn connect_tcp(host: &str, port: u16, timeout: Duration) -> Result<TcpStream, String> {
    let mut addrs: Vec<SocketAddr> = (host, port)
        .to_socket_addrs()
        .map_err(|e| format!("failed to resolve WebSocket host '{host}:{port}': {e}"))?
        .collect();

    if addrs.is_empty() {
        return Err(format!("no socket addresses resolved for '{host}:{port}'"));
    }

    // Prefer IPv4 first because Chromium's local CDP endpoint binds 127.0.0.1 by default.
    addrs.sort_by_key(|addr| u8::from(!addr.is_ipv4()));

    let start = Instant::now();
    let mut last_err: Option<io::Error> = None;

    for addr in addrs {
        let Some(remaining) = timeout.checked_sub(start.elapsed()) else {
            return Err(format!(
                "timed out connecting to WebSocket endpoint '{host}:{port}'"
            ));
        };
        if remaining.is_zero() {
            return Err(format!(
                "timed out connecting to WebSocket endpoint '{host}:{port}'"
            ));
        }

        match TcpStream::connect_timeout(&addr, remaining) {
            Ok(stream) => return Ok(stream),
            Err(err) => last_err = Some(err),
        }
    }

    match last_err {
        Some(err) => Err(format!("failed to connect to '{host}:{port}': {err}")),
        None => Err(format!("failed to connect to '{host}:{port}'")),
    }
}

fn find_header_terminator(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|w| w == b"\r\n\r\n")
}

fn validate_handshake_response(header_bytes: &[u8], expected_accept: &str) -> Result<(), String> {
    let header_text = std::str::from_utf8(header_bytes)
        .map_err(|_| "WebSocket handshake response contains non-UTF-8 headers".to_string())?;

    let mut lines = header_text.split("\r\n");
    let status_line = lines
        .next()
        .ok_or_else(|| "empty WebSocket handshake response".to_string())?;

    let mut status_parts = status_line.split_whitespace();
    let http_version = status_parts.next().unwrap_or("");
    let status_code = status_parts.next().unwrap_or("");
    if http_version != "HTTP/1.1" || status_code != "101" {
        return Err(format!(
            "WebSocket handshake failed with HTTP status line: '{status_line}'"
        ));
    }

    let mut has_upgrade_websocket = false;
    let mut has_connection_upgrade = false;
    let mut accept_header: Option<&str> = None;

    for line in lines {
        if line.is_empty() {
            continue;
        }
        let Some((raw_name, raw_value)) = line.split_once(':') else {
            return Err(format!(
                "malformed HTTP header in WebSocket handshake: '{line}'"
            ));
        };
        let name = raw_name.trim();
        let value = raw_value.trim();

        if name.eq_ignore_ascii_case("upgrade") {
            if value
                .split(',')
                .any(|tok| tok.trim().eq_ignore_ascii_case("websocket"))
            {
                has_upgrade_websocket = true;
            }
        } else if name.eq_ignore_ascii_case("connection") {
            if value
                .split(',')
                .any(|tok| tok.trim().eq_ignore_ascii_case("upgrade"))
            {
                has_connection_upgrade = true;
            }
        } else if name.eq_ignore_ascii_case("sec-websocket-accept") {
            if accept_header.is_some() {
                return Err("duplicate Sec-WebSocket-Accept header in response".to_string());
            }
            accept_header = Some(value);
        }
    }

    if !has_upgrade_websocket {
        return Err("WebSocket handshake missing valid 'Upgrade: websocket' header".to_string());
    }
    if !has_connection_upgrade {
        return Err("WebSocket handshake missing valid 'Connection: Upgrade' header".to_string());
    }

    match accept_header {
        Some(actual) if actual == expected_accept => Ok(()),
        Some(actual) => Err(format!(
            "Sec-WebSocket-Accept mismatch: expected '{expected_accept}', got '{actual}'"
        )),
        None => Err("WebSocket handshake missing 'Sec-WebSocket-Accept' header".to_string()),
    }
}

fn compute_accept_key(client_key: &str) -> String {
    let mut input = Vec::with_capacity(client_key.len() + WS_GUID.len());
    input.extend_from_slice(client_key.as_bytes());
    input.extend_from_slice(WS_GUID.as_bytes());
    let digest = sha1(&input);
    base64_encode(&digest)
}

fn sha1(data: &[u8]) -> [u8; 20] {
    let mut state: [u32; 5] = [
        0x6745_2301,
        0xEFCD_AB89,
        0x98BA_DCFE,
        0x1032_5476,
        0xC3D2_E1F0,
    ];

    let (blocks, remainder) = data.as_chunks::<64>();
    for block in blocks {
        sha1_process_block(&mut state, block);
    }

    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut tail = [0u8; 128];
    tail[..remainder.len()].copy_from_slice(remainder);
    tail[remainder.len()] = 0x80;

    if remainder.len() < 56 {
        tail[56..64].copy_from_slice(&bit_len.to_be_bytes());
        let (tail_blocks, _) = tail.as_chunks::<64>();
        sha1_process_block(&mut state, &tail_blocks[0]);
    } else {
        tail[120..128].copy_from_slice(&bit_len.to_be_bytes());
        let (tail_blocks, _) = tail.as_chunks::<64>();
        sha1_process_block(&mut state, &tail_blocks[0]);
        sha1_process_block(&mut state, &tail_blocks[1]);
    }

    let mut out = [0u8; 20];
    for (i, word) in state.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&word.to_be_bytes());
    }
    out
}

fn sha1_process_block(state: &mut [u32; 5], block: &[u8; 64]) {
    let mut w = [0u32; 80];
    let (words, _) = block.as_chunks::<4>();
    for (word, bytes) in w.iter_mut().take(16).zip(words) {
        *word = u32::from_be_bytes(*bytes);
    }
    for i in 16..80 {
        w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
    }

    let [mut a, mut b, mut c, mut d, mut e] = *state;
    for (i, &wi) in w.iter().enumerate() {
        let (f, k) = match i {
            0..=19 => ((b & c) | ((!b) & d), 0x5A82_7999),
            20..=39 => (b ^ c ^ d, 0x6ED9_EBA1),
            40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1B_BCDC),
            _ => (b ^ c ^ d, 0xCA62_C1D6),
        };
        let temp = a
            .rotate_left(5)
            .wrapping_add(f)
            .wrapping_add(e)
            .wrapping_add(k)
            .wrapping_add(wi);
        e = d;
        d = c;
        c = b.rotate_left(30);
        b = a;
        a = temp;
    }

    state[0] = state[0].wrapping_add(a);
    state[1] = state[1].wrapping_add(b);
    state[2] = state[2].wrapping_add(c);
    state[3] = state[3].wrapping_add(d);
    state[4] = state[4].wrapping_add(e);
}

fn base64_encode(data: &[u8]) -> String {
    if data.is_empty() {
        return String::new();
    }
    let mut out = Vec::with_capacity(data.len().div_ceil(3) * 4);

    let (chunks, rem) = data.as_chunks::<3>();
    for &[b0, b1, b2] in chunks {
        out.push(BASE64_TABLE[usize::from(b0 >> 2)]);
        out.push(BASE64_TABLE[usize::from(((b0 & 0x03) << 4) | (b1 >> 4))]);
        out.push(BASE64_TABLE[usize::from(((b1 & 0x0F) << 2) | (b2 >> 6))]);
        out.push(BASE64_TABLE[usize::from(b2 & 0x3F)]);
    }

    match rem {
        [b0] => {
            out.push(BASE64_TABLE[usize::from(b0 >> 2)]);
            out.push(BASE64_TABLE[usize::from((b0 & 0x03) << 4)]);
            out.push(b'=');
            out.push(b'=');
        }
        [b0, b1] => {
            out.push(BASE64_TABLE[usize::from(b0 >> 2)]);
            out.push(BASE64_TABLE[usize::from(((b0 & 0x03) << 4) | (b1 >> 4))]);
            out.push(BASE64_TABLE[usize::from((b1 & 0x0F) << 2)]);
            out.push(b'=');
        }
        _ => {}
    }

    String::from_utf8(out).expect("Base64 output contains only ASCII bytes")
}

fn mix_u64(mut z: u64) -> u64 {
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

fn seed_prng() -> u64 {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0x243F_6A88_85A3_08D3);
    let pid = u64::from(std::process::id());
    let seq = NONCE_COUNTER.fetch_add(1, Ordering::Relaxed);
    let mut hasher = DefaultHasher::new();
    std::thread::current().id().hash(&mut hasher);
    let tid_hash = hasher.finish();
    let stack_addr = std::ptr::from_ref(&nanos).addr() as u64;

    mix_u64(
        nanos
            ^ pid.rotate_left(17)
            ^ seq.wrapping_mul(0x9E37_79B9_7F4A_7C15)
            ^ tid_hash
            ^ stack_addr,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::thread;

    fn to_hex(bytes: &[u8]) -> String {
        let mut s = String::with_capacity(bytes.len() * 2);
        for b in bytes {
            use std::fmt::Write as _;
            let _ = write!(&mut s, "{b:02x}");
        }
        s
    }

    fn accept_mock_handshake(stream: &mut TcpStream) -> String {
        let mut buf = Vec::new();
        let mut chunk = [0u8; 1024];
        let header_end = loop {
            if let Some(pos) = find_header_terminator(&buf) {
                break pos;
            }
            let n = stream.read(&mut chunk).expect("read client handshake");
            assert!(n > 0, "unexpected EOF in mock server handshake");
            buf.extend_from_slice(&chunk[..n]);
        };

        let req = std::str::from_utf8(&buf[..header_end]).expect("valid UTF-8 request");
        let mut request_line = String::new();
        let mut ws_key = None;
        for (idx, line) in req.split("\r\n").enumerate() {
            if idx == 0 {
                request_line = line.to_string();
            } else if let Some((k, v)) = line.split_once(':') {
                if k.trim().eq_ignore_ascii_case("sec-websocket-key") {
                    ws_key = Some(v.trim().to_string());
                }
            }
        }

        let key = ws_key.expect("client must send Sec-WebSocket-Key");
        let accept = compute_accept_key(&key);
        let resp = format!(
            "HTTP/1.1 101 Switching Protocols\r\n\
             Upgrade: websocket\r\n\
             Connection: Upgrade\r\n\
             Sec-WebSocket-Accept: {accept}\r\n\r\n"
        );
        stream
            .write_all(resp.as_bytes())
            .expect("write server 101 response");
        stream.flush().expect("flush server 101 response");
        request_line
    }

    fn read_masked_client_frame(stream: &mut TcpStream) -> (bool, u8, Vec<u8>, [u8; 4]) {
        let mut hdr = [0u8; 2];
        stream.read_exact(&mut hdr).expect("read client frame hdr");
        let fin = (hdr[0] & 0x80) != 0;
        let opcode = hdr[0] & 0x0F;
        let masked = (hdr[1] & 0x80) != 0;
        assert!(masked, "RFC 6455 requires client frames to set MASK bit");

        let len = match hdr[1] & 0x7F {
            n @ 0..=125 => usize::from(n),
            126 => {
                let mut ext = [0u8; 2];
                stream.read_exact(&mut ext).expect("read 16-bit length");
                usize::from(u16::from_be_bytes(ext))
            }
            127 => {
                let mut ext = [0u8; 8];
                stream.read_exact(&mut ext).expect("read 64-bit length");
                usize::try_from(u64::from_be_bytes(ext)).expect("usize len")
            }
            _ => unreachable!(),
        };

        let mut mask = [0u8; 4];
        stream.read_exact(&mut mask).expect("read 4-byte mask");

        let mut raw_payload = vec![0u8; len];
        if len > 0 {
            stream
                .read_exact(&mut raw_payload)
                .expect("read masked payload");
        }
        for (i, b) in raw_payload.iter_mut().enumerate() {
            *b ^= mask[i & 3];
        }
        (fin, opcode, raw_payload, mask)
    }

    fn write_unmasked_server_frame(stream: &mut TcpStream, fin: bool, opcode: u8, payload: &[u8]) {
        let mut hdr = Vec::with_capacity(10);
        hdr.push((if fin { 0x80 } else { 0x00 }) | (opcode & 0x0F));
        if payload.len() <= 125 {
            hdr.push(payload.len() as u8);
        } else if payload.len() <= u16::MAX as usize {
            hdr.push(126);
            hdr.extend_from_slice(&(payload.len() as u16).to_be_bytes());
        } else {
            hdr.push(127);
            hdr.extend_from_slice(&(payload.len() as u64).to_be_bytes());
        }
        stream.write_all(&hdr).expect("write server frame hdr");
        stream
            .write_all(payload)
            .expect("write server frame payload");
        stream.flush().expect("flush server frame");
    }

    #[test]
    fn test_sha1_fips_vectors_and_padding_boundaries() {
        assert_eq!(
            to_hex(&sha1(b"")),
            "da39a3ee5e6b4b0d3255bfef95601890afd80709"
        );
        assert_eq!(
            to_hex(&sha1(b"abc")),
            "a9993e364706816aba3e25717850c26c9cd0d89d"
        );
        assert_eq!(
            to_hex(&sha1(
                b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"
            )),
            "84983e441c3bd26ebaae4aa1f95129e5e54670f1"
        );
        // 55 bytes (single-block boundary), 56 bytes (two-block boundary), and 64/128 bytes
        assert_eq!(
            to_hex(&sha1(&[b'a'; 55])),
            "c1c8bbdc22796e28c0e15163d20899b65621d65a"
        );
        assert_eq!(
            to_hex(&sha1(&[b'a'; 56])),
            "c2db330f6083854c99d4b5bfb6e8f29f201be699"
        );
        assert_eq!(
            to_hex(&sha1(&[b'a'; 64])),
            "0098ba824b5c16427bd7a1122a5a442a25ec644d"
        );
        assert_eq!(
            to_hex(&sha1(&[b'a'; 128])),
            "ad5b3fdbcb526778c2839d2f151ea753995e26a0"
        );
    }

    #[test]
    fn test_base64_and_rfc6455_official_accept_vector() {
        assert_eq!(base64_encode(b""), "");
        assert_eq!(base64_encode(b"f"), "Zg==");
        assert_eq!(base64_encode(b"fo"), "Zm8=");
        assert_eq!(base64_encode(b"foo"), "Zm9v");
        assert_eq!(base64_encode(b"foob"), "Zm9vYg==");
        assert_eq!(base64_encode(b"fooba"), "Zm9vYmE=");
        assert_eq!(base64_encode(b"foobar"), "Zm9vYmFy");

        // Official RFC 6455 Section 1.3 / 4.2.2 handshake vector
        assert_eq!(
            compute_accept_key("dGhlIHNhbXBsZSBub25jZQ=="),
            "s3pPLMBiTxaQ9kYGzzhZRbK+xOo="
        );
    }

    #[test]
    fn test_url_parser_ipv4_localhost_and_defaults() {
        let ipv4 = parse_ws_url("ws://127.0.0.1:9222/devtools/page/ABC123").unwrap();
        assert_eq!(ipv4.host, "127.0.0.1");
        assert_eq!(ipv4.port, 9222);
        assert_eq!(ipv4.host_header, "127.0.0.1:9222");
        assert_eq!(ipv4.resource, "/devtools/page/ABC123");

        let localhost_query =
            parse_ws_url("ws://localhost:9222/devtools/browser/1?v=1&mode=headless").unwrap();
        assert_eq!(localhost_query.host, "localhost");
        assert_eq!(localhost_query.port, 9222);
        assert_eq!(localhost_query.host_header, "localhost:9222");
        assert_eq!(
            localhost_query.resource,
            "/devtools/browser/1?v=1&mode=headless"
        );

        let default_port = parse_ws_url("ws://localhost").unwrap();
        assert_eq!(default_port.host, "localhost");
        assert_eq!(default_port.port, 80);
        assert_eq!(default_port.host_header, "localhost");
        assert_eq!(default_port.resource, "/");

        let ipv6 = parse_ws_url("WS://[::1]:9333/cdp").unwrap();
        assert_eq!(ipv6.host, "::1");
        assert_eq!(ipv6.port, 9333);
        assert_eq!(ipv6.host_header, "[::1]:9333");
        assert_eq!(ipv6.resource, "/cdp");
    }

    #[test]
    fn test_url_parser_rejects_invalid_inputs() {
        assert!(parse_ws_url("").is_err());
        assert!(parse_ws_url("wss://127.0.0.1:9222/devtools").is_err());
        assert!(parse_ws_url("http://127.0.0.1:9222/devtools").is_err());
        assert!(parse_ws_url("ws:///devtools").is_err());
        assert!(parse_ws_url("ws://127.0.0.1:0/devtools").is_err());
        assert!(parse_ws_url("ws://127.0.0.1:70000/devtools").is_err());
        assert!(parse_ws_url("ws://127.0.0.1:9222/devtools#frag").is_err());
        assert!(parse_ws_url("ws://127.0.0.1:9222/dev tools").is_err());
    }

    #[test]
    fn test_handshake_and_masked_text_roundtrip_via_localhost() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind ephemeral port");
        let port = listener.local_addr().unwrap().port();

        let server = thread::spawn(move || {
            let (mut conn, _) = listener.accept().expect("accept client");
            let req_line = accept_mock_handshake(&mut conn);
            assert_eq!(req_line, "GET /devtools/page/target-1 HTTP/1.1");

            let (fin, opcode, payload, mask) = read_masked_client_frame(&mut conn);
            assert!(fin);
            assert_eq!(opcode, OPCODE_TEXT);
            assert_ne!(mask, [0, 0, 0, 0]);
            assert_eq!(payload, br#"{"id":1,"method":"DOMSnapshot.enable"}"#);

            write_unmasked_server_frame(&mut conn, true, OPCODE_TEXT, br#"{"id":1,"result":{}}"#);
        });

        let url = format!("ws://localhost:{port}/devtools/page/target-1");
        let mut ws = WsStream::connect(&url).expect("connect via localhost");
        ws.send_text(r#"{"id":1,"method":"DOMSnapshot.enable"}"#)
            .expect("send CDP command");
        let reply = ws.recv_text().expect("receive CDP response");
        assert_eq!(reply, r#"{"id":1,"result":{}}"#);

        server.join().expect("server thread clean exit");
    }

    #[test]
    fn test_handshake_rejects_invalid_sec_websocket_accept() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind ephemeral port");
        let port = listener.local_addr().unwrap().port();

        let server = thread::spawn(move || {
            let (mut conn, _) = listener.accept().expect("accept client");
            let mut buf = [0u8; 1024];
            let _ = conn.read(&mut buf).expect("read handshake");
            let bad_resp = "HTTP/1.1 101 Switching Protocols\r\n\
                            Upgrade: websocket\r\n\
                            Connection: Upgrade\r\n\
                            Sec-WebSocket-Accept: invalidAcceptValue12345678=\r\n\r\n";
            conn.write_all(bad_resp.as_bytes()).unwrap();
            conn.flush().unwrap();
        });

        let err = WsStream::connect(&format!("ws://127.0.0.1:{port}/cdp"))
            .expect_err("must reject invalid Sec-WebSocket-Accept");
        assert!(
            err.contains("Sec-WebSocket-Accept"),
            "unexpected error: {err}"
        );
        server.join().unwrap();
    }

    #[test]
    fn test_16bit_and_64bit_large_cdp_snapshot_send_and_recv() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind ephemeral port");
        let port = listener.local_addr().unwrap().port();

        // 16-bit payload length (126 <= len <= 65535)
        let medium_msg = "M".repeat(4_096);
        // 64-bit payload length (len > 65535), simulating large DOMSnapshot JSON
        let large_msg = format!(r#"{{"id":2,"snapshot":"{}"}}"#, "S".repeat(100_000));

        let expected_medium = medium_msg.clone();
        let expected_large = large_msg.clone();

        let server = thread::spawn(move || {
            let (mut conn, _) = listener.accept().expect("accept client");
            accept_mock_handshake(&mut conn);

            let (fin1, op1, pay1, _) = read_masked_client_frame(&mut conn);
            assert!(fin1);
            assert_eq!(op1, OPCODE_TEXT);
            assert_eq!(pay1, expected_medium.as_bytes());
            write_unmasked_server_frame(&mut conn, true, OPCODE_TEXT, &pay1);

            let (fin2, op2, pay2, _) = read_masked_client_frame(&mut conn);
            assert!(fin2);
            assert_eq!(op2, OPCODE_TEXT);
            assert_eq!(pay2, expected_large.as_bytes());
            write_unmasked_server_frame(&mut conn, true, OPCODE_TEXT, &pay2);
        });

        let mut ws =
            WsStream::connect_with_timeout(&format!("ws://127.0.0.1:{port}/snapshot"), 5_000)
                .expect("connect");

        ws.send_text(&medium_msg).expect("send 16-bit frame");
        assert_eq!(ws.recv_text().expect("recv 16-bit frame"), medium_msg);

        ws.send_text(&large_msg).expect("send 64-bit frame");
        assert_eq!(ws.recv_text().expect("recv 64-bit frame"), large_msg);

        server.join().unwrap();
    }

    #[test]
    fn test_fragmented_frames_reassembly_with_split_multibyte_utf8() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind ephemeral port");
        let port = listener.local_addr().unwrap().port();

        let full_text = r#"{"title":"Trench空間レイアウト検証","nodes":[1,2,3,4]}"#;
        let bytes = full_text.as_bytes().to_vec();
        // Split right inside a 3-byte Japanese UTF-8 codepoint to verify byte-level reassembly
        let split1 = 17;
        let split2 = 25;

        let server = thread::spawn(move || {
            let (mut conn, _) = listener.accept().expect("accept client");
            accept_mock_handshake(&mut conn);

            write_unmasked_server_frame(&mut conn, false, OPCODE_TEXT, &bytes[..split1]);
            write_unmasked_server_frame(
                &mut conn,
                false,
                OPCODE_CONTINUATION,
                &bytes[split1..split2],
            );
            write_unmasked_server_frame(&mut conn, true, OPCODE_CONTINUATION, &bytes[split2..]);
        });

        let mut ws = WsStream::connect(&format!("ws://127.0.0.1:{port}/frag")).expect("connect");
        let received = ws.recv_text().expect("reassemble fragmented text");
        assert_eq!(received, full_text);

        server.join().unwrap();
    }

    #[test]
    fn test_automatic_pong_response_interleaved_with_fragments() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind ephemeral port");
        let port = listener.local_addr().unwrap().port();

        let server = thread::spawn(move || {
            let (mut conn, _) = listener.accept().expect("accept client");
            accept_mock_handshake(&mut conn);

            // Start fragmented text message
            write_unmasked_server_frame(&mut conn, false, OPCODE_TEXT, b"{\"part\":");
            // Inject control Ping frame mid-fragmentation (RFC 6455 Section 5.4)
            write_unmasked_server_frame(&mut conn, true, OPCODE_PING, b"cdp-ping-payload");

            // Client must automatically respond with a masked Pong echoing the payload
            let (pong_fin, pong_op, pong_payload, _) = read_masked_client_frame(&mut conn);
            assert!(pong_fin);
            assert_eq!(pong_op, OPCODE_PONG);
            assert_eq!(pong_payload, b"cdp-ping-payload");

            // Complete fragmented text message
            write_unmasked_server_frame(&mut conn, true, OPCODE_CONTINUATION, b"\"complete\"}");
        });

        let mut ws = WsStream::connect(&format!("ws://127.0.0.1:{port}/ping")).expect("connect");
        let msg = ws.recv_text().expect("recv after handling ping");
        assert_eq!(msg, r#"{"part":"complete"}"#);

        server.join().unwrap();
    }

    #[test]
    fn test_close_frame_client_and_server_initiated() {
        // 1. Client-initiated close()
        let listener1 = TcpListener::bind("127.0.0.1:0").unwrap();
        let port1 = listener1.local_addr().unwrap().port();
        let server1 = thread::spawn(move || {
            let (mut conn, _) = listener1.accept().unwrap();
            accept_mock_handshake(&mut conn);
            let (fin, opcode, payload, _) = read_masked_client_frame(&mut conn);
            assert!(fin);
            assert_eq!(opcode, OPCODE_CLOSE);
            assert_eq!(payload, CLOSE_NORMAL.to_be_bytes());
        });

        let mut ws1 = WsStream::connect(&format!("ws://127.0.0.1:{port1}/close1")).unwrap();
        ws1.close().expect("client close succeeds");
        ws1.close().expect("second close is idempotent");
        assert!(ws1.send_text("after close").is_err());
        assert!(ws1.recv_text().is_err());
        server1.join().unwrap();

        // 2. Server-initiated Close frame
        let listener2 = TcpListener::bind("127.0.0.1:0").unwrap();
        let port2 = listener2.local_addr().unwrap().port();
        let server2 = thread::spawn(move || {
            let (mut conn, _) = listener2.accept().unwrap();
            accept_mock_handshake(&mut conn);

            let mut close_payload = Vec::new();
            close_payload.extend_from_slice(&CLOSE_NORMAL.to_be_bytes());
            close_payload.extend_from_slice(b"done");
            write_unmasked_server_frame(&mut conn, true, OPCODE_CLOSE, &close_payload);

            let (fin, opcode, reply_payload, _) = read_masked_client_frame(&mut conn);
            assert!(fin);
            assert_eq!(opcode, OPCODE_CLOSE);
            assert_eq!(reply_payload, CLOSE_NORMAL.to_be_bytes());
        });

        let mut ws2 = WsStream::connect(&format!("ws://127.0.0.1:{port2}/close2")).unwrap();
        let err = ws2
            .recv_text()
            .expect_err("server close must terminate recv_text");
        assert!(err.contains("1000"), "expected status code in error: {err}");
        server2.join().unwrap();
    }

    #[test]
    fn test_max_message_size_64mib_limit_protection() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();

        let server = thread::spawn(move || {
            let (mut conn, _) = listener.accept().unwrap();
            accept_mock_handshake(&mut conn);

            // Craft a 64-bit frame header advertising 64 MiB + 1 byte without sending huge payload
            let oversized = (MAX_MESSAGE_SIZE as u64) + 1;
            let mut raw_hdr = [0u8; 10];
            raw_hdr[0] = 0x80 | OPCODE_TEXT;
            raw_hdr[1] = 127;
            raw_hdr[2..10].copy_from_slice(&oversized.to_be_bytes());
            let _ = conn.write_all(&raw_hdr);
            let _ = conn.flush();
        });

        let mut ws = WsStream::connect(&format!("ws://127.0.0.1:{port}/oversize")).unwrap();
        let err = ws
            .recv_text()
            .expect_err("must reject frame exceeding 64 MiB");
        assert!(
            err.contains("exceeds maximum allowed size"),
            "unexpected error: {err}"
        );
        server.join().unwrap();

        // Also verify cumulative fragmented message exceeding 64 MiB is rejected
        let listener2 = TcpListener::bind("127.0.0.1:0").unwrap();
        let port2 = listener2.local_addr().unwrap().port();
        let server2 = thread::spawn(move || {
            let (mut conn, _) = listener2.accept().unwrap();
            accept_mock_handshake(&mut conn);

            // First fragment: 16 bytes
            write_unmasked_server_frame(&mut conn, false, OPCODE_TEXT, &[b'x'; 16]);
            // Continuation header claiming MAX_MESSAGE_SIZE - 8 bytes (cumulative > 64 MiB)
            let rem_over = (MAX_MESSAGE_SIZE as u64) - 8;
            let mut raw_hdr = [0u8; 10];
            raw_hdr[0] = 0x80 | OPCODE_CONTINUATION;
            raw_hdr[1] = 127;
            raw_hdr[2..10].copy_from_slice(&rem_over.to_be_bytes());
            let _ = conn.write_all(&raw_hdr);
            let _ = conn.flush();
        });

        let mut ws2 = WsStream::connect(&format!("ws://127.0.0.1:{port2}/oversize-frag")).unwrap();
        let err2 = ws2
            .recv_text()
            .expect_err("must reject cumulative fragmented frames exceeding 64 MiB");
        assert!(err2.contains("exceeds maximum allowed size"));
        server2.join().unwrap();
    }

    #[test]
    fn test_connect_with_timeout_zero_rejected() {
        let err = WsStream::connect_with_timeout("ws://127.0.0.1:9222/cdp", 0)
            .expect_err("zero timeout must fail");
        assert!(err.contains("timeout_ms"));
    }

    #[test]
    fn test_coalesced_handshake_and_immediate_server_frame() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();

        let server = thread::spawn(move || {
            let (mut conn, _) = listener.accept().unwrap();
            let mut buf = Vec::new();
            let mut chunk = [0u8; 1024];
            let header_end = loop {
                if let Some(pos) = find_header_terminator(&buf) {
                    break pos;
                }
                let n = conn.read(&mut chunk).unwrap();
                buf.extend_from_slice(&chunk[..n]);
            };
            let req = std::str::from_utf8(&buf[..header_end]).unwrap();
            let key = req
                .split("\r\n")
                .find_map(|line| {
                    let (k, v) = line.split_once(':')?;
                    k.trim()
                        .eq_ignore_ascii_case("sec-websocket-key")
                        .then(|| v.trim())
                })
                .unwrap();
            let accept = compute_accept_key(key);

            let event_json = br#"{"method":"Inspector.attached"}"#;
            let mut coalesced = format!(
                "HTTP/1.1 101 Switching Protocols\r\n\
                 Upgrade: websocket\r\n\
                 Connection: Upgrade\r\n\
                 Sec-WebSocket-Accept: {accept}\r\n\r\n"
            )
            .into_bytes();
            coalesced.push(0x80 | OPCODE_TEXT);
            coalesced.push(event_json.len() as u8);
            coalesced.extend_from_slice(event_json);

            conn.write_all(&coalesced).unwrap();
            conn.flush().unwrap();
        });

        let mut ws = WsStream::connect(&format!("ws://127.0.0.1:{port}/coalesced")).unwrap();
        let msg = ws
            .recv_text()
            .expect("must read frame coalesced with 101 handshake");
        assert_eq!(msg, r#"{"method":"Inspector.attached"}"#);
        server.join().unwrap();
    }
}
