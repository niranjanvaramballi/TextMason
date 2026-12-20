//! FTP and FTPS (explicit TLS, `AUTH TLS`) through suppaftp. One control connection per site, used by one command at
//! a time; a connection the server dropped while idle is reopened once, transparently.
use crate::{paths, tls, Entry};
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use suppaftp::list::{File, ListParser};
use suppaftp::tokio::AsyncRustlsFtpStream as Ftp;
use suppaftp::types::FileType;
use suppaftp::{FtpError, Status};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// Biggest file read into an editor tab.
pub const MAX_READ: usize = 256 * 1024 * 1024;

#[derive(Clone)]
pub struct Params {
    pub host: String,
    pub port: u16,
    pub user: String,
    pub password: String,
    pub secure: bool,
    /// SHA-256 of a certificate the user accepted although it is not trusted by the system.
    pub pinned: Option<String>,
    pub timeout: Duration,
}

pub struct FtpConn {
    params: Params,
    stream: tokio::sync::Mutex<Option<Ftp>>,
    mlsd: AtomicBool,
    pub home: String,
}

pub enum OpenError {
    /// TLS verification failed: certificate fingerprint and the reason.
    Untrusted(String, String),
    Other(String),
}

type Op<'a, T> = Pin<Box<dyn Future<Output = Result<T, FtpError>> + Send + 'a>>;

pub async fn open(p: &Params) -> Result<Ftp, OpenError> {
    let other = |e: String| OpenError::Other(e);
    let addr = (p.host.as_str(), p.port);
    let mut s = tokio::time::timeout(p.timeout, Ftp::connect(addr))
        .await
        .map_err(|_| other(format!("Timed out connecting to {}:{}", p.host, p.port)))?
        .map_err(|e| other(describe(&e)))?;
    // Servers behind NAT announce their private address for passive data connections; use the control address.
    s.set_passive_nat_workaround(true);
    if p.secure {
        let (connector, seen) = tls::connector(p.pinned.clone()).map_err(other)?;
        s = match s.into_secure(suppaftp::tokio::AsyncRustlsConnector::from(connector), &p.host).await {
            Ok(s) => s,
            Err(e) => {
                return Err(match tls::take(&seen) {
                    Some((fp, why)) => OpenError::Untrusted(fp, why),
                    None => other(format!("The server did not accept a secure connection: {}", describe(&e))),
                })
            }
        };
    }
    let user = if p.user.is_empty() { "anonymous" } else { &p.user };
    let pass = if p.user.is_empty() && p.password.is_empty() { "anonymous@" } else { &p.password };
    if let Err(e) = s.login(user, pass).await {
        return Err(other(match &e {
            FtpError::UnexpectedResponse(r) if matches!(r.status, Status::NotLoggedIn | Status::InvalidCredentials) => format!("[auth-failed] Login incorrect for {user}@{}", p.host),
            _ => describe(&e),
        }));
    }
    s.transfer_type(FileType::Binary).await.map_err(|e| other(describe(&e)))?;
    Ok(s)
}

pub fn describe(e: &FtpError) -> String {
    match e {
        FtpError::UnexpectedResponse(r) => {
            let body = String::from_utf8_lossy(&r.body);
            let text = body.trim();
            if text.is_empty() { format!("Server error {}", r.status.code()) } else { text.to_string() }
        }
        FtpError::ConnectionError(io) => format!("Connection error: {io}"),
        other => other.to_string(),
    }
}

fn not_found(e: &FtpError) -> bool {
    matches!(e, FtpError::UnexpectedResponse(r) if r.status == Status::FileUnavailable)
}

/// The control connection is gone (idle timeout, server restart): worth one reconnect.
fn dropped(e: &FtpError) -> bool {
    match e {
        FtpError::ConnectionError(_) | FtpError::BadResponse => true,
        // 421, or a 221 "closing" the server sent on its own when it timed the session out, read as the next reply.
        FtpError::UnexpectedResponse(r) => r.status == Status::NotAvailable || r.status == Status::Closing,
        _ => false,
    }
}

impl FtpConn {
    pub async fn connect(params: Params) -> Result<FtpConn, OpenError> {
        let mut s = open(&params).await?;
        let home = s.pwd().await.unwrap_or_else(|_| "/".into());
        let mlsd = s.feat().await.map(|f| f.keys().any(|k| k.eq_ignore_ascii_case("MLST"))).unwrap_or(false);
        Ok(FtpConn { params, stream: tokio::sync::Mutex::new(Some(s)), mlsd: AtomicBool::new(mlsd), home })
    }

    async fn run<T>(&self, op: impl for<'a> Fn(&'a mut Ftp) -> Op<'a, T>) -> Result<T, FtpError> {
        let mut guard = self.stream.lock().await;
        for attempt in 0..2 {
            if guard.is_none() {
                let fresh = open(&self.params).await.map_err(|e| match e {
                    OpenError::Other(m) | OpenError::Untrusted(_, m) => FtpError::ConnectionError(std::io::Error::other(m)),
                })?;
                *guard = Some(fresh);
            }
            let Some(s) = guard.as_mut() else { continue };
            match op(s).await {
                Err(e) if attempt == 0 && dropped(&e) => *guard = None,
                r => return r,
            }
        }
        Err(FtpError::ConnectionError(std::io::Error::other("connection lost")))
    }

    pub async fn list(&self, dir: &str) -> Result<Vec<Entry>, String> {
        let d = dir.to_string();
        let mlsd = self.mlsd.load(Ordering::Relaxed);
        let lines = self
            .run(move |s| {
                let d = d.clone();
                Box::pin(async move {
                    if mlsd {
                        s.mlsd(Some(&d)).await
                    } else {
                        // LIST arguments are passed to `ls` by many servers, so a name starting with "-" would be read
                        // as options: change into the folder instead.
                        s.cwd(&d).await?;
                        s.list(None).await
                    }
                })
            })
            .await
            .map_err(|e| describe(&e))?;
        Ok(parse_listing(dir, &lines, mlsd))
    }

    pub async fn stat(&self, path: &str) -> Result<Option<Entry>, String> {
        let Some((dir, name)) = paths::split(path) else {
            return Ok(Some(Entry::dir("/", "/")));
        };
        if self.mlsd.load(Ordering::Relaxed) {
            let p = path.to_string();
            return match self.run(move |s| { let p = p.clone(); Box::pin(async move { s.mlst(Some(&p)).await }) }).await {
                Ok(line) => Ok(parse_mlst(&line).map(|f| Entry::from_ftp(dir, &f).named(name, path))),
                Err(e) if not_found(&e) => Ok(None),
                Err(e) => Err(describe(&e)),
            };
        }
        match self.list(dir).await {
            Ok(list) => Ok(list.into_iter().find(|e| e.name == name)),
            Err(_) => Ok(None),
        }
    }

    pub async fn read(&self, path: &str) -> Result<Vec<u8>, String> {
        let p = path.to_string();
        self.run(move |s| {
            let p = p.clone();
            Box::pin(async move {
                let mut stream = s.retr_as_stream(&p).await?;
                let mut buf = Vec::new();
                let read = (&mut stream).take(MAX_READ as u64 + 1).read_to_end(&mut buf).await;
                stream.finish().await?;
                read.map_err(FtpError::ConnectionError)?;
                Ok(buf)
            })
        })
        .await
        .map_err(|e| describe(&e))
        .and_then(|b| if b.len() > MAX_READ { Err("File is too large to open (over 256 MB)".into()) } else { Ok(b) })
    }

    async fn put(&self, path: &str, data: &[u8]) -> Result<(), FtpError> {
        let (p, d) = (path.to_string(), data.to_vec());
        self.run(move |s| {
            let (p, d) = (p.clone(), d.clone());
            Box::pin(async move {
                let mut stream = s.put_with_stream(&p).await?;
                let w = stream.write_all(&d).await;
                let f = stream.flush().await;
                stream.finish().await?;
                w.and(f).map_err(FtpError::ConnectionError)
            })
        })
        .await
    }

    /// Upload to a hidden sibling and rename over the target, so a dropped connection never leaves a half-written
    /// file. Falls back to deleting first when the server refuses to rename onto an existing name, and to a direct
    /// upload when the folder does not allow new files.
    pub async fn write(&self, path: &str, data: &[u8]) -> Result<(), String> {
        let Some(tmp) = paths::temp_sibling(path) else { return Err("Cannot write to the root folder".into()) };
        if self.put(&tmp, data).await.is_err() {
            return self.put(path, data).await.map_err(|e| describe(&e));
        }
        if self.rename_raw(&tmp, path).await.is_ok() {
            return Ok(());
        }
        let _ = self.delete_file(path).await;
        if self.rename_raw(&tmp, path).await.is_ok() {
            return Ok(());
        }
        let _ = self.delete_file(&tmp).await;
        self.put(path, data).await.map_err(|e| describe(&e))
    }

    async fn rename_raw(&self, from: &str, to: &str) -> Result<(), FtpError> {
        let (f, t) = (from.to_string(), to.to_string());
        self.run(move |s| { let (f, t) = (f.clone(), t.clone()); Box::pin(async move { s.rename(&f, &t).await }) }).await
    }

    async fn delete_file(&self, path: &str) -> Result<(), FtpError> {
        let p = path.to_string();
        self.run(move |s| { let p = p.clone(); Box::pin(async move { s.rm(&p).await }) }).await
    }

    pub async fn rename(&self, from: &str, to: &str) -> Result<(), String> {
        self.rename_raw(from, to).await.map_err(|e| describe(&e))
    }

    pub async fn mkdir(&self, path: &str) -> Result<(), String> {
        let p = path.to_string();
        self.run(move |s| { let p = p.clone(); Box::pin(async move { s.mkdir(&p).await }) }).await.map_err(|e| describe(&e))
    }

    /// A file, or an empty folder (the server refuses a folder with contents).
    pub async fn delete(&self, path: &str, is_dir: bool) -> Result<(), String> {
        if !is_dir {
            return self.delete_file(path).await.map_err(|e| describe(&e));
        }
        let p = path.to_string();
        self.run(move |s| { let p = p.clone(); Box::pin(async move { s.rmdir(&p).await }) }).await.map_err(|e| describe(&e))
    }

    pub async fn close(&self) {
        if let Some(mut s) = self.stream.lock().await.take() {
            let _ = tokio::time::timeout(Duration::from_secs(3), s.quit()).await;
        }
    }
}

/// MLSD lines with `type=cdir`/`pdir` describe the folder itself and its parent; Unix symlink facts are normalised so
/// the parser accepts them.
fn normalise_mlsx(line: &str) -> Option<String> {
    let lower = line.to_ascii_lowercase();
    if lower.contains("type=cdir;") || lower.contains("type=pdir;") {
        return None;
    }
    let Some(i) = lower.find("type=os.unix=") else { return Some(line.to_string()) };
    let end = line[i..].find(';').map_or(line.len(), |e| i + e);
    Some(format!("{}type=link{}", &line[..i], &line[end..]))
}

fn parse_mlst(text: &str) -> Option<File> {
    // MLST answers on the control connection with the facts on an indented line between "250-" and "250 ".
    let line = text.lines().map(str::trim_start).find(|l| l.contains('=') && l.contains(';')).unwrap_or(text.trim());
    ListParser::parse_mlst(&normalise_mlsx(line)?).ok()
}

pub fn parse_listing(dir: &str, lines: &[String], mlsd: bool) -> Vec<Entry> {
    let mut out: Vec<Entry> = lines
        .iter()
        .filter_map(|l| {
            // Only fact lines are MLSD entries; "total N" heads many LIST outputs and would parse as a file.
            let f = if mlsd {
                l.to_ascii_lowercase().contains("type=").then_some(())?;
                ListParser::parse_mlsd(&normalise_mlsx(l)?).ok()?
            } else {
                (!l.starts_with("total ")).then_some(())?;
                l.as_str().parse::<File>().ok()?
            };
            (f.name() != "." && f.name() != "..").then(|| Entry::from_ftp(dir, &f))
        })
        .collect();
    crate::sort_entries(&mut out);
    out
}

impl Entry {
    fn from_ftp(dir: &str, f: &File) -> Entry {
        let kind = if f.is_directory() { "dir" } else if f.is_symlink() { "symlink" } else { "file" };
        let mtime = f.modified().duration_since(std::time::UNIX_EPOCH).ok().map(|d| d.as_millis() as u64).filter(|m| *m > 0);
        Entry { name: f.name().to_string(), path: paths::join(dir, f.name()), kind, size: f.size() as u64, mtime, link: f.is_symlink() }
    }
    fn named(mut self, name: &str, path: &str) -> Entry {
        self.name = name.to_string();
        self.path = path.to_string();
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mlsd_listing_skips_self_and_parent_and_reads_links() {
        let lines: Vec<String> = [
            "type=cdir;modify=20240101000000; /home/me",
            "type=pdir;modify=20240101000000; /home",
            "type=file;size=12;modify=20240102030405; b.txt",
            "type=dir;modify=20240102030405; a dir",
            "type=OS.unix=slink:/etc;modify=20240102030405; etc-link",
            "garbage",
        ]
        .map(String::from)
        .to_vec();
        let e = parse_listing("/home/me", &lines, true);
        let names: Vec<_> = e.iter().map(|x| (x.name.as_str(), x.kind)).collect();
        assert_eq!(names, vec![("a dir", "dir"), ("b.txt", "file"), ("etc-link", "symlink")]);
        assert_eq!(e[1].path, "/home/me/b.txt");
        assert_eq!(e[1].size, 12);
        assert!(e[1].mtime.unwrap() > 1_700_000_000_000);
        assert!(e[2].link);
    }

    #[test]
    fn posix_and_dos_listings() {
        let lines: Vec<String> = [
            "drwxr-xr-x    2 1000     1000         4096 Jan 01  2024 sub",
            "-rw-r--r--    1 1000     1000           42 Jan 01  2024 file one.txt",
            "lrwxrwxrwx    1 1000     1000            4 Jan 01  2024 ln -> file",
            "drwxr-xr-x    2 1000     1000         4096 Jan 01  2024 .",
            "04-08-14  03:09PM                  403 readme.txt",
            "total 12",
        ]
        .map(String::from)
        .to_vec();
        let e = parse_listing("/", &lines, false);
        let names: Vec<_> = e.iter().map(|x| (x.name.as_str(), x.kind, x.size)).collect();
        assert_eq!(names, vec![("sub", "dir", 4096), ("file one.txt", "file", 42), ("ln", "symlink", 4), ("readme.txt", "file", 403)]);
        assert_eq!(e[0].path, "/sub");
    }

    #[test]
    fn mlst_reply_and_errors() {
        let f = parse_mlst("250-Listing x\n type=file;size=3;modify=20240102030405; /x\n250 End").unwrap();
        assert_eq!(f.size(), 3);
        assert!(parse_mlst("type=cdir; /").is_none());
        let resp = |code: u32, body: &str| FtpError::UnexpectedResponse(suppaftp::types::Response { status: Status::from(code), body: body.as_bytes().to_vec() });
        assert!(not_found(&resp(550, "nope")) && !not_found(&resp(553, "")));
        assert!(dropped(&resp(421, "bye")) && dropped(&resp(221, "bye")) && dropped(&FtpError::BadResponse) && !dropped(&resp(550, "")));
        assert_eq!(describe(&resp(550, "550 No such file\r\n")), "550 No such file");
        assert_eq!(describe(&resp(550, "")), "Server error 550");
        assert!(describe(&FtpError::ConnectionError(std::io::Error::other("x"))).starts_with("Connection error"));
        assert_eq!(describe(&FtpError::DataConnectionAlreadyOpen), "Data connection is already open");
    }
}
