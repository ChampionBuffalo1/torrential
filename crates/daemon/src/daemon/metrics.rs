//! The internal-only Prometheus endpoint, served on its own socket apart from the web app.

use std::io;
use std::net::SocketAddr;
use std::sync::OnceLock;
use std::time::Duration;

use metrics_exporter_prometheus::{BuildError, Matcher, PrometheusBuilder, PrometheusHandle};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

use crate::log::log;

const MAX_HEAD: usize = 8 * 1024;
const READ_WAIT: Duration = Duration::from_secs(5);
const UPKEEP_EVERY: Duration = Duration::from_secs(5);
const CONTENT_TYPE: &str = "text/plain; version=0.0.4; charset=utf-8";

static RECORDER: OnceLock<Option<PrometheusHandle>> = OnceLock::new();

/// Installs the global Prometheus recorder once, and returns its handle, or `None` if it could
/// not be installed.
pub(crate) fn handle() -> Option<&'static PrometheusHandle> {
    RECORDER
        .get_or_init(|| {
            let builder = match builder() {
                Ok(builder) => builder,
                Err(error) => {
                    log(&format!("cannot configure the metrics recorder: {error}"));
                    return None;
                }
            };
            match builder.install_recorder() {
                Ok(handle) => {
                    torrential_core::metrics::describe();
                    Some(handle)
                }
                Err(error) => {
                    log(&format!("cannot install the metrics recorder: {error}"));
                    None
                }
            }
        })
        .as_ref()
}

fn builder() -> Result<PrometheusBuilder, BuildError> {
    let mut builder = PrometheusBuilder::new();
    for (name, buckets) in torrential_core::metrics::histogram_buckets() {
        builder = builder.set_buckets_for_metric(Matcher::Full(name.to_string()), buckets)?;
    }
    Ok(builder)
}

/// The metrics tasks that run until the engine stops.
pub(crate) struct Tasks {
    listener: Option<tokio::task::JoinHandle<()>>,
    sampler: tokio::task::JoinHandle<()>,
    upkeep: tokio::task::JoinHandle<()>,
}

impl Tasks {
    pub(crate) fn abort(&self) {
        if let Some(listener) = &self.listener {
            listener.abort();
        }
        self.sampler.abort();
        self.upkeep.abort();
    }
}

/// Starts the metrics listener at `address`, or answers `None` when it is off or the recorder cannot
/// be installed. A bind failure is logged once and does not stop the engine.
pub(crate) fn spawn(runtime: &tokio::runtime::Handle, address: Option<SocketAddr>) -> Option<Tasks> {
    let address = address?;
    let handle = (*handle()?).clone();
    let sampler = runtime.spawn(super::resources::run());
    let upkeep = runtime.spawn(upkeep(handle.clone()));
    let listener = match bind(address).and_then(|listener| {
        let _entered = runtime.enter();
        TcpListener::from_std(listener)
    }) {
        Ok(listener) => Some(runtime.spawn(serve(listener, handle))),
        Err(error) => {
            log(&format!("cannot listen for metrics on {address}: {error}"));
            None
        }
    };
    Some(Tasks { listener, sampler, upkeep })
}

/// Drains recorded histogram samples between scrapes, so they don't pile up when nothing scrapes.
async fn upkeep(handle: PrometheusHandle) {
    let mut every = tokio::time::interval(UPKEEP_EVERY);
    loop {
        every.tick().await;
        handle.run_upkeep();
    }
}

fn bind(address: SocketAddr) -> io::Result<std::net::TcpListener> {
    let listener = std::net::TcpListener::bind(address)?;
    listener.set_nonblocking(true)?;
    Ok(listener)
}

/// Answers metric scrapes until the listener task is dropped. Connections close after one answer.
pub(crate) async fn serve(listener: TcpListener, handle: PrometheusHandle) {
    loop {
        match listener.accept().await {
            Ok((stream, _)) => {
                tokio::spawn(answer(stream, handle.clone()));
            }
            Err(error) => {
                log(&format!("the metrics listener stopped: {error}"));
                return;
            }
        }
    }
}

async fn answer(mut stream: TcpStream, handle: PrometheusHandle) -> io::Result<()> {
    let mut pending = Vec::new();
    let by = tokio::time::Instant::now() + READ_WAIT;
    loop {
        let mut headers = [httparse::EMPTY_HEADER; 32];
        let mut request = httparse::Request::new(&mut headers);
        match request.parse(&pending) {
            Ok(httparse::Status::Complete(_)) => {
                let method = request.method.unwrap_or("");
                let path = request.path.unwrap_or("");
                if method != "GET" && method != "HEAD" {
                    return respond(&mut stream, "405 Method Not Allowed", b"", false).await;
                }
                if path != "/metrics" {
                    return respond(&mut stream, "404 Not Found", b"", false).await;
                }
                let body = handle.render();
                let head = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: {CONTENT_TYPE}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                stream.write_all(head.as_bytes()).await?;
                if method == "GET" {
                    stream.write_all(body.as_bytes()).await?;
                }
                return stream.shutdown().await;
            }
            Ok(httparse::Status::Partial) if pending.len() < MAX_HEAD => {}
            _ => return respond(&mut stream, "400 Bad Request", b"", false).await,
        }
        let read = tokio::time::timeout_at(by, stream.read_buf(&mut pending)).await;
        match read {
            Ok(Ok(0)) => return Ok(()),
            Ok(Ok(_)) => {}
            Ok(Err(error)) => return Err(error),
            Err(_) => return Ok(()),
        }
    }
}

async fn respond(stream: &mut TcpStream, status: &str, body: &[u8], head_only: bool) -> io::Result<()> {
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(head.as_bytes()).await?;
    if !head_only {
        stream.write_all(body).await?;
    }
    stream.shutdown().await
}

#[cfg(test)]
mod tests {
    use super::*;
    use torrential_core::metrics::{self, CacheEvent};

    async fn exchange(address: SocketAddr, method: &str, path: &str) -> (u16, String, Vec<u8>) {
        let mut stream = TcpStream::connect(address).await.unwrap();
        let request = format!("{method} {path} HTTP/1.1\r\nHost: {address}\r\nConnection: close\r\n\r\n");
        stream.write_all(request.as_bytes()).await.unwrap();
        let mut answer = Vec::new();
        stream.read_to_end(&mut answer).await.unwrap();
        let text = String::from_utf8(answer).unwrap();
        let (head, body) = text.split_once("\r\n\r\n").unwrap();
        let status = head.lines().next().and_then(|line| line.split(' ').nth(1)).and_then(|code| code.parse().ok());
        (status.unwrap(), head.to_ascii_lowercase(), body.as_bytes().to_vec())
    }

    #[tokio::test]
    async fn the_listener_serves_metrics_on_get_and_head_only() {
        let handle = (*handle().expect("a metrics recorder")).clone();
        metrics::title_cache_event(CacheEvent::Miss);
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let task = tokio::spawn(serve(listener, handle));
        let headers = "content-type: text/plain; version=0.0.4; charset=utf-8";
        let (status, head, body) = exchange(address, "GET", "/metrics").await;
        assert_eq!(status, 200);
        assert!(head.contains(headers), "{head}");
        let text = String::from_utf8(body).unwrap();
        assert!(text.contains(metrics::TITLE_CACHE_TOTAL), "{text}");
        assert!(text.contains("# TYPE "), "{text}");
        let (status, head, body) = exchange(address, "HEAD", "/metrics").await;
        assert_eq!(status, 200);
        assert!(head.contains(headers), "{head}");
        assert!(head.contains("content-length: "), "{head}");
        assert!(body.is_empty());
        assert_eq!(exchange(address, "GET", "/other").await.0, 404);
        assert_eq!(exchange(address, "POST", "/metrics").await.0, 405);
        task.abort();
    }
}
