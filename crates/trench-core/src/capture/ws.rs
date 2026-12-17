use std::net::TcpStream;

pub struct WsStream {
    _stream: Option<TcpStream>,
}

impl WsStream {
    pub fn connect(ws_url: &str) -> Result<Self, String> {
        Err(format!(
            "WebSocket transport stub not yet connected: {ws_url}"
        ))
    }

    pub fn send_text(&mut self, _msg: &str) -> Result<(), String> {
        Err("WebSocket send_text stub".to_string())
    }

    pub fn recv_text(&mut self) -> Result<String, String> {
        Err("WebSocket recv_text stub".to_string())
    }
}
