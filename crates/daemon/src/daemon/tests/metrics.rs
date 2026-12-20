use std::collections::BTreeMap;

use crate::daemon::admission::GIB;
use crate::daemon::fake;
use crate::daemon::metrics as engine_metrics;
use crate::daemon::tests::Harness;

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
