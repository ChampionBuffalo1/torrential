//! How torrential reaches an engine. Each request is a POST to the engine's HTTP port with the
//! token the engine wrote in its state folder for this user's torrential. The engine answers in
//! frames: the updates the request streams, then its reply. The request is HTTP/1.0, so the
//! frames follow the head as they are, and the answer ends when the engine closes the connection.

use std::fmt;
use std::io::{self, BufRead, BufReader, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::path::Path;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use torrential_core::protocol::{Request, Response, read_frame};

/// Where requests go on the engine's HTTP port.
pub const PATH: &str = "/engine";
/// The type of an answer made of frames.
pub const FRAMES: &str = "application/x-torrential-frames";

/// What the engine writes in its state folder for this user's torrential: where it listens, and
/// the token that lets a request in.
#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Access {
    /// The engine's HTTP port on 127.0.0.1.
    pub port: u16,
    /// 32 random bytes as 64 hex digits, new each time the engine starts.
    pub token: String,
}

impl Access {
    /// What an engine left at `path`, or `None` when none did.
    pub fn read(path: &Path) -> io::Result<Option<Self>> {
        match std::fs::read(path) {
            Ok(bytes) => {
                serde_json::from_slice(&bytes).map(Some).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// Writes this to `path`, so that only this user can read it.
    pub fn write(&self, path: &Path) -> io::Result<()> {
        crate::fsutil::write_private(path, &serde_json::to_vec(self).map_err(io::Error::other)?)
    }

    /// Where this machine's engine answers.
    pub fn address(&self) -> Address {
        Address::local(self.port)
    }
}

/// Where an engine answers, such as `http://127.0.0.1:47919`.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Address {
    /// A name, an IPv4 address, or an IPv6 address without brackets.
    pub host: String,
    pub port: u16,
}

impl Address {
    pub fn local(port: u16) -> Self {
        Self { host: "127.0.0.1".to_string(), port }
    }

    /// `host:port`, as a `Host` header names it.
    pub fn authority(&self) -> String {
        let host = if self.host.contains(':') { format!("[{}]", self.host) } else { self.host.clone() };
        format!("{host}:{}", self.port)
    }
}

impl fmt::Display for Address {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "http://{}", self.authority())
    }
}

/// Who sends a request: the torrential release, and the protocol it speaks.
#[derive(Clone, Copy, Debug)]
pub struct Client<'a> {
    pub version: &'a str,
    pub wire: u32,
}

/// How the engine answered a request.
pub enum Answer {
    /// The frames of the reply, for `read_frame`.
    Frames(BufReader<TcpStream>),
    /// An answer without frames, by its status, such as 401 for a token the engine does not take.
    Status(u16),
}

/// The status and headers of an answer, with lowercase header names.
pub struct Head {
    pub status: u16,
    pub headers: Vec<(String, String)>,
}

impl Head {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(key, _)| key == name).map(|(_, value)| value.as_str())
    }
}

/// What torrential tells an engine it is. A device that pairs is named after its system.
const AGENT: &str = concat!("torrential/", env!("CARGO_PKG_VERSION"));
#[cfg(target_os = "macos")]
const SYSTEM: &str = "Macintosh";
#[cfg(windows)]
const SYSTEM: &str = "Windows";
#[cfg(not(any(target_os = "macos", windows)))]
const SYSTEM: &str = "Linux";

/// Sends `method target` with `headers` and `body` to the engine at `address`, waiting at most
/// `within` to connect and for each read and write, and reads the head of the answer. The rest of
/// the answer follows in the reader.
pub fn exchange(
    address: &Address,
    method: &str,
    target: &str,
    headers: &[(&str, &str)],
    body: &[u8],
    within: Duration,
) -> io::Result<(Head, BufReader<TcpStream>)> {
    let mut stream = open(address, within)?;
    let mut head =
        format!("{method} {target} HTTP/1.0\r\nHost: {}\r\nUser-Agent: {AGENT} ({SYSTEM})\r\n", address.authority());
    for (name, value) in headers {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    if method == "POST" {
        head.push_str(&format!("Content-Length: {}\r\n", body.len()));
    }
    head.push_str("\r\n");
    stream.write_all(&[head.as_bytes(), body].concat())?;
    stream.flush()?;
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    if reader.read_line(&mut line)? == 0 {
        return Err(io::ErrorKind::UnexpectedEof.into());
    }
    let status = line.split(' ').nth(1).and_then(|code| code.parse().ok());
    let status = status.ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, format!("not HTTP: {line:?}")))?;
    let mut headers = Vec::new();
    loop {
        line.clear();
        if reader.read_line(&mut line)? == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        if line == "\r\n" {
            break;
        }
        if let Some((name, value)) = line.split_once(':') {
            headers.push((name.trim().to_ascii_lowercase(), value.trim().to_string()));
        }
    }
    Ok((Head { status, headers }, reader))
}

/// A connection to `address`, trying each of its addresses in turn.
fn open(address: &Address, within: Duration) -> io::Result<TcpStream> {
    let mut failed = io::Error::new(io::ErrorKind::NotFound, format!("{} names no address", address.host));
    for ip in (address.host.as_str(), address.port).to_socket_addrs()? {
        match TcpStream::connect_timeout(&ip, within) {
            Ok(tcp) => {
                tcp.set_read_timeout(Some(within))?;
                tcp.set_write_timeout(Some(within))?;
                tcp.set_nodelay(true)?;
                return Ok(tcp);
            }
            Err(e) => failed = e,
        }
    }
    Err(failed)
}

/// Sends `request` to the engine at `address` with `token`, and reads the head of the answer,
/// waiting at most `within` to connect and for each read.
pub fn post(address: &Address, token: &str, client: Client, request: &Request, within: Duration) -> io::Result<Answer> {
    let body = serde_json::to_vec(request).map_err(io::Error::other)?;
    let version: String = url::form_urlencoded::byte_serialize(client.version.as_bytes()).collect();
    let target = format!("{PATH}?version={version}&wire={}", client.wire);
    let bearer = format!("Bearer {token}");
    let headers = [("Authorization", bearer.as_str()), ("Content-Type", "application/json")];
    let (head, reader) = exchange(address, "POST", &target, &headers, &body, within)?;
    Ok(if head.status == 200 { Answer::Frames(reader) } else { Answer::Status(head.status) })
}

/// Sends `request` to this machine's engine and reads its reply, which comes in one frame.
pub fn ask(access: &Access, client: Client, request: &Request) -> io::Result<Response> {
    match post(&access.address(), &access.token, client, request, request.within())? {
        Answer::Frames(mut frames) => read_frame(&mut frames)?.ok_or_else(|| io::ErrorKind::UnexpectedEof.into()),
        Answer::Status(status) => Err(io::Error::other(format!("the engine answered {status}"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn this_machines_engine_is_named_by_its_loopback_address() {
        assert_eq!(Address::local(47919).authority(), "127.0.0.1:47919");
    }

    #[cfg(windows)]
    #[test]
    fn only_the_token_files_owner_can_open_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("engine-token");
        let written = Access { port: 47919, token: "ab".repeat(32) };
        written.write(&path).unwrap();
        let listed = std::process::Command::new("icacls").arg(&path).output().unwrap();
        let listed = String::from_utf8_lossy(&listed.stdout);
        // icacls prints one access entry a line, the first after the file's path.
        let entries: Vec<&str> = listed.lines().filter(|line| line.contains(":(")).collect();
        assert_eq!(entries.len(), 1, "{listed}");
        assert!(entries[0].ends_with("OWNER RIGHTS:(F)"), "{listed}");
        assert_eq!(Access::read(&path).unwrap(), Some(written));
    }
}
