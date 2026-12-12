//! Where the running app and the Git helper meet. Unix: a socket file in a private folder. Windows: a TCP port on
//! 127.0.0.1 (named pipes need unsafe-heavy server code and an extra security descriptor, and a loopback port is
//! reachable from the helper with plain std). Every request must carry the 192-bit per-operation token that only
//! the Git child's environment holds, so another local program connecting gets "refused" and nothing else.
//! The same TCP transport also works on Unix, which is how it is tested on every platform.
use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::Duration;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Endpoint {
    Tcp(String),
    #[cfg_attr(not(unix), allow(dead_code))]
    Unix(String),
}

pub trait Conn: Read + Write {}
impl<T: Read + Write> Conn for T {}

impl Endpoint {
    /// "tcp:127.0.0.1:PORT" or a socket path.
    pub fn parse(s: &str) -> Self {
        s.strip_prefix("tcp:").map_or_else(|| Endpoint::Unix(s.to_string()), |a| Endpoint::Tcp(a.to_string()))
    }

    pub fn to_env(&self) -> String {
        match self {
            Endpoint::Tcp(a) => format!("tcp:{a}"),
            Endpoint::Unix(p) => p.clone(),
        }
    }

    /// Blocking connection with `timeout` as the idle limit for reads and writes.
    pub fn connect(&self, timeout: Duration) -> std::io::Result<Box<dyn Conn>> {
        match self {
            Endpoint::Tcp(a) => {
                let s = TcpStream::connect(a)?;
                s.set_read_timeout(Some(timeout))?;
                s.set_write_timeout(Some(timeout))?;
                Ok(Box::new(s))
            }
            #[cfg(unix)]
            Endpoint::Unix(p) => {
                let s = std::os::unix::net::UnixStream::connect(p)?;
                s.set_read_timeout(Some(timeout))?;
                s.set_write_timeout(Some(timeout))?;
                Ok(Box::new(s))
            }
            #[cfg(not(unix))]
            Endpoint::Unix(_) => Err(std::io::Error::new(std::io::ErrorKind::Unsupported, "Unix sockets are not available on this platform")),
        }
    }
}
