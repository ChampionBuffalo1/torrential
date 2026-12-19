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
