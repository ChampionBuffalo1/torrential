use std::collections::BTreeMap;

use serde_json::json;

use crate::config::Exposure;
use crate::daemon::admission::GIB;
use crate::daemon::fake;
use crate::daemon::metrics as engine_metrics;
use crate::daemon::tests::Harness;
use crate::disk::reserve;

use super::{MIB, Outside, ROOMY, torrent};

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
    let hash = film.info_hash.id().to_hex();
    for sensitive in [film.name.as_str(), hash.as_str(), "magnet:", "Night of the Living Dead", "tt0063350"] {
        assert!(!text.contains(sensitive), "leaked {sensitive:?} in:\n{text}");
    }
}

pub(super) fn refusal_count(text: &str, reason: &str) -> f64 {
    let prefix = format!("{}{{reason=\"{reason}\"}} ", torrential_core::metrics::PLAYS_REFUSALS_TOTAL);
    text.lines().find_map(|line| line.strip_prefix(&prefix)).map_or(0.0, |value| value.parse().unwrap())
}

#[tokio::test(flavor = "multi_thread")]
async fn plays_refused_for_want_of_storage_are_counted_by_reason() {
    let handle = (*engine_metrics::handle().expect("a metrics recorder")).clone();
    let outside = Outside {
        plays_max: 40 * GIB,
        exposure: Exposure { server: true, ..Exposure::default() },
        ..Outside::default()
    };
    let h = Harness::with_outside(fake::Search::new(vec![]), outside);
    h.swarm.set_rate(100 * GIB);

    let accepted = torrent(0xc1, "accepted", &[("accepted.mp4", MIB)]);
    h.swarm.publish(accepted.clone());
    let (status, body) = super::web::post(&h, "/api/play", json!({ "ref": super::web::magnet_link(&accepted) })).await;
    assert_eq!(status, 200, "{body}");
    let text = handle.render();
    assert_eq!((refusal_count(&text, "over_cap"), refusal_count(&text, "disk_full")), (0.0, 0.0), "{text}");

    let huge = torrent(0xc2, "huge", &[("huge.mp4", 60 * GIB)]);
    h.swarm.publish(huge.clone());
    let (status, body) = super::web::post(&h, "/api/play", json!({ "ref": super::web::magnet_link(&huge) })).await;
    assert_eq!((status, &body["error"]["code"]), (413, &json!("too_large")), "{body}");
    let text = handle.render();
    assert_eq!((refusal_count(&text, "over_cap"), refusal_count(&text, "disk_full")), (1.0, 0.0), "{text}");

    h.disk.set_free(reserve(ROOMY.total) + GIB);
    let big = torrent(0xc3, "big", &[("big.mp4", 4 * GIB)]);
    h.swarm.publish(big.clone());
    let (status, body) = super::web::post(&h, "/api/play", json!({ "ref": super::web::magnet_link(&big) })).await;
    assert_eq!((status, &body["error"]["code"]), (507, &json!("disk_full")), "{body}");
    let text = handle.render();
    assert_eq!((refusal_count(&text, "over_cap"), refusal_count(&text, "disk_full")), (1.0, 1.0), "{text}");

    let episodes = [("e01.mp4", MIB), ("e02.mp4", 4 * GIB), ("e03.mp4", 70 * GIB)];
    let season = torrent(0xc4, "season", &episodes);
    h.swarm.publish(season.clone());
    let episode = |file: u32| json!({ "ref": super::web::magnet_link(&season), "file": file });
    let (status, body) = super::web::post(&h, "/api/play", episode(0)).await;
    assert_eq!(status, 200, "{body}");
    let (status, body) = super::web::post(&h, "/api/play", episode(1)).await;
    assert_eq!((status, &body["error"]["code"]), (507, &json!("disk_full")), "{body}");
    let (status, body) = super::web::post(&h, "/api/play", episode(2)).await;
    assert_eq!((status, &body["error"]["code"]), (413, &json!("too_large")), "{body}");
    let text = handle.render();
    let counted = ["over_cap", "disk_full", "download_cap"].map(|reason| refusal_count(&text, reason));
    assert_eq!(counted, [1.0, 2.0, 1.0], "more episodes of a play already there: {text}");
}

#[tokio::test(flavor = "multi_thread")]
async fn explore_routes_record_bounded_metrics_for_browse_validation_and_trending() {
    let handle = (*engine_metrics::handle().expect("a metrics recorder")).clone();
    let h = Harness::new();
    assert_eq!(super::web::get(&h, "/api/explore/options").await.0, 200);
    assert_eq!(super::web::get(&h, "/api/explore?genre=Sci-Fi&year=2024").await.0, 200);
    assert_eq!(super::web::get(&h, "/api/explore?type=films").await.0, 400);
    assert_eq!(super::web::get(&h, "/api/home/trending").await.0, 200);

    let text = handle.render();
    for expected in [
        "torrential_catalog_browse_duration_seconds",
        "torrential_catalog_browse_pages_scanned",
        "torrential_catalog_browse_items_returned",
        "torrential_catalog_validation_errors_total",
        "torrential_home_trending_total",
    ] {
        assert!(text.contains(expected), "missing {expected} in:\n{text}");
    }
    assert!(text.contains("reason=\"filter\""), "{text}");
    assert!(text.contains("sort=\"popular\""), "{text}");
    assert!(text.contains("outcome=\"ok\""), "{text}");
    for sensitive in ["Sci-Fi", "2024", "films", "tt0063350", "Night of the Living Dead"] {
        assert!(!text.contains(sensitive), "leaked {sensitive:?} in:\n{text}");
    }
}
