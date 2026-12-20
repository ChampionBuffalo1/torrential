//! IntroDB's segments against a local server that answers with what IntroDB answered when the
//! fixtures were recorded.

use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use torrential_core::catalog::VideoRef;
use torrential_search::segments::{IntroDb, Segments, Span};

fn fixture(name: &str) -> String {
    std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/introdb").join(name)).unwrap()
}

/// Answers each request whose path and query start with a route's prefix, or never answers when
/// `silent`, and remembers what was asked for.
async fn serve(routes: Vec<(&'static str, String)>, silent: bool) -> (String, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}/", listener.local_addr().unwrap());
    let asked: Arc<Mutex<Vec<String>>> = Arc::default();
    let seen = asked.clone();
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let mut head = Vec::new();
            let mut buf = [0u8; 4096];
            while !head.windows(4).any(|w| w == b"\r\n\r\n") {
                match socket.read(&mut buf).await {
                    Ok(0) | Err(_) => break,
                    Ok(n) => head.extend_from_slice(&buf[..n]),
                }
            }
            let head = String::from_utf8_lossy(&head).to_string();
            let path = head.split_whitespace().nth(1).unwrap_or("/").to_string();
            seen.lock().unwrap().push(path.clone());
            if silent {
                tokio::spawn(async move {
                    tokio::time::sleep(Duration::from_secs(30)).await;
                    drop(socket);
                });
                continue;
            }
            let (status, body) = match routes.iter().find(|(prefix, _)| path.starts_with(prefix)) {
                Some((_, body)) => (200, body.clone()),
                None => (400, String::new()),
            };
            let head = format!("HTTP/1.1 {status} X\r\nConnection: close\r\nContent-Length: {}\r\n\r\n", body.len());
            let _ = socket.write_all(format!("{head}{body}").as_bytes()).await;
            let _ = socket.shutdown().await;
        }
    });
    (base, asked)
}

fn video(text: &str) -> VideoRef {
    text.parse().unwrap()
}

#[tokio::test]
async fn an_episode_has_its_recap_intro_and_credits() {
    let (base, asked) =
        serve(vec![("/segments?imdb_id=tt4574334&season=2&episode=2", fixture("segments-tt4574334-2-2.json"))], false)
            .await;
    let segments = IntroDb::new(&base).unwrap().segments(&video("tt4574334:2:2")).await.ok();
    let span = |start, end, submissions| Some(Span { start, end, confidence: 1.0, submissions });
    assert_eq!(
        segments,
        Some(Segments {
            recap: span(0.0, 28.695, 1),
            intro: span(350.0, 400.0, 1),
            credits: span(3164.873, 3286.478, 2),
        })
    );
    assert_eq!(*asked.lock().unwrap(), ["/segments?imdb_id=tt4574334&season=2&episode=2"]);
}

#[tokio::test]
async fn a_film_is_asked_for_as_a_movie() {
    let (base, asked) = serve(Vec::new(), false).await;
    IntroDb::new(&base).unwrap().segments(&video("tt1727587")).await.ok();
    assert_eq!(*asked.lock().unwrap(), ["/segments?imdb_id=tt1727587&is_movie=true"]);
}

#[tokio::test]
async fn segments_no_one_submitted_or_confirmed_absent_are_none() {
    let (base, _) = serve(vec![("/segments?imdb_id=tt0903747", fixture("segments-tt0903747-1-1.json"))], false).await;
    let segments = IntroDb::new(&base).unwrap().segments(&video("tt0903747:1:1")).await.ok().unwrap();
    assert_eq!((segments.recap, segments.intro), (None, None));
    assert_eq!(segments.credits.map(|c| (c.start, c.end)), Some((3431.0, 3500.0)));
}

#[tokio::test]
async fn untrusted_spans_are_dropped() {
    let reply = fixture("segments-tt4574334-2-2.json")
        .replace(r#""start_sec":350,"end_sec":400"#, r#""start_sec":400,"end_sec":350"#)
        .replace(r#""end_sec":28.695"#, r#""end_sec":2"#)
        .replace(r#""confidence":1,"submission_count":2"#, r#""confidence":0.2,"submission_count":2"#);
    let (base, _) = serve(vec![("/segments", reply)], false).await;
    let segments = IntroDb::new(&base).unwrap().segments(&video("tt4574334:2:2")).await.ok().unwrap();
    assert!(segments.is_empty(), "inverted, shorter than 3 s, and low confidence: {segments:?}");
}

#[tokio::test]
async fn a_bad_request_or_an_unreadable_reply_is_no_answer() {
    let (base, _) = serve(vec![("/segments?imdb_id=tt0000001", "<html>".into())], false).await;
    let introdb = IntroDb::new(&base).unwrap();
    assert_eq!(introdb.segments(&video("tt0000001")).await.ok(), None);
    assert_eq!(introdb.segments(&video("tt0000002")).await.ok(), None);
}

#[tokio::test]
async fn introdb_that_does_not_answer_is_given_up_on_within_seconds() {
    let (base, _) = serve(Vec::new(), true).await;
    let started = Instant::now();
    assert_eq!(
        IntroDb::with_timeout(&base, Duration::from_millis(200)).unwrap().segments(&video("tt0903747:1:1")).await.ok(),
        None
    );
    assert!(started.elapsed() < Duration::from_secs(1), "waited {:?}", started.elapsed());
}
