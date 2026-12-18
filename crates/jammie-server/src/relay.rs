//! Connection sharing. YouTube asks datacenter addresses (where this server usually runs) to sign
//! in before it serves a video. The Android and desktop apps can lend their own connection: they
//! hold a websocket to `/api/v1/relay`, and yt-dlp's YouTube downloads go through a local proxy
//! that tunnels each connection over it. TLS stays end to end (yt-dlp ↔ YouTube); the device only
//! passes bytes, and only to YouTube's and Google's hosts on port 443.
//!
//! Protocol on the websocket. Text frames are JSON:
//! server → device `{"t":"open","id":1,"host":"www.youtube.com","port":443}`, `{"t":"close","id":1}`;
//! device → server `{"t":"opened","id":1}`, `{"t":"failed","id":1,"error":"…"}`, `{"t":"close","id":1}`.
//! Binary frames are a 4-byte big-endian stream id followed by that stream's bytes.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::response::Response;
use bytes::{BufMut, Bytes, BytesMut};
use futures::{SinkExt, StreamExt};
use once_cell::sync::Lazy;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, oneshot};

use crate::auth::AuthDevice;

/// Hosts a device will connect to for yt-dlp (the apps check the same list).
const ALLOWED: &[&str] = &[
    "youtube.com",
    "youtu.be",
    "youtube-nocookie.com",
    "googlevideo.com",
    "ytimg.com",
    "ggpht.com",
    "google.com",
    "googleapis.com",
    "googleusercontent.com",
    "gstatic.com",
];

pub fn allowed(host: &str, port: u16) -> bool {
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    port == 443 && ALLOWED.iter().any(|d| host == *d || host.ends_with(&format!(".{d}")))
}

struct Stream {
    opened: Option<oneshot::Sender<Result<(), String>>>,
    data: mpsc::UnboundedSender<Option<Bytes>>,
}

struct Conn {
    key: u64,
    device: String,
    out: mpsc::UnboundedSender<Message>,
    streams: Mutex<HashMap<u32, Stream>>,
    next: AtomicU32,
}

#[derive(Default)]
struct Hub {
    conns: Mutex<Vec<Arc<Conn>>>,
    port: Mutex<Option<u16>>,
    keys: AtomicU64,
}

static HUB: Lazy<Hub> = Lazy::new(Hub::default);

impl Hub {
    /// Point yt-dlp at the proxy while any device shares its connection.
    fn refresh_proxy(&self) {
        let any = !self.conns.lock().unwrap().is_empty();
        let port = *self.port.lock().unwrap();
        jammie_sources::ytdlp::set_youtube_proxy(port.filter(|_| any).map(|p| format!("http://127.0.0.1:{p}")));
    }

    /// The device that connected last.
    fn pick(&self) -> Option<Arc<Conn>> {
        self.conns.lock().unwrap().last().cloned()
    }
}

/// Start the local proxy yt-dlp uses (127.0.0.1, a free port).
pub async fn start() {
    let listener = match TcpListener::bind("127.0.0.1:0").await {
        Ok(l) => l,
        Err(e) => {
            tracing::warn!(error = %e, "connection sharing unavailable: no local port");
            return;
        }
    };
    let port = listener.local_addr().map(|a| a.port()).ok();
    *HUB.port.lock().unwrap() = port;
    tracing::debug!(port, "connection sharing proxy listening");
    tokio::spawn(async move {
        loop {
            let Ok((sock, _)) = listener.accept().await else { continue };
            tokio::spawn(async move {
                if let Err(e) = proxy(sock).await {
                    tracing::debug!(error = %e, "relay proxy connection ended");
                }
            });
        }
    });
}

/// One proxied connection: `CONNECT host:port`, then bytes both ways.
async fn proxy(mut sock: TcpStream) -> std::io::Result<()> {
    let mut head = Vec::with_capacity(512);
    let mut buf = [0u8; 1024];
    while !head.windows(4).any(|w| w == b"\r\n\r\n") {
        let n = sock.read(&mut buf).await?;
        if n == 0 || head.len() > 8192 {
            return Ok(());
        }
        head.extend_from_slice(&buf[..n]);
    }
    let line = String::from_utf8_lossy(&head);
    let target = line.lines().next().and_then(|l| l.strip_prefix("CONNECT ")).and_then(|l| l.split_whitespace().next()).map(str::to_string);
    let Some((host, port)) = target.as_deref().and_then(|t| t.rsplit_once(':')).and_then(|(h, p)| Some((h.trim_matches(['[', ']']).to_string(), p.parse::<u16>().ok()?)))
    else {
        sock.write_all(b"HTTP/1.1 405 Method Not Allowed\r\n\r\n").await?;
        return Ok(());
    };
    if allowed(&host, port)
        && let Some(conn) = HUB.pick()
    {
        match open(&conn, &host, port).await {
            Ok((id, rx)) => {
                sock.write_all(b"HTTP/1.1 200 Connection established\r\n\r\n").await?;
                return tunnel(conn, id, rx, sock).await;
            }
            Err(e) => tracing::debug!(%host, device = %conn.device, error = %e, "shared connection refused; going direct"),
        }
    }
    let mut upstream = match tokio::time::timeout(Duration::from_secs(20), TcpStream::connect((host.as_str(), port))).await {
        Ok(Ok(u)) => u,
        _ => {
            sock.write_all(b"HTTP/1.1 502 Bad Gateway\r\n\r\n").await?;
            return Ok(());
        }
    };
    sock.write_all(b"HTTP/1.1 200 Connection established\r\n\r\n").await?;
    tokio::io::copy_bidirectional(&mut sock, &mut upstream).await?;
    Ok(())
}

async fn open(conn: &Arc<Conn>, host: &str, port: u16) -> Result<(u32, mpsc::UnboundedReceiver<Option<Bytes>>), String> {
    let id = conn.next.fetch_add(1, Ordering::Relaxed);
    let (otx, orx) = oneshot::channel();
    let (dtx, drx) = mpsc::unbounded_channel();
    conn.streams.lock().unwrap().insert(id, Stream { opened: Some(otx), data: dtx });
    let msg = json!({"t": "open", "id": id, "host": host, "port": port}).to_string();
    if conn.out.send(Message::Text(msg.into())).is_err() {
        conn.streams.lock().unwrap().remove(&id);
        return Err("device gone".into());
    }
    let res = match tokio::time::timeout(Duration::from_secs(20), orx).await {
        Ok(Ok(r)) => r,
        Ok(Err(_)) => Err("device gone".into()),
        Err(_) => Err("timed out".into()),
    };
    match res {
        Ok(()) => Ok((id, drx)),
        Err(e) => {
            conn.streams.lock().unwrap().remove(&id);
            Err(e)
        }
    }
}

async fn tunnel(conn: Arc<Conn>, id: u32, mut rx: mpsc::UnboundedReceiver<Option<Bytes>>, sock: TcpStream) -> std::io::Result<()> {
    let (mut r, mut w) = sock.into_split();
    let up = {
        let conn = conn.clone();
        async move {
            let mut buf = vec![0u8; 32 * 1024];
            loop {
                let n = r.read(&mut buf).await?;
                if n == 0 {
                    break;
                }
                let mut frame = BytesMut::with_capacity(4 + n);
                frame.put_u32(id);
                frame.extend_from_slice(&buf[..n]);
                if conn.out.send(Message::Binary(frame.freeze())).is_err() {
                    break;
                }
            }
            std::io::Result::Ok(())
        }
    };
    let down = async move {
        while let Some(Some(chunk)) = rx.recv().await {
            w.write_all(&chunk).await?;
        }
        w.shutdown().await
    };
    // Either side ending ends the tunnel.
    let res = tokio::select! { r = up => r, r = down => r };
    if conn.streams.lock().unwrap().remove(&id).is_some() {
        let _ = conn.out.send(Message::Text(json!({"t": "close", "id": id}).to_string().into()));
    }
    res
}

pub async fn handler(dev: AuthDevice, ws: WebSocketUpgrade) -> Response {
    ws.max_message_size(1024 * 1024).on_upgrade(move |socket| run(dev, socket))
}

async fn run(dev: AuthDevice, socket: WebSocket) {
    let (mut tx, mut rx) = socket.split();
    let (out, mut out_rx) = mpsc::unbounded_channel::<Message>();
    let conn = Arc::new(Conn {
        key: HUB.keys.fetch_add(1, Ordering::Relaxed),
        device: dev.name.clone(),
        out,
        streams: Mutex::new(HashMap::new()),
        next: AtomicU32::new(1),
    });
    HUB.conns.lock().unwrap().push(conn.clone());
    HUB.refresh_proxy();
    tracing::info!(device = %dev.name, "sharing its connection for YouTube downloads");

    let writer = tokio::spawn(async move {
        let mut ping = tokio::time::interval(Duration::from_secs(25));
        loop {
            tokio::select! {
                m = out_rx.recv() => {
                    let Some(m) = m else { break };
                    if tx.send(m).await.is_err() { break; }
                }
                _ = ping.tick() => {
                    if tx.send(Message::Ping(Bytes::new())).await.is_err() { break; }
                }
            }
        }
    });

    while let Some(Ok(msg)) = rx.next().await {
        match msg {
            Message::Binary(b) if b.len() >= 4 => {
                let id = u32::from_be_bytes([b[0], b[1], b[2], b[3]]);
                if let Some(s) = conn.streams.lock().unwrap().get(&id) {
                    let _ = s.data.send(Some(b.slice(4..)));
                }
            }
            Message::Text(t) => {
                let Ok(v) = serde_json::from_str::<Value>(t.as_str()) else { continue };
                let id = v["id"].as_u64().unwrap_or(0) as u32;
                let mut streams = conn.streams.lock().unwrap();
                match v["t"].as_str() {
                    Some("opened") => {
                        if let Some(tx) = streams.get_mut(&id).and_then(|s| s.opened.take()) {
                            let _ = tx.send(Ok(()));
                        }
                    }
                    Some("failed") => {
                        if let Some(mut s) = streams.remove(&id)
                            && let Some(tx) = s.opened.take()
                        {
                            let _ = tx.send(Err(v["error"].as_str().unwrap_or("failed").to_string()));
                        }
                    }
                    Some("close") => {
                        if let Some(s) = streams.remove(&id) {
                            let _ = s.data.send(None);
                        }
                    }
                    _ => {}
                }
            }
            Message::Close(_) => break,
            _ => {}
        }
    }

    HUB.conns.lock().unwrap().retain(|c| c.key != conn.key);
    HUB.refresh_proxy();
    for (_, s) in conn.streams.lock().unwrap().drain() {
        let _ = s.data.send(None);
    }
    writer.abort();
    tracing::info!(device = %dev.name, "stopped sharing its connection");
}

#[cfg(test)]
mod tests {
    use super::allowed;

    #[test]
    fn only_youtube_and_google_on_443() {
        assert!(allowed("www.youtube.com", 443));
        assert!(allowed("rr3---sn-4g5e6nsz.googlevideo.com", 443));
        assert!(allowed("youtube.com.", 443));
        assert!(!allowed("www.youtube.com", 80));
        assert!(!allowed("evilyoutube.com", 443));
        assert!(!allowed("example.org", 443));
    }
}
