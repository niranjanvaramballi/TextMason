//! Large File Viewer (port of the large* functions in src/indexer/engine.mjs): the file is never loaded whole. A line
//! index with one checkpoint per 1024 lines is built in the background; windows of lines are read from the nearest
//! checkpoint, or from an estimated offset while the index is still being built.
use crate::enc::{decode_line, detect};
use crate::io::read_at;
use crate::matcher::{utf16_slice, Matcher};
use crate::search::{clear_cancel, is_cancelled};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::fs::File;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use tm_core::Host;

pub const LINES_PER_CHECKPOINT: u64 = 1024;
const INDEX_CHUNK: usize = 4 * 1024 * 1024;

struct Progress {
    /// Byte offset of every 1024th line start; entry 0 is the start of the file.
    checkpoints: Vec<u64>,
    lines: u64,
    indexed: bool,
}

pub struct Doc {
    file: File,
    size: u64,
    enc: String,
    avg_line: f64,
    closed: AtomicBool,
    progress: Mutex<Progress>,
}

fn docs() -> &'static Mutex<HashMap<u64, Arc<Doc>>> {
    static D: OnceLock<Mutex<HashMap<u64, Arc<Doc>>>> = OnceLock::new();
    D.get_or_init(Default::default)
}

fn get(id: u64) -> Option<Arc<Doc>> {
    docs().lock().ok()?.get(&id).cloned()
}

fn read_chunk(f: &File, buf: &mut [u8], pos: u64) -> usize {
    read_at(f, buf, pos).unwrap_or(0)
}

/// Opens the file and returns the `opened` message; indexing continues in `index_in_background`.
pub fn open(id: u64, path: &str) -> Result<(Value, Arc<Doc>), String> {
    let file = File::open(path).map_err(|e| e.to_string())?;
    let size = file.metadata().map_err(|e| e.to_string())?.len();
    let mut sample = vec![0u8; size.min(65536) as usize];
    let got = read_chunk(&file, &mut sample, 0);
    sample.truncate(got);
    let mut enc = detect(&sample, "latin1", true);
    if enc == "utf8bom" {
        enc = "utf8".into();
    }
    let nl = sample.iter().filter(|&&b| b == b'\n').count();
    let avg_line = if nl > 0 { sample.len() as f64 / nl as f64 } else if sample.is_empty() { 80.0 } else { sample.len() as f64 };
    let doc = Arc::new(Doc { file, size, enc: enc.clone(), avg_line, closed: AtomicBool::new(false), progress: Mutex::new(Progress { checkpoints: vec![0], lines: 0, indexed: false }) });
    if let Ok(mut d) = docs().lock() {
        d.insert(id, doc.clone());
    }
    let opened = json!({ "id": id, "type": "opened", "size": size, "encoding": enc, "estimatedLines": ((size as f64 / avg_line).round() as u64).max(1) });
    Ok((opened, doc))
}

/// Blocking: scan the whole file once for line starts, reporting progress about every 200 ms.
pub fn index_in_background<H: Host>(host: &H, id: u64, doc: &Doc) {
    let mut buf = vec![0u8; INDEX_CHUNK];
    let (mut pos, mut line) = (0u64, 0u64);
    let mut last_report = Instant::now() - Duration::from_secs(1);
    while pos < doc.size {
        if doc.closed.load(Ordering::SeqCst) {
            return;
        }
        let n = read_chunk(&doc.file, &mut buf, pos);
        if n == 0 {
            break;
        }
        {
            let mut p = doc.progress.lock().unwrap_or_else(|e| e.into_inner());
            for (i, &b) in buf[..n].iter().enumerate() {
                if b == b'\n' {
                    line += 1;
                    if line % LINES_PER_CHECKPOINT == 0 {
                        p.checkpoints.push(pos + i as u64 + 1);
                    }
                }
            }
        }
        pos += n as u64;
        if last_report.elapsed() > Duration::from_millis(200) {
            last_report = Instant::now();
            host.emit("large:event", json!({ "id": id, "type": "progress", "bytes": pos, "size": doc.size, "lines": line }));
        }
    }
    if let Ok(mut p) = doc.progress.lock() {
        p.lines = line + 1;
        p.indexed = true;
    }
    host.emit("large:event", json!({ "id": id, "type": "indexed", "lines": line + 1 }));
}

/// Read up to `count` lines starting at byte `start`, discarding the first `skip` of them. Lines longer than 1 MB are
/// cut to their first 4 KB and marked as truncated (BUG-009: the rest of such a line is discarded, not re-emitted).
pub fn read_lines_from(doc: &Doc, start: u64, mut skip: u64, count: usize) -> Vec<String> {
    const CH: usize = 1024 * 1024;
    let mut out: Vec<String> = Vec::new();
    let mut buf = vec![0u8; CH];
    let (mut pos, mut carry, mut discarding) = (start, Vec::<u8>::new(), false);
    let emit = |bytes: &[u8], truncated: bool, out: &mut Vec<String>, skip: &mut u64| {
        if *skip > 0 {
            *skip -= 1;
        } else {
            let mut s = decode_line(bytes, &doc.enc);
            if truncated {
                s.push_str(" …[line truncated]");
            }
            out.push(s);
        }
    };
    while out.len() < count && pos < doc.size {
        let n = read_chunk(&doc.file, &mut buf, pos);
        if n == 0 {
            break;
        }
        pos += n as u64;
        let mut data = std::mem::take(&mut carry);
        data.extend_from_slice(&buf[..n]);
        let mut s = 0;
        let mut i = 0;
        while i < data.len() && out.len() < count {
            if data[i] == b'\n' {
                if discarding {
                    discarding = false;
                } else {
                    emit(&data[s..i], false, &mut out, &mut skip);
                }
                s = i + 1;
            }
            i += 1;
        }
        carry = if discarding { Vec::new() } else { data[s..].to_vec() };
        if carry.len() > CH {
            emit(&carry[..4096], true, &mut out, &mut skip);
            carry = Vec::new();
            discarding = true;
        }
    }
    if out.len() < count && !carry.is_empty() && pos >= doc.size && !discarding {
        emit(&carry, false, &mut out, &mut skip);
    }
    out
}

/// `large:lines`: returns the `lines` message.
pub fn lines(id: u64, doc_id: u64, start: u64, count: u64) -> Value {
    let Some(doc) = get(doc_id) else { return json!({ "id": id, "type": "error", "message": "closed" }) };
    let start = start.max(1);
    let (mut offset, mut skip, estimated) = {
        let p = doc.progress.lock().unwrap_or_else(|e| e.into_inner());
        let wanted = (start - 1) / LINES_PER_CHECKPOINT;
        let ck = wanted.min(p.checkpoints.len() as u64 - 1);
        let beyond = !p.indexed && ck < wanted;
        (if beyond { 0 } else { p.checkpoints[ck as usize] }, if beyond { 0 } else { start - 1 - ck * LINES_PER_CHECKPOINT }, beyond)
    };
    if estimated {
        // the index has not reached this line yet: guess from the average line length and align to the next line start
        offset = (((start - 1) as f64 * doc.avg_line).floor() as u64).min(doc.size.saturating_sub(1));
        skip = 0;
        if offset > 0 {
            let mut b = vec![0u8; 65536];
            let n = read_chunk(&doc.file, &mut b, offset);
            if let Some(i) = b[..n].iter().position(|&c| c == b'\n') {
                offset += i as u64 + 1;
            }
        }
    }
    let out = read_lines_from(&doc, offset, skip, count.min(2000) as usize);
    json!({ "id": id, "type": "lines", "lines": out, "start": start, "estimated": estimated })
}

/// Blocking `large:search`: line-by-line scan; emits progress per chunk and the final `done` with the hits.
pub fn search<H: Host>(host: &H, id: u64, doc_id: u64, query: &str, is_regex: bool, match_case: bool, max: usize) {
    let emit = |v: Value| host.emit("large:event", v);
    let Some(doc) = get(doc_id) else { return emit(json!({ "id": id, "type": "error", "message": "closed" })) };
    let re = match Matcher::new(query, is_regex, match_case, false) {
        Ok(r) => r,
        Err(e) => return emit(json!({ "id": id, "type": "error", "message": e })),
    };
    let mut buf = vec![0u8; INDEX_CHUNK];
    let (mut pos, mut line) = (0u64, 1u64);
    let mut carry: Vec<u8> = Vec::new();
    let mut hits: Vec<Value> = Vec::new();
    let test = |bytes: &[u8], line: u64, hits: &mut Vec<Value>| {
        let t = decode_line(bytes, &doc.enc);
        if re.is_match(&t) {
            hits.push(json!({ "line": line, "text": utf16_slice(&t, 0, 300) }));
        }
    };
    while pos < doc.size && hits.len() < max && !is_cancelled(id) {
        let n = read_chunk(&doc.file, &mut buf, pos);
        if n == 0 {
            break;
        }
        pos += n as u64;
        let mut data = std::mem::take(&mut carry);
        data.extend_from_slice(&buf[..n]);
        let mut s = 0;
        for i in 0..data.len() {
            if data[i] == b'\n' {
                test(&data[s..i], line, &mut hits);
                if hits.len() >= max {
                    break;
                }
                line += 1;
                s = i + 1;
            }
        }
        carry = data[s..].to_vec();
        emit(json!({ "id": id, "type": "progress", "bytes": pos, "size": doc.size, "hits": hits.len() }));
    }
    // the last line has no newline after it (the JS version never tested it)
    if pos >= doc.size && hits.len() < max && !carry.is_empty() {
        test(&carry, line, &mut hits);
    }
    emit(json!({ "id": id, "type": "done", "truncated": hits.len() >= max, "hits": hits }));
    clear_cancel(id);
}

pub fn close(doc_id: u64) {
    let doc = docs().lock().ok().and_then(|mut d| d.remove(&doc_id));
    if let Some(d) = doc {
        d.closed.store(true, Ordering::SeqCst);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tm_core::testing::temp_dir;

    fn doc_for(content: &[u8]) -> (u64, Arc<Doc>) {
        static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1_000_000);
        let id = N.fetch_add(1, Ordering::SeqCst);
        let p = temp_dir("large-unit").join("f.txt");
        std::fs::write(&p, content).unwrap();
        let (_, doc) = open(id, p.to_str().unwrap()).unwrap();
        (id, doc)
    }

    fn lines_of(v: &Value) -> Vec<String> {
        v["lines"].as_array().unwrap().iter().map(|l| l.as_str().unwrap().to_string()).collect()
    }

    #[test]
    fn open_reports_size_encoding_and_estimate() {
        let p = temp_dir("large-open").join("g.txt");
        std::fs::write(&p, b"\xef\xbb\xbfab\ncd\n").unwrap();
        let (m, _) = open(1_500_000, p.to_str().unwrap()).unwrap();
        assert_eq!((m["encoding"].as_str(), m["size"].as_u64(), m["estimatedLines"].as_u64()), (Some("utf8"), Some(9), Some(2)));
        let (_, empty) = doc_for(b"");
        assert_eq!(empty.avg_line, 80.0);
        let (_, one) = doc_for(b"no newline at all");
        assert_eq!(one.avg_line, 17.0);
        let (_, latin) = doc_for(b"caf\xe9\n");
        assert_eq!(latin.enc, "latin1");
        assert!(open(1, "/definitely/not/here").is_err());
    }

    #[test]
    fn reads_windows_with_skip_crlf_and_missing_final_newline() {
        let (_, d) = doc_for(b"one\r\ntwo\r\nthree");
        assert_eq!(read_lines_from(&d, 0, 0, 10), ["one", "two", "three"]);
        assert_eq!(read_lines_from(&d, 0, 1, 1), ["two"]);
        assert_eq!(read_lines_from(&d, 0, 5, 1), Vec::<String>::new());
        let (_, d) = doc_for(b"a\n\nb\n");
        assert_eq!(read_lines_from(&d, 0, 0, 10), ["a", "", "b"]);
        let (_, latin) = doc_for(b"caf\xe9\nx\n");
        assert_eq!(read_lines_from(&latin, 0, 0, 2), ["caf\u{e9}", "x"]);
    }

    #[test]
    fn overlong_lines_are_cut_once() {
        let mut data = vec![b'x'; 3 * 1024 * 1024];
        data.extend_from_slice(b"\nnext\nlast");
        let (_, d) = doc_for(&data);
        let got = read_lines_from(&d, 0, 0, 10);
        assert_eq!(got.len(), 3);
        assert_eq!(got[0], format!("{} \u{2026}[line truncated]", "x".repeat(4096)));
        assert_eq!(&got[1..], ["next", "last"]);
    }

    #[test]
    fn lines_use_checkpoints_once_indexed_and_estimates_before() {
        let content: String = (1..=5000).map(|i| format!("line {i}\n")).collect();
        let (id, d) = doc_for(content.as_bytes());
        // not indexed yet: a line past the (empty) checkpoint table is estimated from the average line length
        let early = lines(7, id, 4000, 2);
        assert_eq!(early["estimated"], true);
        assert_eq!(lines_of(&early).len(), 2);
        // line 10 is inside the first checkpoint block, so it is exact even before indexing finishes
        let exact = lines(7, id, 10, 1);
        assert_eq!((exact["estimated"].clone(), lines_of(&exact)), (json!(false), vec!["line 10".to_string()]));
        let host = tm_core::testing::MockHost::new(temp_dir("large-host"));
        struct Hh(Arc<tm_core::testing::MockHost>);
        impl Host for Hh {
            fn emit(&self, c: &str, p: Value) { self.0.emit(c, p) }
            fn user_data(&self) -> std::path::PathBuf { self.0.user_data() }
            fn ask(&self, t: &str, d: &str, b: &[&str]) -> usize { self.0.ask(t, d, b) }
        }
        let h = Hh(Arc::new(host));
        index_in_background(&h, id, &d);
        let ev = h.0.events_named("large:event");
        assert_eq!(ev.last().unwrap(), &json!({ "id": id, "type": "indexed", "lines": 5001 }));
        let exact = lines(8, id, 4000, 2);
        assert_eq!((exact["estimated"].clone(), lines_of(&exact)), (json!(false), vec!["line 4000".to_string(), "line 4001".to_string()]));
        assert_eq!(lines_of(&lines(9, id, 0, 1)), ["line 1"], "start is clamped to the first line");
        close(id);
        assert_eq!(lines(10, id, 1, 1)["type"], "error");
        assert!(!is_open(id));
    }

    #[test]
    fn closing_stops_the_background_index() {
        let (id, d) = doc_for(b"a\nb\n");
        close(id);
        struct Quiet;
        impl Host for Quiet {
            fn emit(&self, _: &str, _: Value) { panic!("no event after close") }
            fn user_data(&self) -> std::path::PathBuf { std::env::temp_dir() }
            fn ask(&self, _: &str, _: &str, _: &[&str]) -> usize { 0 }
        }
        index_in_background(&Quiet, id, &d);
        assert!(!d.progress.lock().unwrap().indexed);
    }

    fn is_open(id: u64) -> bool {
        get(id).is_some()
    }
}
