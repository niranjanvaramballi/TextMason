//! Interactive shells shown in the terminal panel: an SSH session channel with a pty, or a local pseudo-terminal
//! running `docker|podman exec`. Both stream `remote:data {id, data}` and end with `remote:exit {id, code, signal}`,
//! with the same flow control as the local terminal: reading pauses while the UI has too much unacknowledged output.
use portable_pty::{ChildKiller, MasterPty, PtySize};
use russh::client::Msg as SshMsg;
use russh::ChannelWriteHalf;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::Write;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::Duration;
use tm_core::{ok, Host, Res};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};
use tokio::time::Instant;

const HIGH_WATER: u64 = 256 * 1024;
const LOW_WATER: u64 = 32 * 1024;
const BATCH: Duration = Duration::from_millis(8);
const MAX_BATCH: usize = 64 * 1024;
const MAX_WRITE: usize = 1024 * 1024;

pub enum Io {
    /// `stop` ends the reader even when the server never confirms the channel close.
    Ssh { writer: tokio::sync::Mutex<ChannelWriteHalf<SshMsg>>, stop: Arc<tokio::sync::Notify> },
    Pty { master: Mutex<Box<dyn MasterPty + Send>>, writer: Arc<Mutex<Box<dyn Write + Send>>>, killer: Mutex<Box<dyn ChildKiller + Send + Sync>> },
}

pub struct Shell {
    io: Io,
    pub flow: Arc<Flow>,
    /// The connection an SSH shell belongs to, so disconnecting closes its shells.
    conn: Option<u64>,
}

pub enum Msg {
    Data(String),
    Eof,
    Exit(Option<i64>, Option<String>),
}

/// Output the UI has not acknowledged yet, counted in UTF-16 units like JavaScript string lengths.
#[derive(Default)]
pub struct Flow {
    unacked: Mutex<u64>,
    cv: Condvar,
    notify: tokio::sync::Notify,
    closed: AtomicBool,
}

impl Flow {
    fn paused(&self) -> bool {
        !self.closed.load(Ordering::Relaxed) && *lock(&self.unacked) > HIGH_WATER
    }
    pub fn sent(&self, n: u64) {
        *lock(&self.unacked) += n;
    }
    pub fn ack(&self, n: u64) {
        {
            let mut u = lock(&self.unacked);
            *u = u.saturating_sub(n);
            if *u > LOW_WATER {
                return;
            }
        }
        self.cv.notify_all();
        self.notify.notify_waiters();
    }
    pub fn close(&self) {
        self.closed.store(true, Ordering::Relaxed);
        self.cv.notify_all();
        self.notify.notify_waiters();
    }
    /// For the pty reader thread.
    pub fn wait_blocking(&self) {
        let mut u = lock(&self.unacked);
        while !self.closed.load(Ordering::Relaxed) && *u > HIGH_WATER {
            u = self.cv.wait(u).unwrap_or_else(|e| e.into_inner());
        }
    }
    pub async fn wait(&self) {
        loop {
            let n = self.notify.notified();
            tokio::pin!(n);
            n.as_mut().enable();
            if !self.paused() {
                return;
            }
            n.await;
        }
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn shells() -> &'static Mutex<HashMap<u64, Arc<Shell>>> {
    static S: OnceLock<Mutex<HashMap<u64, Arc<Shell>>>> = OnceLock::new();
    S.get_or_init(Default::default)
}

static SEQ: AtomicU64 = AtomicU64::new(0);

pub fn register(io: Io, conn: Option<u64>) -> (u64, Arc<Flow>) {
    let flow = Arc::new(Flow::default());
    let id = SEQ.fetch_add(1, Ordering::Relaxed) + 1;
    lock(shells()).insert(id, Arc::new(Shell { io, flow: flow.clone(), conn }));
    (id, flow)
}

fn get(id: &Value) -> Option<Arc<Shell>> {
    lock(shells()).get(&id.as_u64()?).cloned()
}

/// Decode a byte stream chunk by chunk; a UTF-8 sequence cut at the chunk end waits in `carry` for the rest.
pub fn decode(carry: &mut Vec<u8>, chunk: &[u8]) -> String {
    carry.extend_from_slice(chunk);
    let mut keep = 0;
    for back in 1..=carry.len().min(3) {
        let b = carry[carry.len() - back];
        if b & 0xC0 == 0x80 {
            continue;
        }
        let need = match b {
            0xC0..=0xDF => 2,
            0xE0..=0xEF => 3,
            0xF0..=0xF7 => 4,
            _ => 1,
        };
        if back < need {
            keep = back;
        }
        break;
    }
    let split = carry.len() - keep;
    let out = String::from_utf8_lossy(&carry[..split]).into_owned();
    carry.drain(..split);
    out
}

pub fn send_text(tx: &UnboundedSender<Msg>, flow: &Flow, text: String) -> bool {
    if text.is_empty() {
        return true;
    }
    flow.sent(text.encode_utf16().count() as u64);
    tx.send(Msg::Data(text)).is_ok()
}

/// Batches output into `remote:data` events and sends `remote:exit` once the shell has ended and its output drained.
/// A program left running in the background that keeps the pty open cannot hold the exit event back for long.
pub async fn pump<H: Host>(host: H, id: u64, mut rx: UnboundedReceiver<Msg>) {
    const DRAIN: Duration = Duration::from_millis(300);
    let mut buf = String::new();
    let (mut flush_at, mut drain_until, mut eof): (Option<Instant>, Option<Instant>, bool) = (None, None, false);
    let mut exit: Option<(Option<i64>, Option<String>)> = None;
    let flush = |buf: &mut String| {
        if !buf.is_empty() {
            host.emit("remote:data", json!({"id": id, "data": std::mem::take(buf)}));
        }
    };
    loop {
        if exit.is_some() && (eof || drain_until.is_some_and(|d| Instant::now() >= d)) {
            break;
        }
        let wake = [flush_at, drain_until].into_iter().flatten().min();
        let msg = match wake {
            Some(at) => tokio::select! { m = rx.recv() => Some(m), _ = tokio::time::sleep_until(at) => None },
            None => Some(rx.recv().await),
        };
        match msg {
            None => {
                if flush_at.is_some_and(|f| Instant::now() >= f) {
                    flush(&mut buf);
                    flush_at = None;
                }
            }
            Some(Some(Msg::Data(d))) => {
                buf.push_str(&d);
                if buf.len() >= MAX_BATCH {
                    flush(&mut buf);
                    flush_at = None;
                } else if flush_at.is_none() {
                    flush_at = Some(Instant::now() + BATCH);
                }
            }
            Some(Some(Msg::Eof)) => eof = true,
            Some(None) => {
                eof = true;
                exit.get_or_insert((None, None));
            }
            Some(Some(Msg::Exit(code, signal))) => {
                exit = Some((code, signal));
                drain_until = Some(Instant::now() + DRAIN);
            }
        }
    }
    flush(&mut buf);
    if let Some(s) = lock(shells()).remove(&id) {
        s.flow.close();
    }
    let (code, signal) = exit.unwrap_or((None, None));
    host.emit("remote:exit", json!({"id": id, "code": code, "signal": signal}));
}

pub async fn write(id: &Value, data: &Value) -> Res {
    let data = data.as_str().filter(|d| d.len() <= MAX_WRITE).ok_or("data must be a string up to 1 MB")?.to_string();
    let Some(s) = get(id) else { return ok(false) };
    let done = match &s.io {
        Io::Ssh { writer, .. } => writer.lock().await.data_bytes(data.into_bytes()).await.is_ok(),
        Io::Pty { writer, .. } => {
            let w = writer.clone();
            matches!(
                tokio::task::spawn_blocking(move || {
                    let mut w = lock(&w);
                    w.write_all(data.as_bytes()).and_then(|_| w.flush())
                })
                .await,
                Ok(Ok(()))
            )
        }
    };
    ok(done)
}

pub fn dimension(v: &Value, what: &str) -> Result<u16, String> {
    v.as_u64().filter(|n| (1..=1000).contains(n)).map(|n| n as u16).ok_or_else(|| format!("{what} must be a whole number from 1 to 1000"))
}

pub async fn resize(id: &Value, cols: &Value, rows: &Value) -> Res {
    let (c, r) = (dimension(cols, "cols")?, dimension(rows, "rows")?);
    let Some(s) = get(id) else { return ok(false) };
    let done = match &s.io {
        Io::Ssh { writer, .. } => writer.lock().await.window_change(c as u32, r as u32, 0, 0).await.is_ok(),
        Io::Pty { master, .. } => lock(master).resize(PtySize { rows: r, cols: c, pixel_width: 0, pixel_height: 0 }).is_ok(),
    };
    ok(done)
}

pub fn ack(id: &Value, chars: &Value) -> Res {
    let n = chars.as_u64().ok_or("chars must be a non-negative number")?;
    let Some(s) = get(id) else { return ok(false) };
    s.flow.ack(n);
    ok(true)
}

async fn end(s: &Shell) {
    match &s.io {
        Io::Ssh { writer, stop } => {
            let w = writer.lock().await;
            let _ = w.eof().await;
            let _ = w.close().await;
            stop.notify_one();
        }
        Io::Pty { killer, .. } => {
            let _ = lock(killer).kill();
        }
    }
}

pub async fn kill(id: &Value) -> Res {
    let Some(s) = get(id) else { return ok(false) };
    end(&s).await;
    ok(true)
}

pub async fn kill_for_conn(conn: u64) {
    let mine: Vec<Arc<Shell>> = lock(shells()).values().filter(|s| s.conn == Some(conn)).cloned().collect();
    for s in mine {
        end(&s).await;
    }
}

/// Container shells are local processes and must not outlive the app; SSH shells end with their connection.
pub fn kill_all() {
    for s in lock(shells()).values() {
        if let Io::Pty { killer, .. } = &s.io {
            let _ = lock(killer).kill();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decode_keeps_split_sequences() {
        let mut c = vec![];
        let euro = "€".as_bytes();
        assert_eq!(decode(&mut c, &[b'a', euro[0]]), "a");
        assert_eq!(decode(&mut c, &euro[1..2]), "");
        assert_eq!(decode(&mut c, &[euro[2], b'b']), "€b");
        assert!(c.is_empty());
        assert_eq!(decode(&mut c, &[0xFF, b'x']), "\u{FFFD}x");
        let crab = "🦀".as_bytes();
        assert_eq!(decode(&mut c, &crab[..3]), "");
        assert_eq!(decode(&mut c, &crab[3..]), "🦀");
        assert_eq!(decode(&mut c, &[0xC3]), "");
        assert_eq!(decode(&mut c, &[0xA9]), "é");
    }

    #[test]
    fn flow_pauses_above_high_water_and_resumes_below_low_water() {
        let f = Arc::new(Flow::default());
        assert!(!f.paused());
        f.sent(HIGH_WATER + 1000);
        assert!(f.paused());
        f.ack(100);
        assert!(f.paused());
        let f2 = f.clone();
        let t = std::thread::spawn(move || f2.wait_blocking());
        f.ack(HIGH_WATER);
        t.join().unwrap();
        assert!(!f.paused());
        f.sent(HIGH_WATER * 2);
        f.close();
        assert!(!f.paused());
        f.wait_blocking();
    }

    #[tokio::test]
    async fn async_wait_resumes_on_ack() {
        let f = Arc::new(Flow::default());
        f.sent(HIGH_WATER + 1);
        let f2 = f.clone();
        let t = tokio::spawn(async move { f2.wait().await });
        tokio::time::sleep(Duration::from_millis(20)).await;
        assert!(!t.is_finished());
        f.ack(HIGH_WATER);
        tokio::time::timeout(Duration::from_secs(5), t).await.unwrap().unwrap();
    }

    #[test]
    fn dimensions_are_validated() {
        assert_eq!(dimension(&json!(80), "cols").unwrap(), 80);
        assert!(dimension(&json!(0), "cols").is_err());
        assert!(dimension(&json!(1001), "rows").unwrap_err().contains("rows"));
        assert!(dimension(&json!("80"), "cols").is_err());
    }

    #[tokio::test]
    async fn unknown_ids_answer_false() {
        let none = json!(999_999);
        assert_eq!(write(&none, &json!("x")).await.unwrap(), json!(false));
        assert!(write(&none, &json!(5)).await.is_err());
        assert_eq!(resize(&none, &json!(80), &json!(24)).await.unwrap(), json!(false));
        assert_eq!(ack(&none, &json!(5)).unwrap(), json!(false));
        assert!(ack(&none, &json!(-1)).is_err());
        assert_eq!(kill(&none).await.unwrap(), json!(false));
    }
}
