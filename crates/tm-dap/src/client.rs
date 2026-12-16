//! A DAP connection: sequence numbers, request/response matching with timeouts, events and the adapter's own requests.
use serde_json::{json, Value};
use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::sync::{mpsc, oneshot};

use crate::config::{format_error, truthy};
use crate::framing::{encode_message, MessageReader};

pub type BoxFuture<T> = Pin<Box<dyn Future<Output = T> + Send>>;

pub fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// What the owner of a connection wants to hear about. Callbacks run on the reader task, in arrival order.
pub trait Handler: Send + Sync + 'static {
    fn event(&self, event: &str, body: Value);
    /// A request from the adapter (runInTerminal, startDebugging); Err becomes an unsuccessful response.
    fn reverse(&self, command: String, args: Value) -> BoxFuture<Result<Value, String>>;
    fn protocol_error(&self, message: String);
    /// Called once, whatever the cause: adapter exit, broken pipe, `close()`.
    fn closed(&self, reason: &str);
}

type Pending = oneshot::Sender<Result<Value, String>>;

pub struct Client {
    seq: AtomicU64,
    pending: Mutex<HashMap<u64, Pending>>,
    closed: AtomicBool,
    out: Mutex<Option<mpsc::UnboundedSender<Vec<u8>>>>,
    handler: Mutex<Option<Arc<dyn Handler>>>,
    pub timeout: Duration,
}

fn object_or_empty(v: &Value) -> Value {
    if v.is_object() {
        v.clone()
    } else {
        json!({})
    }
}

impl Client {
    /// Starts the reader and writer tasks (must run inside a tokio runtime).
    pub fn start<R, W>(reader: R, writer: W, timeout: Duration, handler: Arc<dyn Handler>) -> Arc<Client>
    where
        R: AsyncRead + Send + Unpin + 'static,
        W: AsyncWrite + Send + Unpin + 'static,
    {
        let (tx, rx) = mpsc::unbounded_channel();
        let c = Arc::new(Client { seq: AtomicU64::new(1), pending: Mutex::new(HashMap::new()), closed: AtomicBool::new(false), out: Mutex::new(Some(tx)), handler: Mutex::new(Some(handler)), timeout });
        tokio::spawn(read_loop(c.clone(), reader));
        tokio::spawn(write_loop(c.clone(), writer, rx));
        c
    }

    pub fn is_closed(&self) -> bool {
        self.closed.load(Ordering::SeqCst)
    }

    fn write(&self, msg: Value) {
        if let Some(tx) = lock(&self.out).as_ref() {
            let _ = tx.send(encode_message(&msg));
        }
    }

    fn next_seq(&self) -> u64 {
        self.seq.fetch_add(1, Ordering::SeqCst)
    }

    pub async fn request(&self, command: &str, args: Value, timeout: Option<Duration>) -> Result<Value, String> {
        if self.is_closed() {
            return Err(format!("The debug adapter is not running ({command})"));
        }
        let timeout = timeout.unwrap_or(self.timeout);
        let seq = self.next_seq();
        let (tx, rx) = oneshot::channel();
        lock(&self.pending).insert(seq, tx);
        self.write(json!({"seq": seq, "type": "request", "command": command, "arguments": args}));
        match tokio::time::timeout(timeout, rx).await {
            Ok(Ok(result)) => result,
            Ok(Err(_)) => Err("The debug adapter closed the connection".into()),
            Err(_) => {
                lock(&self.pending).remove(&seq);
                Err(format!("Debug request \"{command}\" timed out after {} ms", timeout.as_millis()))
            }
        }
    }

    fn dispatch(self: &Arc<Self>, m: Value) {
        match m["type"].as_str() {
            Some("response") => {
                let Some(tx) = m["request_seq"].as_u64().and_then(|s| lock(&self.pending).remove(&s)) else { return };
                let _ = tx.send(if truthy(&m["success"]) { Ok(object_or_empty(&m["body"])) } else { Err(format_error(&m)) });
            }
            Some("event") if m["event"].is_string() => {
                let handler = lock(&self.handler).clone();
                if let Some(h) = handler {
                    h.event(m["event"].as_str().unwrap_or(""), object_or_empty(&m["body"]));
                }
            }
            Some("request") if m["command"].is_string() => {
                let Some(handler) = lock(&self.handler).clone() else { return };
                let me = self.clone();
                tokio::spawn(async move {
                    let command = m["command"].as_str().unwrap_or("").to_string();
                    let args = if truthy(&m["arguments"]) { m["arguments"].clone() } else { json!({}) };
                    let result = handler.reverse(command.clone(), args).await;
                    let mut res = json!({"seq": me.next_seq(), "type": "response", "request_seq": m["seq"], "command": command});
                    match result {
                        Ok(body) => {
                            res["success"] = json!(true);
                            res["body"] = if body.is_null() { json!({}) } else { body };
                        }
                        Err(message) => {
                            res["success"] = json!(false);
                            res["message"] = json!(message);
                        }
                    }
                    me.write(res);
                });
            }
            _ => {}
        }
    }

    /// Rejects every waiting request, ends the writer (the adapter sees end of input) and tells the handler once.
    pub fn close(&self, reason: &str) {
        if self.closed.swap(true, Ordering::SeqCst) {
            return;
        }
        let pending: Vec<Pending> = lock(&self.pending).drain().map(|(_, p)| p).collect();
        for p in pending {
            let _ = p.send(Err(reason.to_string()));
        }
        lock(&self.out).take();
        let handler = lock(&self.handler).take();
        if let Some(h) = handler {
            h.closed(reason);
        }
    }
}

async fn read_loop<R: AsyncRead + Unpin>(client: Arc<Client>, mut reader: R) {
    let mut framer = MessageReader::new();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        match reader.read(&mut buf).await {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                let pushed = framer.push(&buf[..n]);
                let handler = lock(&client.handler).clone();
                if let Some(h) = handler {
                    for e in pushed.errors {
                        h.protocol_error(e);
                    }
                }
                for m in pushed.messages {
                    client.dispatch(m);
                }
            }
        }
    }
    client.close("The debug adapter closed the connection");
}

async fn write_loop<W: AsyncWrite + Unpin>(client: Arc<Client>, mut writer: W, mut rx: mpsc::UnboundedReceiver<Vec<u8>>) {
    while let Some(bytes) = rx.recv().await {
        if writer.write_all(&bytes).await.is_err() || writer.flush().await.is_err() {
            client.close("Lost the connection to the debug adapter");
            return;
        }
    }
    let _ = writer.shutdown().await;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::framing::Pushed;
    use tokio::io::duplex;

    #[derive(Default)]
    struct Recorder {
        events: Mutex<Vec<(String, Value)>>,
        errors: Mutex<Vec<String>>,
        closed: Mutex<Vec<String>>,
    }

    impl Handler for Recorder {
        fn event(&self, event: &str, body: Value) {
            lock(&self.events).push((event.into(), body));
        }
        fn reverse(&self, command: String, _args: Value) -> BoxFuture<Result<Value, String>> {
            Box::pin(async move {
                match command.as_str() {
                    "ok" => Ok(Value::Null),
                    "runInTerminal" => Ok(json!({"processId": 5})),
                    other => Err(format!("Unsupported request \"{other}\"")),
                }
            })
        }
        fn protocol_error(&self, message: String) {
            lock(&self.errors).push(message);
        }
        fn closed(&self, reason: &str) {
            lock(&self.closed).push(reason.into());
        }
    }

    /// The adapter's end of the pipe.
    struct Peer {
        to_client: tokio::io::DuplexStream,
        from_client: tokio::io::DuplexStream,
        reader: MessageReader,
        got: Vec<Value>,
    }

    impl Peer {
        async fn send(&mut self, m: Value) {
            self.to_client.write_all(&encode_message(&m)).await.unwrap();
        }
        async fn recv(&mut self, n: usize) {
            let mut buf = [0u8; 4096];
            while self.got.len() < n {
                let k = self.from_client.read(&mut buf).await.unwrap();
                let Pushed { messages, .. } = self.reader.push(&buf[..k]);
                self.got.extend(messages);
            }
        }
    }

    fn pair(timeout_ms: u64) -> (Arc<Client>, Arc<Recorder>, Peer) {
        let (to_client, client_in) = duplex(1 << 16);
        let (client_out, from_client) = duplex(1 << 16);
        let rec = Arc::new(Recorder::default());
        let c = Client::start(client_in, client_out, Duration::from_millis(timeout_ms), rec.clone());
        (c, rec, Peer { to_client, from_client, reader: MessageReader::new(), got: vec![] })
    }

    #[tokio::test]
    async fn requests_get_matched_responses_errors_and_events() {
        let (c, rec, mut peer) = pair(300);
        let (c1, c2) = (c.clone(), c.clone());
        let p1 = tokio::spawn(async move { c1.request("threads", json!({}), None).await });
        peer.recv(1).await;
        let p2 = tokio::spawn(async move { c2.request("next", json!({"threadId": 1}), None).await });
        peer.recv(2).await;
        assert_eq!(peer.got.iter().map(|m| (m["seq"].as_u64().unwrap(), m["command"].as_str().unwrap())).collect::<Vec<_>>(), [(1, "threads"), (2, "next")]);
        peer.send(json!({"seq": 1, "type": "response", "request_seq": 1, "command": "threads", "success": true, "body": {"threads": []}})).await;
        peer.send(json!({"seq": 2, "type": "response", "request_seq": 2, "command": "next", "success": false, "message": "notStopped"})).await;
        peer.send(json!({"seq": 3, "type": "response", "request_seq": 99, "success": true})).await;
        assert_eq!(p1.await.unwrap().unwrap(), json!({"threads": []}));
        assert_eq!(p2.await.unwrap().unwrap_err(), "notStopped");
        let c3 = c.clone();
        let p3 = tokio::spawn(async move { c3.request("scopes", json!({}), None).await });
        peer.recv(3).await;
        peer.send(json!({"seq": 30, "type": "response", "request_seq": 3, "success": true, "body": "odd"})).await;
        peer.send(json!({"seq": 31, "type": "event", "body": {}})).await;
        peer.send(json!({"seq": 4, "type": "event", "event": "stopped"})).await;
        peer.send(json!({"seq": 5, "type": "mystery"})).await;
        assert_eq!(p3.await.unwrap().unwrap(), json!({}));
        for _ in 0..50 {
            if !lock(&rec.events).is_empty() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert_eq!(*lock(&rec.events), [("stopped".to_string(), json!({}))]);
    }

    #[tokio::test]
    async fn reverse_requests_are_answered_with_the_handlers_result() {
        let (_c, _rec, mut peer) = pair(300);
        peer.send(json!({"seq": 5, "type": "request", "command": "weird", "arguments": {}})).await;
        peer.send(json!({"seq": 6, "type": "request", "command": "runInTerminal"})).await;
        peer.send(json!({"seq": 7, "type": "request", "command": "ok"})).await;
        peer.recv(3).await;
        let mut r: Vec<(u64, bool, Value)> = peer.got.iter().map(|m| (m["request_seq"].as_u64().unwrap(), m["success"].as_bool().unwrap(), if m["success"] == true { m["body"].clone() } else { m["message"].clone() })).collect();
        r.sort_by_key(|x| x.0);
        assert_eq!(r, [(5, false, json!("Unsupported request \"weird\"")), (6, true, json!({"processId": 5})), (7, true, json!({}))]);
        assert!(peer.got.iter().all(|m| m["type"] == "response"));
    }

    #[tokio::test]
    async fn timeouts_protocol_errors_and_close() {
        let (c, rec, mut peer) = pair(100);
        assert!(c.request("source", json!({}), None).await.unwrap_err().contains("timed out after 100 ms"));
        assert!(c.request("source", json!({}), Some(Duration::from_millis(30))).await.unwrap_err().contains("timed out after 30 ms"));
        peer.to_client.write_all(b"Bad: 1\r\n\r\n").await.unwrap();
        for _ in 0..50 {
            if !lock(&rec.errors).is_empty() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert_eq!(lock(&rec.errors).len(), 1);
        let c2 = c.clone();
        let pending = tokio::spawn(async move { c2.request("scopes", json!({}), Some(Duration::from_secs(5))).await });
        peer.recv(3).await;
        drop(peer.to_client);
        assert!(pending.await.unwrap().unwrap_err().contains("closed the connection"));
        assert!(c.is_closed());
        assert!(c.request("threads", json!({}), None).await.unwrap_err().contains("not running"));
        c.close("again");
        assert_eq!(lock(&rec.closed).len(), 1);
        assert!(lock(&rec.closed)[0].contains("closed the connection"));
    }

    #[tokio::test]
    async fn a_broken_pipe_closes_the_client_and_close_ends_the_adapters_input() {
        let (to_client, client_in) = duplex(1024);
        let (client_out, from_client) = duplex(1024);
        let rec = Arc::new(Recorder::default());
        let c = Client::start(client_in, client_out, Duration::from_millis(200), rec.clone());
        drop(from_client);
        let _ = c.request("threads", json!({}), None).await;
        for _ in 0..50 {
            if c.is_closed() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(c.is_closed());
        assert!(lock(&rec.closed)[0].contains("Lost the connection"));
        drop(to_client);

        let (_to, client_in) = duplex(1024);
        let (client_out, mut from_client) = duplex(1024);
        let c = Client::start(client_in, client_out, Duration::from_millis(200), Arc::new(Recorder::default()));
        c.close("Debugging stopped");
        let mut rest = vec![];
        from_client.read_to_end(&mut rest).await.unwrap();
        assert!(rest.is_empty());
    }
}
