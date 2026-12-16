//! The Chrome DevTools Protocol over the pipe Chrome was started with
//! (`--remote-debugging-pipe`): messages are JSON, each ended by a NUL byte. Chrome reads fd 3
//! and writes fd 4 of its own process; Workbench holds the other ends, so no other program can
//! talk to this browser (a debugging port on loopback would let any local process drive it,
//! with the sign-ins it holds).
//!
//! One connection serves the browser and every page: commands to a page carry the `sessionId`
//! `Target.attachToTarget {flatten: true}` gave it, and its events come back with the same id.
//! Events are routed to the receiver registered for their session (`subscribe`); events with no
//! session go to the browser's receiver.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use parking_lot::Mutex;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::sync::{mpsc, oneshot, watch};

/// How long a command may take before the caller gives up on it.
pub const CALL_TIMEOUT: Duration = Duration::from_secs(30);
/// The largest message read from Chrome (a full-page screenshot is the biggest).
const MAX_MESSAGE: usize = 96 * 1024 * 1024;

/// An event: `method`, `params`, and the page session it belongs to.
#[derive(Debug, Clone)]
pub struct Event {
    pub method: String,
    pub params: Value,
    pub session: Option<String>,
}

type Pending = Mutex<HashMap<u64, oneshot::Sender<Result<Value, String>>>>;

pub struct Cdp {
    out: mpsc::UnboundedSender<Vec<u8>>,
    next: AtomicU64,
    pending: Arc<Pending>,
    sessions: Arc<Mutex<HashMap<String, mpsc::UnboundedSender<Event>>>>,
    closed: watch::Receiver<bool>,
}

impl Cdp {
    /// Start reading and writing; browser-level events go to the returned receiver. The
    /// connection closes when either side of the pipe does (Chrome exited).
    pub fn start<R, W>(read: R, write: W) -> (Arc<Cdp>, mpsc::UnboundedReceiver<Event>)
    where
        R: AsyncRead + Unpin + Send + 'static,
        W: AsyncWrite + Unpin + Send + 'static,
    {
        let (out_tx, mut out_rx) = mpsc::unbounded_channel::<Vec<u8>>();
        let (browser_tx, browser_rx) = mpsc::unbounded_channel();
        let (closed_tx, closed_rx) = watch::channel(false);
        let closed_tx = Arc::new(closed_tx);
        let pending: Arc<Pending> = Arc::default();
        let sessions: Arc<Mutex<HashMap<String, mpsc::UnboundedSender<Event>>>> = Arc::default();

        let mut write = write;
        let closed_w = closed_tx.clone();
        tokio::spawn(async move {
            while let Some(mut msg) = out_rx.recv().await {
                msg.push(0);
                if write.write_all(&msg).await.is_err() || write.flush().await.is_err() {
                    break;
                }
            }
            let _ = closed_w.send(true);
        });

        let (p, s) = (pending.clone(), sessions.clone());
        tokio::spawn(async move {
            let mut reader = BufReader::with_capacity(256 * 1024, read);
            let mut buf = Vec::new();
            loop {
                buf.clear();
                match read_message(&mut reader, &mut buf).await {
                    Ok(true) => {}
                    Ok(false) | Err(_) => break,
                }
                let Ok(msg) = serde_json::from_slice::<Value>(&buf) else { continue };
                dispatch(msg, &p, &s, &browser_tx);
            }
            let _ = closed_tx.send(true);
            // Wake every caller still waiting.
            for (_, tx) in p.lock().drain() {
                let _ = tx.send(Err("the browser closed".into()));
            }
            s.lock().clear();
        });

        let cdp = Arc::new(Cdp { out: out_tx, next: AtomicU64::new(1), pending, sessions, closed: closed_rx });
        (cdp, browser_rx)
    }

    /// Send a command and wait for its result (`CALL_TIMEOUT`).
    pub async fn call(&self, method: &str, params: Value, session: Option<&str>) -> Result<Value, String> {
        self.call_timeout(method, params, session, CALL_TIMEOUT).await
    }

    pub async fn call_timeout(&self, method: &str, params: Value, session: Option<&str>, timeout: Duration) -> Result<Value, String> {
        if self.is_closed() {
            return Err("the browser closed".into());
        }
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let mut msg = json!({ "id": id, "method": method, "params": params });
        if let Some(s) = session {
            msg["sessionId"] = json!(s);
        }
        let (tx, rx) = oneshot::channel();
        self.pending.lock().insert(id, tx);
        if self.out.send(serde_json::to_vec(&msg).unwrap_or_default()).is_err() {
            self.pending.lock().remove(&id);
            return Err("the browser closed".into());
        }
        match tokio::time::timeout(timeout, rx).await {
            Ok(Ok(r)) => r,
            Ok(Err(_)) => Err("the browser closed".into()),
            Err(_) => {
                self.pending.lock().remove(&id);
                Err(format!("{method} timed out"))
            }
        }
    }

    /// Send a command without waiting for its answer (a screencast frame's acknowledgement).
    pub fn send(&self, method: &str, params: Value, session: Option<&str>) {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let mut msg = json!({ "id": id, "method": method, "params": params });
        if let Some(s) = session {
            msg["sessionId"] = json!(s);
        }
        let _ = self.out.send(serde_json::to_vec(&msg).unwrap_or_default());
    }

    /// Receive the events of a page session from now on.
    pub fn subscribe(&self, session: &str) -> mpsc::UnboundedReceiver<Event> {
        let (tx, rx) = mpsc::unbounded_channel();
        self.sessions.lock().insert(session.to_string(), tx);
        rx
    }

    pub fn unsubscribe(&self, session: &str) {
        self.sessions.lock().remove(session);
    }

    pub fn is_closed(&self) -> bool {
        *self.closed.borrow()
    }

    /// Completes once the connection is closed.
    pub async fn closed(&self) {
        let mut rx = self.closed.clone();
        let _ = rx.wait_for(|c| *c).await;
    }
}

/// Read one NUL-ended message into `buf`. `Ok(false)` at the end of the pipe.
async fn read_message<R: AsyncRead + Unpin>(reader: &mut BufReader<R>, buf: &mut Vec<u8>) -> std::io::Result<bool> {
    loop {
        let available = reader.fill_buf().await?;
        if available.is_empty() {
            return Ok(false);
        }
        match available.iter().position(|b| *b == 0) {
            Some(i) => {
                buf.extend_from_slice(&available[..i]);
                reader.consume(i + 1);
                return Ok(true);
            }
            None => {
                let n = available.len();
                buf.extend_from_slice(available);
                reader.consume(n);
                if buf.len() > MAX_MESSAGE {
                    return Err(std::io::Error::other("message too large"));
                }
            }
        }
    }
}

fn dispatch(
    msg: Value,
    pending: &Pending,
    sessions: &Mutex<HashMap<String, mpsc::UnboundedSender<Event>>>,
    browser: &mpsc::UnboundedSender<Event>,
) {
    if let Some(id) = msg.get("id").and_then(Value::as_u64) {
        if let Some(tx) = pending.lock().remove(&id) {
            let r = match msg.get("error") {
                Some(e) => Err(e.get("message").and_then(Value::as_str).unwrap_or("error").to_string()),
                None => Ok(msg.get("result").cloned().unwrap_or(Value::Null)),
            };
            let _ = tx.send(r);
        }
        return;
    }
    let Some(method) = msg.get("method").and_then(Value::as_str) else { return };
    let session = msg.get("sessionId").and_then(Value::as_str).map(str::to_string);
    let ev = Event { method: method.to_string(), params: msg.get("params").cloned().unwrap_or(Value::Null), session };
    match &ev.session {
        Some(s) => {
            let tx = sessions.lock().get(s).cloned();
            if let Some(tx) = tx {
                let _ = tx.send(ev);
            }
        }
        None => {
            let _ = browser.send(ev);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Commands get their answers by id, events go to their session or to the browser, and
    /// callers waiting when the pipe closes are woken.
    #[tokio::test]
    async fn messages_are_routed_by_id_and_session() {
        let (ours, theirs) = tokio::io::duplex(1 << 16);
        let (read, write) = tokio::io::split(ours);
        let (cdp, mut browser) = Cdp::start(read, write);
        let (mut their_read, mut their_write) = tokio::io::split(theirs);
        let mut page = cdp.subscribe("S1");

        let c = cdp.clone();
        let call = tokio::spawn(async move { c.call("Page.navigate", json!({"url": "https://example.com/"}), Some("S1")).await });
        let mut reader = BufReader::new(&mut their_read);
        let mut buf = Vec::new();
        assert!(read_message(&mut reader, &mut buf).await.unwrap());
        let sent: Value = serde_json::from_slice(&buf).unwrap();
        assert_eq!((sent["method"].as_str(), sent["sessionId"].as_str()), (Some("Page.navigate"), Some("S1")));

        let reply = |v: Value| {
            let mut b = serde_json::to_vec(&v).unwrap();
            b.push(0);
            b
        };
        their_write.write_all(&reply(json!({"method": "Page.loadEventFired", "params": {"timestamp": 1}, "sessionId": "S1"}))).await.unwrap();
        their_write.write_all(&reply(json!({"method": "Target.targetCreated", "params": {"targetInfo": {}}}))).await.unwrap();
        their_write.write_all(&reply(json!({"id": sent["id"], "result": {"frameId": "F"}}))).await.unwrap();
        assert_eq!(call.await.unwrap().unwrap()["frameId"], "F");
        assert_eq!(page.recv().await.unwrap().method, "Page.loadEventFired");
        assert_eq!(browser.recv().await.unwrap().method, "Target.targetCreated");

        let c = cdp.clone();
        let call = tokio::spawn(async move { c.call("Browser.getVersion", json!({}), None).await });
        buf.clear();
        assert!(read_message(&mut reader, &mut buf).await.unwrap());
        let sent: Value = serde_json::from_slice(&buf).unwrap();
        their_write.write_all(&reply(json!({"id": sent["id"], "error": {"code": -32000, "message": "nope"}}))).await.unwrap();
        assert_eq!(call.await.unwrap().unwrap_err(), "nope");

        let c = cdp.clone();
        let call = tokio::spawn(async move { c.call("Browser.getVersion", json!({}), None).await });
        buf.clear();
        assert!(read_message(&mut reader, &mut buf).await.unwrap());
        drop(their_write);
        drop(reader);
        drop(their_read);
        assert!(call.await.unwrap().is_err());
        cdp.closed().await;
        assert!(cdp.is_closed());
    }
}
