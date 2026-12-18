use std::collections::BTreeMap;

use tokio::io::{AsyncReadExt, AsyncWriteExt};

use crate::daemon::admission::GIB;
use crate::daemon::fake;
use crate::daemon::metrics as engine_metrics;
use crate::daemon::tests::Harness;
use torrential_core::metrics;

async fn get(port: u16, path: &str) -> (u16, Vec<u8>) {
    let mut stream = tokio::net::TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    let request =
        format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n{}\r\nConnection: close\r\n\r\n", super::cookie());
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut answer = Vec::new();
    stream.read_to_end(&mut answer).await.unwrap();
    let split = answer.windows(4).position(|window| window == b"\r\n\r\n").unwrap() + 4;
    let head = String::from_utf8_lossy(&answer[..split]);
    let status = head.lines().next().and_then(|line| line.split(' ').nth(1)).and_then(|code| code.parse().ok());
    (status.unwrap(), answer[split..].to_vec())
}

#[tokio::test(flavor = "multi_thread")]
async fn the_main_web_router_does_not_serve_metrics() {
    let h = Harness::new();
    // The web app answers unknown paths with its own page, so only the body tells.
    let (_, body) = get(h.running.ctx.http_port, "/metrics").await;
    assert!(!String::from_utf8_lossy(&body).contains("# TYPE "));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_title_play_renders_its_metrics_without_sensitive_labels() {
    let handle = (*engine_metrics::handle().expect("a metrics recorder")).clone();
    let film = crate::daemon::tests::torrent(
        0xb1,
        "Night.of.the.Living.Dead.1968.720p.BluRay.x264",
        &[("Night.1968.720p.mp4", GIB)],
    );
    let release = super::titles::listed(&film, "knaben", Some(40));
    let search = fake::Search::scripted(vec![release], vec![fake::Source::answers("knaben", 0)], BTreeMap::new());
    let h = Harness::with_search(search);
    h.swarm.publish(film.clone());
    h.swarm.set_rate(GIB);
    let steps = h.play_title("tt0063350", None, None).await;
    assert!(steps.last().is_some_and(|step| step.starts_with("playing")), "{steps:?}");

    let text = handle.render();
    for name in [
        metrics::TITLE_PLAY_DURATION_SECONDS,
        metrics::TITLE_PLAY_TIME_TO_PLAYING_SECONDS,
        metrics::TITLE_PLAY_TIME_TO_FIRST_TRIAL_SECONDS,
        metrics::TORRENT_FETCH_DURATION_SECONDS,
        metrics::TITLE_PLAY_ATTEMPTS_TOTAL,
        metrics::TITLE_PLAY_CHOSEN_SEEDERS,
        metrics::FIRST_LISTED_DELAY_SECONDS,
    ] {
        assert!(text.contains(name), "missing {name} in:\n{text}");
    }
    assert!(text.contains("confidence=\"indexer\""), "{text}");
    let hash = film.info_hash.id().to_hex();
    for sensitive in [film.name.as_str(), hash.as_str(), "magnet:", "Night of the Living Dead", "tt0063350"] {
        assert!(!text.contains(sensitive), "leaked {sensitive:?} in:\n{text}");
    }
}
