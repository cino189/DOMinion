use anyhow::{anyhow, bail, Context, Result};
use serde::Deserialize;
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::Duration;
use tungstenite::stream::MaybeTlsStream;
use tungstenite::{connect, Message, WebSocket};
use url::Url;

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CdpTargetInfo {
    pub id: String,
    #[serde(rename = "type")]
    pub target_type: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub url: String,
    pub web_socket_debugger_url: Option<String>,
}

/// Minimal HTTP/1.1 GET helper for local CDP JSON endpoints (`/json/list`, `/json/version`)
/// so we don't need native TLS / OpenSSL build dependencies.
pub fn http_get_raw(endpoint_url: &str) -> Result<String> {
    let parsed = Url::parse(endpoint_url)
        .with_context(|| format!("invalid CDP HTTP URL '{endpoint_url}'"))?;
    let host = parsed
        .host_str()
        .ok_or_else(|| anyhow!("CDP URL missing host"))?;
    let port = parsed.port_or_known_default().unwrap_or(9222);
    let path_and_query = match parsed.query() {
        Some(q) => format!("{}?{q}", parsed.path()),
        None => parsed.path().to_string(),
    };

    let addr = format!("{host}:{port}")
        .to_socket_addrs()?
        .next()
        .ok_or_else(|| anyhow!("could not resolve CDP host {host}:{port}"))?;

    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_secs(3))
        .with_context(|| format!("could not connect to CDP at {addr}"))?;
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    stream.set_write_timeout(Some(Duration::from_secs(5)))?;

    let req = format!(
        "GET {path_and_query} HTTP/1.1\r\nHost: {host}:{port}\r\nConnection: close\r\n\r\n"
    );
    stream.write_all(req.as_bytes())?;

    // Chrome's DevTools HTTP server keeps HTTP/1.1 sockets open (ignoring `Connection: close`),
    // so read until `Content-Length` bytes have arrived rather than blocking on `read_to_end`!
    let mut buf = Vec::with_capacity(4096);
    let mut chunk = [0u8; 4096];
    let mut header_end: Option<usize> = None;
    let mut expected_body_len: Option<usize> = None;
    let mut is_chunked = false;

    loop {
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                buf.extend_from_slice(&chunk[..n]);
                if header_end.is_none() {
                    if let Some(pos) = find_subslice(&buf, b"\r\n\r\n") {
                        let end = pos + 4;
                        header_end = Some(end);
                        let headers_str = String::from_utf8_lossy(&buf[..pos]);
                        for line in headers_str.lines() {
                            let lower = line.to_ascii_lowercase();
                            if let Some(rest) = lower.strip_prefix("content-length:") {
                                expected_body_len = rest.trim().parse::<usize>().ok();
                            } else if lower.contains("transfer-encoding:")
                                && lower.contains("chunked")
                            {
                                is_chunked = true;
                            }
                        }
                    }
                }

                if let Some(h_end) = header_end {
                    let received_body = &buf[h_end..];
                    if let Some(exp_len) = expected_body_len {
                        if received_body.len() >= exp_len {
                            break;
                        }
                    } else if is_chunked && find_subslice(received_body, b"\r\n0\r\n\r\n").is_some()
                    {
                        break;
                    }
                }
            }
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) && header_end.is_some() =>
            {
                break;
            }
            Err(e) => return Err(e.into()),
        }
    }

    let raw = String::from_utf8_lossy(&buf);
    let (headers_part, body) = raw
        .split_once("\r\n\r\n")
        .ok_or_else(|| anyhow!("malformed HTTP response from CDP endpoint"))?;

    let status_line = headers_part.lines().next().unwrap_or_default();
    if !status_line.contains(" 200") {
        bail!("CDP HTTP endpoint returned non-200 status: {status_line} ({body})");
    }

    if is_chunked {
        decode_chunked_body(body)
    } else if let Some(exp_len) = expected_body_len {
        let end = exp_len.min(body.len());
        Ok(body[..end].trim().to_string())
    } else {
        Ok(body.trim().to_string())
    }
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

fn decode_chunked_body(mut rest: &str) -> Result<String> {
    let mut out = String::new();
    while let Some((len_hex, after_len)) = rest.split_once("\r\n") {
        let chunk_len = usize::from_str_radix(len_hex.trim(), 16).unwrap_or(0);
        if chunk_len == 0 {
            break;
        }
        if after_len.len() < chunk_len {
            out.push_str(after_len);
            break;
        }
        out.push_str(&after_len[..chunk_len]);
        rest = after_len[chunk_len..].trim_start_matches("\r\n");
    }
    Ok(out)
}

pub fn list_page_targets(cdp_base_url: &str) -> Result<Vec<CdpTargetInfo>> {
    let base = cdp_base_url.trim_end_matches('/');
    let body = http_get_raw(&format!("{base}/json/list"))?;
    let all: Vec<CdpTargetInfo> =
        serde_json::from_str(&body).context("failed to parse CDP /json/list response")?;
    Ok(all
        .into_iter()
        .filter(|t| t.target_type == "page" && t.web_socket_debugger_url.is_some())
        .collect())
}

pub struct CdpSession {
    ws: WebSocket<MaybeTlsStream<TcpStream>>,
    next_id: u64,
}

impl CdpSession {
    pub fn connect(ws_url: &str) -> Result<Self> {
        let (ws, _) = connect(ws_url)
            .with_context(|| format!("failed to open CDP WebSocket '{ws_url}'. (Tip: start Chrome with --remote-allow-origins=*)"))?;
        Ok(Self { ws, next_id: 1 })
    }

    pub fn call(&mut self, method: &str, params: Value) -> Result<Value> {
        let id = self.next_id;
        self.next_id += 1;

        let payload = json!({
            "id": id,
            "method": method,
            "params": params,
        });
        self.ws.send(Message::Text(payload.to_string().into()))?;

        loop {
            let msg = self.ws.read().context("CDP WebSocket connection closed")?;
            match msg {
                Message::Text(txt) => {
                    let v: Value = serde_json::from_str(&txt)?;
                    if v.get("id").and_then(Value::as_u64) == Some(id) {
                        if let Some(err) = v.get("error") {
                            bail!("CDP call '{method}' failed: {err}");
                        }
                        return Ok(v.get("result").cloned().unwrap_or(Value::Null));
                    }
                    // Ignore async CDP event notifications while waiting for command reply.
                }
                Message::Ping(data) => {
                    let _ = self.ws.send(Message::Pong(data));
                }
                Message::Close(_) => bail!("CDP WebSocket closed unexpectedly"),
                _ => {}
            }
        }
    }

    pub fn evaluate_json(&mut self, js_expression: &str) -> Result<Value> {
        let res = self.call(
            "Runtime.evaluate",
            json!({
                "expression": js_expression,
                "returnByValue": true,
                "awaitPromise": true,
            }),
        )?;
        if let Some(exc) = res.get("exceptionDetails") {
            bail!("JS evaluation threw an exception in page: {exc}");
        }
        Ok(res
            .pointer("/result/value")
            .cloned()
            .unwrap_or(Value::Null))
    }

    pub fn capture_viewport_png_bytes(&mut self) -> Result<Vec<u8>> {
        use base64::Engine as _;
        let res = self.call(
            "Page.captureScreenshot",
            json!({
                "format": "png",
                "captureBeyondViewport": false,
            }),
        )?;
        let b64 = res
            .get("data")
            .and_then(Value::as_str)
            .ok_or_else(|| anyhow!("Page.captureScreenshot returned no base64 data"))?;
        base64::engine::general_purpose::STANDARD
            .decode(b64)
            .context("failed to decode CDP PNG screenshot base64")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::thread;

    #[test]
    fn http_get_raw_handles_keep_alive_without_waiting_for_eof() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let handle = thread::spawn(move || {
            let (mut sock, _) = listener.accept().unwrap();
            let mut req_buf = [0u8; 512];
            let _ = sock.read(&mut req_buf);
            let body = r#"{"Browser":"Chrome/159.0"}"#;
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
                body.len(),
                body
            );
            sock.write_all(resp.as_bytes()).unwrap();
            // Intentionally hold connection open for 2s like Chrome DevTools HTTP server
            thread::sleep(Duration::from_secs(2));
        });

        let start = std::time::Instant::now();
        let body = http_get_raw(&format!("http://127.0.0.1:{port}/json/version")).unwrap();
        assert!(start.elapsed() < Duration::from_millis(500));
        assert!(body.contains("Chrome/159.0"));
        let _ = handle.join();
    }
}
