use std::collections::BTreeSet;
use std::sync::Arc;

use torrential_core::error::Details;
use torrential_core::{
    Arch, Category, Codec, Decoders, Decoding, Display, ErrorCode, Flag, Language, Machine, Os, Playback, Player,
    Preferences, Profile, Release, ReleaseId, Screen, SearchQuery, SeedCount, Sort, SourceOutcome, SourceReport,
    Viewer,
};
use torrential_core::{Live, TorrentId};

use super::*;
use crate::observation::{Identity, Observation, Peers, VideoCodec, VideoFile, infohash};

fn source(name: &str, authority: u16, lawful: bool, tracker_privacy: Privacy) -> Arc<SourceMeta> {
    let links_secret = tracker_privacy != Privacy::Public;
    Arc::new(SourceMeta { name: name.into(), authority, lawful, tracker_privacy, links_secret })
}

fn archive() -> Arc<SourceMeta> {
    source("archive.org", 3, true, Privacy::Public)
}
fn knaben() -> Arc<SourceMeta> {
    source("knaben", 5, false, Privacy::Public)
}
fn apibay() -> Arc<SourceMeta> {
    source("apibay", 6, false, Privacy::Public)
}

fn row(hash: &str, name: &str) -> Observation {
    Observation::new(Identity::Hash { hash: infohash(hash).unwrap(), torrent_url: None }, name).unwrap()
}

fn with(mut o: Observation, seeders: Option<u32>, size: Option<u64>, published: Option<i64>) -> Observation {
    o.peers = Peers::new(seeders, None);
    o.size = size;
    o.published = published;
    o
}

/// archive.org's items of a film in the public domain, which its license says they are.
fn public(rows: Vec<Observation>) -> Vec<Observation> {
    rows.into_iter().map(|row| row.flag(Flag::PublicDomain, true)).collect()
}

fn fresh(source: &Arc<SourceMeta>, rows: Vec<Observation>) -> Run {
    Run { source: source.clone(), answer: Answer::Fresh(Arc::new(rows)), elapsed_ms: 40 }
}

fn failed(source: &Arc<SourceMeta>, failure: Failure) -> Run {
    Run { source: source.clone(), answer: Answer::Failed(failure), elapsed_ms: 6000 }
}

fn assemble(
    query: &SearchQuery,
    profile: Profile,
    terms: &Terms,
    runs: &[Run],
    elapsed_ms: u32,
    checks: &Checks,
    archive_org: ArchiveOrg,
) -> Result<(SearchResult, Vec<Linked>, CheckStates), Error> {
    assemble_using(
        query,
        profile,
        terms,
        runs,
        elapsed_ms,
        checks,
        &LocatorCache::default(),
        &SaturationBuckets::default(),
        archive_org,
    )
}

#[expect(clippy::too_many_arguments, reason = "mirrors assemble with a locator cache and remembered buckets")]
fn assemble_using(
    query: &SearchQuery,
    profile: Profile,
    terms: &Terms,
    runs: &[Run],
    elapsed_ms: u32,
    checks: &Checks,
    locators: &LocatorCache,
    buckets: &SaturationBuckets,
    archive_org: ArchiveOrg,
) -> Result<(SearchResult, Vec<Linked>, CheckStates), Error> {
    let merged =
        MergeContext { query, terms, checks, locators, buckets, archive_org, priority: CheckPriority::Background }
            .merge(runs, profile, elapsed_ms)
            .checked()?;
    Ok((merged.result, merged.linked, merged.states))
}

fn search(query: &SearchQuery, runs: &[Run]) -> SearchResult {
    assemble(query, query.profile.clone(), &Terms::parse(&query.text), runs, 1200, &Checks::off(), ArchiveOrg::On)
        .unwrap()
        .0
}

fn names(result: &SearchResult) -> Vec<&str> {
    result.releases.iter().map(|r| r.name.as_str()).collect()
}

fn h(byte: u8) -> String {
    format!("{byte:02x}").repeat(20)
}

#[test]
fn merges_one_torrent_listed_by_two_sources() {
    let mut from_knaben = row(&h(0xaa), "Ubuntu 24.04 Desktop");
    from_knaben.peers = Some(Peers { seeders: 50, leechers: Some(5) });
    from_knaben.size = Some(100);
    from_knaben.published = Some(1000);
    from_knaben.category = Some(Category::Software);
    from_knaben.trackers = vec!["udp://a.example:1337/announce".into(), "udp://b.example:1337/announce".into()];
    let mut from_apibay = row(&h(0xaa).to_uppercase(), "Ubuntu 24.04 Desktop amd64 ISO").flag(Flag::Trusted, true);
    from_apibay.peers = Some(Peers { seeders: 80, leechers: None });
    from_apibay.size = Some(101);
    from_apibay.published = Some(900);
    from_apibay.trackers = vec!["udp://b.example:1337/announce".into(), "udp://c.example:1337/announce".into()];
    from_apibay.info_url = Some("https://thepiratebay.org/description.php?id=1".into());

    let result = search(
        &SearchQuery::new("ubuntu 24.04"),
        &[fresh(&apibay(), vec![from_apibay]), fresh(&knaben(), vec![from_knaben])],
    );

    let id = format!("{:02x}", 0xaa).repeat(20);
    assert_eq!(
        result.releases,
        [Release {
            id: ReleaseId::Torrent(id.parse().unwrap()),
            name: "Ubuntu 24.04 Desktop amd64 ISO".into(),
            size: Some(100),
            seeders: Some(50),
            leechers: Some(5),
            published: Some(1000),
            category: Some(Category::Software),
            flags: BTreeSet::from([Flag::Trusted]),
            sources: vec!["knaben".into(), "apibay".into()],
            magnet: Some(format!(
                "magnet:?xt=urn:btih:{id}&dn=Ubuntu%2024.04%20Desktop%20amd64%20ISO\
                 &tr=udp%3A%2F%2Fa.example%3A1337%2Fannounce\
                 &tr=udp%3A%2F%2Fb.example%3A1337%2Fannounce\
                 &tr=udp%3A%2F%2Fc.example%3A1337%2Fannounce"
            )),
            torrent_url: None,
            info_url: Some("https://thepiratebay.org/description.php?id=1".into()),
            span: None,
            swarm: None,
            spoken: None,
            failed: None,
            seeds: vec![
                SeedCount { indexer: "knaben".into(), seeders: 50 },
                SeedCount { indexer: "apibay".into(), seeders: 80 },
            ],
            live: None,
            mismatch: None,
            demoted: None,
            tier: 0,
        }]
    );
    assert_eq!(result.total, 1);
}

#[test]
fn trackers_are_ordered_and_deduped_the_same_way_every_time() {
    let list: Vec<String> = [
        "https://tracker.example/announce?passkey=Secret",
        "http://z.example:6969/announce",
        "udp://tracker.dler.org:6969/announce",
        "http://z.example:6969/announce/",
        "udp://tracker.opentrackr.org:1337/announce",
        "udp://tracker.torrent.eu.org:451/announce",
        "udp://exodus.desync.com:6969/announce",
        "udp://b.example:1337/announce",
    ]
    .into_iter()
    .map(String::from)
    .collect();
    let ordered = crate::live::order_trackers(&list);
    assert_eq!(
        ordered,
        [
            "udp://tracker.opentrackr.org:1337/announce",
            "udp://tracker.torrent.eu.org:451/announce",
            "udp://tracker.dler.org:6969/announce",
            "udp://b.example:1337/announce",
            "https://tracker.example/announce?passkey=Secret",
            "http://z.example:6969/announce",
        ]
    );
    assert_eq!(crate::live::order_trackers(&list), ordered);
}

#[test]
fn merged_trackers_keep_udp_before_http_and_follow_source_order() {
    let mut from_knaben = row(&h(0x5a), "Ubuntu 24.04 Desktop");
    from_knaben.peers = Some(Peers { seeders: 20, leechers: None });
    from_knaben.trackers = (0..9).map(|i| format!("http://h{i}.example:6969/announce")).collect();
    let mut from_apibay = row(&h(0x5a), "Ubuntu 24.04 Desktop amd64 ISO");
    from_apibay.peers = Some(Peers { seeders: 20, leechers: None });
    from_apibay.trackers = vec!["http://z.example:6969/announce".into(), "udp://u.example:6969/announce".into()];

    let result = search(
        &SearchQuery::new("ubuntu 24.04"),
        &[fresh(&apibay(), vec![from_apibay]), fresh(&knaben(), vec![from_knaben])],
    );
    let magnet = result.releases[0].magnet.as_deref().unwrap();
    let trackers: Vec<&str> = magnet.split("&tr=").skip(1).collect();
    assert_eq!(trackers.len(), 11);
    assert!(trackers[0].starts_with("udp%3A%2F%2Fu.example%3A6969%2Fannounce"));
    assert!(trackers[1].starts_with("http%3A%2F%2Fh0.example%3A6969%2Fannounce"));
    assert!(trackers[9].starts_with("http%3A%2F%2Fh8.example%3A6969%2Fannounce"));
    assert!(trackers[10].starts_with("http%3A%2F%2Fz.example%3A6969%2Fannounce"));
}

#[test]
fn a_count_far_above_another_indexers_does_not_rank_it() {
    let endgame = |hash: u8, seeders: u32, origin: Option<&str>| {
        let mut o = row(&h(hash), "Avengers Endgame.2019.1080p.HDRip.X264.AC3-EVO");
        o.peers = Some(Peers { seeders, leechers: None });
        o.origin = origin.map(str::to_string);
        o
    };
    let runs = |hash: u8| {
        [
            fresh(&knaben(), vec![endgame(hash, 1105, Some("kickasstorrents"))]),
            fresh(&apibay(), vec![endgame(hash, 1, None)]),
        ]
    };
    let q = SearchQuery::new("avengers endgame");
    let terms = Terms::parse(&q.text);
    let (result, _, _) =
        assemble(&q, Profile::default(), &terms, &runs(0x37), 0, &Checks::off(), ArchiveOrg::On).unwrap();
    let release = &result.releases[0];
    assert_eq!(release.seeders, Some(1), "the lower count ranks, since one indexer often lists too many");
    assert_eq!(
        release.seeds,
        [
            SeedCount { indexer: "kickasstorrents".into(), seeders: 1105 },
            SeedCount { indexer: "apibay".into(), seeders: 1 },
        ]
    );
}

#[test]
fn a_cut_title_loses_to_the_whole_one() {
    let cut = row(&h(0xab), "Linux Command Line (Hands-On) Ubuntu Linux & Linux Scripting ...");
    let whole = row(&h(0xab), "Linux Command Line (Hands-On) Ubuntu Linux & Linux Scripting");
    let result = search(&SearchQuery::new("ubuntu"), &[fresh(&knaben(), vec![cut, whole])]);
    assert_eq!(names(&result), ["Linux Command Line (Hands-On) Ubuntu Linux & Linux Scripting"]);
}

#[test]
fn a_v2_listing_joins_the_hybrid_listing_of_the_same_torrent() {
    let (v1, v2) = (h(0x11), "22".repeat(32));
    let hybrid = Observation::new(
        Identity::Hash { hash: InfoHash::Hybrid { v1: [0x11; 20], v2: [0x22; 32] }, torrent_url: None },
        "ImageNet 2012",
    )
    .unwrap();
    let v2_only = row(&v2, "ImageNet 2012 train");

    let result =
        search(&SearchQuery::new("imagenet"), &[fresh(&archive(), vec![hybrid]), fresh(&knaben(), vec![v2_only])]);

    assert_eq!(result.releases.len(), 1);
    let release = &result.releases[0];
    assert_eq!(release.id.to_ref(), v1);
    assert_eq!(release.sources, ["archive.org", "knaben"]);
    assert_eq!(
        release.magnet.as_deref(),
        Some(format!("magnet:?xt=urn:btih:{v1}&xt=urn:btmh:1220{v2}&dn=ImageNet%202012%20train").as_str())
    );
}

#[test]
fn conflicting_hybrids_resolve_the_same_way_in_any_order() {
    let hybrid = |v1: u8| {
        let hash = InfoHash::Hybrid { v1: [v1; 20], v2: [0x22; 32] };
        Observation::new(Identity::Hash { hash, torrent_url: None }, "ImageNet 2012").unwrap()
    };
    let q = SearchQuery::new("imagenet");
    let ids = |rows: Vec<Observation>| -> Vec<(String, String)> {
        search(&q, &[fresh(&knaben(), rows)]).releases.into_iter().map(|r| (r.id.to_ref(), r.name)).collect()
    };
    let v2_only = || row(&"22".repeat(32), "ImageNet 2012 train");
    let one_way = ids(vec![hybrid(0x02), hybrid(0x01), v2_only()]);
    let other_way = ids(vec![v2_only(), hybrid(0x01), hybrid(0x02)]);
    assert_eq!(one_way, [(h(0x02), "ImageNet 2012".to_string()), (h(0x01), "ImageNet 2012 train".to_string())]);
    assert_eq!(other_way, one_way);
}

#[test]
fn private_links_stay_out_of_results_and_with_their_own_listing() {
    let torznab = source("tracker", 8, false, Privacy::Private);
    let mut public = row(&h(0x33), "Debian 13 netinst");
    public.trackers = vec!["udp://public.example:6969/announce".into()];
    public.info_url = Some("https://knaben.org/t/33".into());
    let mut private = row(&h(0x33), "Debian 13 netinst");
    private.trackers = vec!["https://private.example/announce?passkey=secret".into()];
    private.info_url = Some("https://private.example/details.php?id=33&passkey=secret".into());
    let mut private_only = Observation::new(
        Identity::Hash {
            hash: infohash(&h(0x44)).unwrap(),
            torrent_url: Some("http://127.0.0.1:9117/dl/x/?jackett_apikey=k3y".into()),
        },
        "Debian 13 DVD",
    )
    .unwrap();
    private_only.trackers = vec!["https://private.example/announce?passkey=secret".into()];
    private_only.info_url = Some("https://private.example/details.php?id=44&passkey=secret".into());
    let q = SearchQuery::new("debian 13");

    let (shown, linked, _) = assemble(
        &q,
        Profile::default(),
        &Terms::parse(&q.text),
        &[fresh(&knaben(), vec![public]), fresh(&torznab, vec![private, private_only])],
        0,
        &Checks::off(),
        ArchiveOrg::On,
    )
    .unwrap();

    let links = |releases: &[Release]| -> Vec<[Option<String>; 3]> {
        releases.iter().map(|r| [r.magnet.clone(), r.torrent_url.clone(), r.info_url.clone()]).collect()
    };
    let public_magnet = format!(
        "magnet:?xt=urn:btih:{}&dn=Debian%2013%20netinst&tr=udp%3A%2F%2Fpublic.example%3A6969%2Fannounce",
        h(0x33)
    );
    let public_info = Some("https://knaben.org/t/33".to_string());
    assert_eq!(
        links(&shown.releases),
        [
            [Some(format!("magnet:?xt=urn:btih:{}&dn=Debian%2013%20DVD", h(0x44))), None, None],
            [Some(public_magnet.clone()), None, public_info.clone()],
        ]
    );
    let linked: Vec<Release> = linked.into_iter().map(|(release, _)| release).collect();
    assert_eq!(
        links(&linked),
        [
            [
                Some(format!(
                    "magnet:?xt=urn:btih:{}&dn=Debian%2013%20DVD&tr=https%3A%2F%2Fprivate.example%2Fannounce%3Fpasskey%3Dsecret",
                    h(0x44)
                )),
                Some("http://127.0.0.1:9117/dl/x/?jackett_apikey=k3y".into()),
                Some("https://private.example/details.php?id=44&passkey=secret".into()),
            ],
            [Some(public_magnet), None, public_info],
        ]
    );
}

#[tokio::test]
async fn a_public_source_is_live_checked_with_its_trackers_and_keeps_them_shown() {
    let torznab = Arc::new(SourceMeta {
        name: "prowlarr".into(),
        authority: 8,
        lawful: false,
        tracker_privacy: Privacy::Public,
        links_secret: true,
    });
    let mut row = Observation::new(
        Identity::Hash {
            hash: infohash(&h(0x55)).unwrap(),
            torrent_url: Some("http://127.0.0.1:9696/1/api?apikey=k3y".into()),
        },
        "Debian 13 netinst",
    )
    .unwrap();
    row.trackers = vec!["http://127.0.0.1:9/announce".into()];
    let checks = Checks::new(1, crate::http::Http::new().unwrap());
    let q = SearchQuery::new("debian 13");

    let (shown, linked, _) = assemble(
        &q,
        Profile::default(),
        &Terms::parse(&q.text),
        &[fresh(&torznab, vec![row])],
        0,
        &checks,
        ArchiveOrg::On,
    )
    .unwrap();

    let release = &shown.releases[0];
    assert_eq!(release.torrent_url, None);
    assert!(release.magnet.as_deref().unwrap().contains("tr=http%3A%2F%2F127.0.0.1%3A9%2Fannounce"));
    let expected = vec!["http://127.0.0.1:9/announce".to_string()];
    assert_eq!(checks.started(), [(TorrentId::from_bytes([0x55; 20]), expected)]);
    assert!(linked[0].0.torrent_url.as_deref().unwrap().contains("apikey=k3y"));
    assert_eq!(linked[0].1.as_deref(), Some("prowlarr"));
}

#[test]
fn private_and_unknown_keyless_sources_hide_their_links() {
    for privacy in [Privacy::Private, Privacy::Unknown] {
        let torznab = source("tracker", 8, false, privacy);
        let mut row = Observation::new(
            Identity::Hash {
                hash: infohash(&h(0x44)).unwrap(),
                torrent_url: Some("http://127.0.0.1:9696/dl?id=7".into()),
            },
            "Debian 13 DVD",
        )
        .unwrap();
        row.info_url = Some("https://tracker.example/details.php?id=44".into());
        row.trackers = vec!["udp://private.example:6969/announce".into()];
        let q = SearchQuery::new("debian 13");

        let (shown, linked, _) = assemble(
            &q,
            Profile::default(),
            &Terms::parse(&q.text),
            &[fresh(&torznab, vec![row])],
            0,
            &Checks::off(),
            ArchiveOrg::On,
        )
        .unwrap();

        let release = &shown.releases[0];
        assert_eq!(release.torrent_url, None);
        assert_eq!(release.info_url, None);
        assert_eq!(release.magnet, Some(format!("magnet:?xt=urn:btih:{}&dn=Debian%2013%20DVD", h(0x44))));
        assert_eq!(linked[0].0.torrent_url.as_deref(), Some("http://127.0.0.1:9696/dl?id=7"));
        assert_eq!(linked[0].1.as_deref(), Some("tracker"));
    }
}

#[tokio::test]
async fn a_private_source_is_not_checked_and_an_unknown_one_gets_a_dht_only_check() {
    let private = source("private", 8, false, Privacy::Private);
    let unknown = source("unknown", 9, false, Privacy::Unknown);
    let mut unknown_row = row(&h(0x66), "Debian 13 netinst");
    unknown_row.trackers = vec!["http://127.0.0.1:9/announce".into()];
    let checks = Checks::new(5, crate::http::Http::new().unwrap());
    let q = SearchQuery::new("debian 13");

    assemble(
        &q,
        Profile::default(),
        &Terms::parse(&q.text),
        &[fresh(&private, vec![row(&h(0x65), "Debian 13 DVD")]), fresh(&unknown, vec![unknown_row])],
        0,
        &checks,
        ArchiveOrg::On,
    )
    .unwrap();

    let expected: Vec<(TorrentId, Vec<String>)> = vec![(TorrentId::from_bytes([0x66; 20]), Vec::new())];
    assert_eq!(checks.started(), expected);
}

#[tokio::test]
async fn lawful_private_and_locator_rows_are_uncheckable() {
    let mut lawful_row = row(&h(0x71), "Debian 13 netinst ISO");
    lawful_row.peers = Some(Peers { seeders: 20, leechers: None });
    let private = source("tracker", 8, false, Privacy::Private);
    let locator = Observation::new(
        Identity::Locator { torrent_url: "http://127.0.0.1:9117/dl/?path=x".into() },
        "Debian 13 netinst",
    )
    .unwrap();
    let checks = Checks::new(5, crate::http::Http::new().unwrap());
    let q = SearchQuery::new("debian 13");
    let (result, _, states) = assemble(
        &q,
        Profile::default(),
        &Terms::parse(&q.text),
        &[
            fresh(&archive(), vec![lawful_row]),
            fresh(&private, vec![row(&h(0x72), "Debian 13 DVD")]),
            fresh(&private, vec![locator]),
        ],
        0,
        &checks,
        ArchiveOrg::On,
    )
    .unwrap();
    assert_eq!(result.releases.len(), 3);
    for release in &result.releases {
        assert_eq!(states.get(&release.id).map(|info| info.state), Some(CheckState::Uncheckable), "{}", release.name);
    }
}

#[test]
fn a_resolved_locator_merges_into_its_torrent_with_its_trackers() {
    let hash = infohash(&h(0x77)).unwrap();
    let page = "https://tracker.example/t/1";
    let tracker = "udp://tracker.example:6969/announce";
    let mut locator = Observation::new(
        Identity::Locator { torrent_url: "http://127.0.0.1/dl?apikey=k3y".into() },
        "Night of the Living Dead 1968",
    )
    .unwrap();
    locator.info_url = Some(page.into());
    locator.own_page = true;
    locator.locator = Some(crate::locator::LocatorKey::canonical("tracker", page));
    locator.peers = Some(Peers { seeders: 30, leechers: None });
    let mut hashed = row(&h(0x77), "Night.of.the.Living.Dead.1968.1080p");
    hashed.peers = Some(Peers { seeders: 10, leechers: None });
    let torznab = source("tracker", 8, false, Privacy::Public);
    let locators = LocatorCache::default();
    locators.store(
        locator.locator.clone().unwrap(),
        Ok(Arc::new(ResolvedLocator { hash, trackers: vec![tracker.into()], bytes: None, magnet: None })),
    );
    let q = SearchQuery::new("night of the living dead");
    let (result, _, _) = assemble_using(
        &q,
        Profile::default(),
        &Terms::parse(&q.text),
        &[fresh(&knaben(), vec![hashed]), fresh(&torznab, vec![locator])],
        0,
        &Checks::off(),
        &locators,
        &SaturationBuckets::default(),
        ArchiveOrg::On,
    )
    .unwrap();

    assert_eq!(result.releases.len(), 1);
    assert_eq!(result.releases[0].id, ReleaseId::Torrent(hash.id()));
    assert_eq!(result.releases[0].sources, ["knaben", "tracker"]);
    assert!(result.releases[0].magnet.as_deref().unwrap().contains("tr=udp%3A%2F%2Ftracker.example%3A6969%2Fannounce"));
}

#[test]
fn locator_rows_get_a_stable_u_ref() {
    let url = "http://127.0.0.1:9117/dl/privatehd/?path=def";
    let locator = || Observation::new(Identity::Locator { torrent_url: url.into() }, "Ubuntu 26.04 LTS").unwrap();
    let torznab = source("tracker", 8, false, Privacy::Private);
    let q = SearchQuery::new("ubuntu");
    let (first, linked, _) = assemble(
        &q,
        Profile::default(),
        &Terms::parse(&q.text),
        &[fresh(&torznab, vec![locator()])],
        0,
        &Checks::off(),
        ArchiveOrg::On,
    )
    .unwrap();
    let again = search(&q, &[fresh(&torznab, vec![locator(), locator()])]);
    let digest: [u8; 20] = Sha1::digest(url.as_bytes()).into();
    assert_eq!(first.releases[0].id, ReleaseId::Locator(LocatorId::from_bytes(digest)));
    assert!(first.releases[0].id.to_ref().starts_with('u'));
    assert_eq!((first.releases[0].torrent_url.as_deref(), first.releases[0].magnet.as_deref()), (None, None));
    assert_eq!((linked[0].0.torrent_url.as_deref(), linked[0].1.as_deref()), (Some(url), Some("tracker")));
    assert_eq!(again.releases, first.releases);
}

#[test]
fn the_guard_drops_a_source_that_answered_another_question() {
    let terms = Terms::parse("ubuntu");
    let latest = vec![
        row(&h(1), "Some Movie 2026 1080p"),
        row(&h(2), "Another Show S01E01"),
        row(&h(3), "Ubuntu 24.04"),
        row(&h(4), "Album 2026 FLAC"),
    ];
    assert_eq!(vet(&terms, latest), Err(Failure::Irrelevant));

    let search_rows = vec![row(&h(1), "Ubuntu 24.04"), row(&h(2), "ubuntu-26.04-desktop"), row(&h(3), "Unrelated")];
    let kept: Vec<String> = vet(&terms, search_rows).unwrap().iter().map(|o| o.name().to_string()).collect();
    assert_eq!(kept, ["Ubuntu 24.04", "ubuntu-26.04-desktop"]);
}

fn films() -> Vec<Run> {
    let mut lawful = with(row(&h(0xa1), "Night of the Living Dead (1968)"), None, Some(5_000), Some(100));
    lawful.category = Some(Category::Video);
    let bluray = with(row(&h(0xb2), "Night of the Living Dead 1968 1080p BluRay"), Some(900), Some(4_000), Some(500));
    let remake = with(row(&h(0xc3), "Night of the Living Dead (1990)"), Some(5_000), Some(1_000), Some(300));
    let partial = with(row(&h(0xd4), "Living Dead Night Collection"), Some(10_000), Some(3_000), None);
    let mirror = with(row(&h(0xe5), "Night of the Living Dead 1968"), Some(900), Some(2_000), Some(500));
    vec![
        fresh(&archive(), vec![lawful]),
        fresh(&knaben(), vec![bluray, remake, partial]),
        fresh(&apibay(), vec![mirror]),
    ]
}

#[test]
fn ranks_relevance_before_popularity_then_lawful_seeders_extra_words() {
    let result = search(&SearchQuery::new("night of the living dead 1968"), &films());
    assert_eq!(
        names(&result),
        [
            "Night of the Living Dead (1968)",
            "Night of the Living Dead 1968",
            "Night of the Living Dead 1968 1080p BluRay",
            "Night of the Living Dead (1990)",
            "Living Dead Night Collection",
        ]
    );
}

const GB: u64 = 1_000_000_000;

fn remasters() -> Vec<Run> {
    let film = |byte, tags: &str, seeders, size| {
        let mut o =
            with(row(&h(byte), &format!("Night of the Living Dead 1968 {tags}")), Some(seeders), Some(size), None);
        o.category = Some(Category::Video);
        o
    };
    let mut lawful = with(row(&h(0x10), "Night of the Living Dead 1968 4K Remaster"), None, Some(58 * GB), None);
    lawful.category = Some(Category::Video);
    vec![
        fresh(&archive(), vec![lawful]),
        fresh(
            &knaben(),
            vec![
                film(0x11, "2160p UHD BluRay HDR10 x265", 500, 20 * GB),
                film(0x12, "2160p WEB x265", 300, 9 * GB),
                film(0x13, "1080p BluRay x264", 200, 8 * GB),
                film(0x14, "1080p WEB x265", 150, 2 * GB),
                film(0x15, "720p BluRay x264", 100, 1_500_000_000),
                film(0x16, "DVDRip", 80, 700_000_000),
                film(0x17, "Restored", 600, GB),
            ],
        ),
    ]
}

fn machine(locale: &str, display: Option<Display>, arch: Arch) -> Machine {
    Machine { os: Os::Macos, display, arch: Some(arch), language: Language::from_locale(locale) }
}

fn mac() -> Profile {
    let panel = Display { width: 3024, height: 1964, hdr: true };
    Profile { detected: Some(machine("en-IN", Some(panel), Arch::Arm64)), ..Profile::default() }
}

fn preferring(preferences: Preferences) -> Profile {
    Profile { preferences, ..Profile::default() }
}

fn ranked(profile: Profile) -> Vec<String> {
    let q = SearchQuery { profile, ..SearchQuery::new("night of the living dead 1968") };
    names(&search(&q, &remasters()))
        .iter()
        .map(|n| n.trim_start_matches("Night of the Living Dead 1968 ").to_string())
        .collect()
}

#[test]
fn without_a_profile_lawful_sources_then_seeders_lead() {
    assert_eq!(
        ranked(Profile::default()),
        [
            "4K Remaster",
            "Restored",
            "2160p UHD BluRay HDR10 x265",
            "2160p WEB x265",
            "1080p BluRay x264",
            "1080p WEB x265",
            "720p BluRay x264",
            "DVDRip",
        ]
    );
}

#[test]
fn a_screen_ranks_its_resolution_first_and_unknown_resolutions_last() {
    assert_eq!(
        ranked(mac()),
        [
            "4K Remaster",
            "1080p BluRay x264",
            "1080p WEB x265",
            "720p BluRay x264",
            "2160p UHD BluRay HDR10 x265",
            "2160p WEB x265",
            "DVDRip",
            "Restored",
        ]
    );
    let on = |screen| {
        ranked(Profile { preferences: Preferences { screen: Some(screen), ..Preferences::default() }, ..mac() })
    };
    assert_eq!(
        on(Screen::Tv4k),
        [
            "4K Remaster",
            "2160p UHD BluRay HDR10 x265",
            "2160p WEB x265",
            "1080p BluRay x264",
            "1080p WEB x265",
            "720p BluRay x264",
            "DVDRip",
            "Restored",
        ]
    );
    assert_eq!(
        on(Screen::Phone),
        [
            "4K Remaster",
            "720p BluRay x264",
            "DVDRip",
            "1080p BluRay x264",
            "1080p WEB x265",
            "2160p UHD BluRay HDR10 x265",
            "2160p WEB x265",
            "Restored",
        ]
    );
}

#[test]
fn an_sdr_display_ranks_hdr_after_everything_it_shows_well() {
    let monitor = Display { width: 1920, height: 1080, hdr: false };
    let linux = Profile { detected: Some(machine("en_US.UTF-8", Some(monitor), Arch::X86_64)), ..Profile::default() };
    assert_eq!(
        ranked(linux),
        [
            "4K Remaster",
            "1080p BluRay x264",
            "1080p WEB x265",
            "720p BluRay x264",
            "2160p WEB x265",
            "DVDRip",
            "Restored",
            "2160p UHD BluRay HDR10 x265",
        ]
    );
}

#[test]
fn a_size_cap_or_a_full_disk_ranks_what_fits_first_even_before_lawful_sources() {
    let expected = [
        "Restored",
        "1080p BluRay x264",
        "1080p WEB x265",
        "720p BluRay x264",
        "DVDRip",
        "4K Remaster",
        "2160p UHD BluRay HDR10 x265",
        "2160p WEB x265",
    ];
    assert_eq!(ranked(preferring(Preferences { max_size: Some(8 * GB), ..Preferences::default() })), expected);
    assert_eq!(ranked(Profile { room: Some(8 * GB), ..Profile::default() }), expected);
}

#[test]
fn a_player_ranks_what_it_may_not_play_last() {
    let for_player = |playback| ranked(preferring(Preferences { playback: Some(playback), ..Preferences::default() }));
    assert_eq!(for_player(Playback::HevcHdr), ranked(Profile::default()));
    assert_eq!(
        for_player(Playback::Hevc),
        [
            "4K Remaster",
            "Restored",
            "2160p WEB x265",
            "1080p BluRay x264",
            "1080p WEB x265",
            "720p BluRay x264",
            "DVDRip",
            "2160p UHD BluRay HDR10 x265",
        ]
    );
    assert_eq!(
        for_player(Playback::H264),
        [
            "4K Remaster",
            "Restored",
            "1080p BluRay x264",
            "720p BluRay x264",
            "DVDRip",
            "2160p UHD BluRay HDR10 x265",
            "2160p WEB x265",
            "1080p WEB x265",
        ]
    );
}

#[test]
fn every_preference_together_ranks_fit_then_lawful_then_screen() {
    let laptop = Preferences {
        screen: Some(Screen::Laptop),
        max_size: Some(2 * GB),
        playback: Some(Playback::H264),
        language: None,
    };
    assert_eq!(
        ranked(Profile { preferences: laptop, ..mac() }),
        [
            "720p BluRay x264",
            "DVDRip",
            "Restored",
            "4K Remaster",
            "1080p BluRay x264",
            "1080p WEB x265",
            "2160p UHD BluRay HDR10 x265",
            "2160p WEB x265",
        ]
    );
}

#[test]
fn a_tagged_trailer_ranks_after_the_film_on_a_screen() {
    let film = with(row(&h(0x20), "Night of the Living Dead 1968"), Some(40), Some(GB), None);
    let trailer = with(row(&h(0x21), "Night of the Living Dead 1968 Trailer HD 1080p"), Some(40), Some(GB / 10), None);
    let runs = [fresh(&knaben(), vec![trailer, film])];
    let ranked = |profile| {
        let q = SearchQuery { profile, ..SearchQuery::new("night of the living dead 1968") };
        names(&search(&q, &runs)).iter().map(|n| n.to_string()).collect::<Vec<_>>()
    };
    let film_first = ["Night of the Living Dead 1968", "Night of the Living Dead 1968 Trailer HD 1080p"];
    assert_eq!(ranked(Profile::default()), film_first);
    assert_eq!(ranked(mac()), film_first);
}

#[test]
fn a_screen_leaves_releases_that_are_not_video_to_seeders() {
    let mut episode = with(
        row(&h(0x50), "Celtics City S01E08 Chapter VIII Ubuntu 1080p AMZN WEB-DL DDP5 1 H 264-Kits"),
        Some(1),
        Some(4 * GB),
        None,
    );
    episode.category = Some(Category::Video);
    let iso = with(row(&h(0x51), "ubuntu-26.04-desktop-amd64.iso"), Some(143), Some(6 * GB), None);
    let runs = [fresh(&knaben(), vec![episode, iso])];
    let q = SearchQuery { profile: mac(), ..SearchQuery::new("ubuntu") };
    assert_eq!(
        names(&search(&q, &runs)),
        [
            "ubuntu-26.04-desktop-amd64.iso",
            "Celtics City S01E08 Chapter VIII Ubuntu 1080p AMZN WEB-DL DDP5 1 H 264-Kits"
        ]
    );
}

#[test]
fn the_machines_architecture_breaks_a_tie_before_seeders() {
    let runs = [fresh(
        &knaben(),
        vec![
            with(row(&h(0x30), "debian-13.7.0-amd64-netinst.iso"), Some(50), Some(GB), None),
            with(row(&h(0x31), "debian-13.7.0-arm64-netinst.iso"), Some(10), Some(GB), None),
            with(row(&h(0x32), "debian-13.7.0-source-netinst.iso"), Some(30), Some(GB), None),
        ],
    )];
    let ranked = |profile| {
        let q = SearchQuery { profile, ..SearchQuery::new("debian 13.7 netinst") };
        names(&search(&q, &runs)).iter().map(|n| n.to_string()).collect::<Vec<_>>()
    };
    let pc = Profile { detected: Some(machine("en", None, Arch::X86_64)), ..Profile::default() };
    assert_eq!(
        ranked(mac()),
        ["debian-13.7.0-arm64-netinst.iso", "debian-13.7.0-amd64-netinst.iso", "debian-13.7.0-source-netinst.iso"]
    );
    assert_eq!(
        ranked(pc),
        ["debian-13.7.0-amd64-netinst.iso", "debian-13.7.0-source-netinst.iso", "debian-13.7.0-arm64-netinst.iso"]
    );
    assert_eq!(
        ranked(Profile::default()),
        ["debian-13.7.0-amd64-netinst.iso", "debian-13.7.0-source-netinst.iso", "debian-13.7.0-arm64-netinst.iso"]
    );
}

#[test]
fn the_system_language_breaks_a_tie_before_seeders() {
    let runs = [fresh(
        &archive(),
        vec![
            with(row(&h(0x40), "Night Of The Living Dead ( 1968) Doblada Al Español FULL HD"), Some(9), None, None),
            with(row(&h(0x41), "Night Of The Living Dead ( 1968) English FULL HD"), Some(3), None, None),
        ],
    )];
    let ranked = |profile| {
        let q = SearchQuery { profile, ..SearchQuery::new("night of the living dead 1968") };
        names(&search(&q, &runs)).iter().map(|n| n.to_string()).collect::<Vec<_>>()
    };
    let english_first = [
        "Night Of The Living Dead ( 1968) English FULL HD",
        "Night Of The Living Dead ( 1968) Doblada Al Español FULL HD",
    ];
    let spanish_first = [english_first[1], english_first[0]];
    let mexico = Profile { detected: Some(machine("es-MX", None, Arch::Arm64)), ..Profile::default() };
    assert_eq!(ranked(mac()), english_first);
    assert_eq!(ranked(mexico), spanish_first);
    assert_eq!(ranked(Profile::default()), spanish_first);
}

#[test]
fn a_file_too_small_for_its_tag_ranks_as_untagged_on_a_screen() {
    let laptop = Preferences { screen: Some(Screen::Laptop), ..Preferences::default() };
    let ranked = |text: &str, rows: Vec<Observation>| {
        let q = SearchQuery { profile: preferring(laptop), ..SearchQuery::new(text) };
        names(&search(&q, &[fresh(&knaben(), rows)])).iter().map(|n| n.to_string()).collect::<Vec<_>>()
    };
    let sized = |byte, name, size| with(row(&h(byte), name), Some(40), Some(size), None);
    let clip = sized(0x22, "Night of the Living Dead |1968| WebRip US (HD 1080p)", 8_690_000);
    let film = sized(0x23, "Night of the Living Dead (1968)", GB);
    assert_eq!(
        ranked("night of the living dead 1968", vec![clip, film]),
        ["Night of the Living Dead (1968)", "Night of the Living Dead |1968| WebRip US (HD 1080p)"]
    );
    let episodes = vec![
        sized(0x24, "Bobs Burgers S16E03", 300_000_000),
        sized(0x25, "Bobs Burgers S16E03 1080p HEVC x265-MeGusta", 112_500_000),
        sized(0x26, "Bobs Burgers S16E03 720p WEB x265-MiNX", 81_400_000),
    ];
    assert_eq!(
        ranked("bobs burgers s16e03", episodes),
        [
            "Bobs Burgers S16E03 1080p HEVC x265-MeGusta",
            "Bobs Burgers S16E03 720p WEB x265-MiNX",
            "Bobs Burgers S16E03"
        ]
    );
}

#[test]
fn alternate_sorts_keep_the_same_tie_breaks() {
    let sorted = |sort| {
        let mut q = SearchQuery::new("night of the living dead 1968");
        q.sort = sort;
        names(&search(&q, &films())).into_iter().map(str::to_string).collect::<Vec<_>>()
    };
    assert_eq!(
        sorted(Sort::Seeds),
        [
            "Living Dead Night Collection",
            "Night of the Living Dead (1990)",
            "Night of the Living Dead 1968",
            "Night of the Living Dead 1968 1080p BluRay",
            "Night of the Living Dead (1968)",
        ]
    );
    assert_eq!(
        sorted(Sort::Size),
        [
            "Night of the Living Dead (1968)",
            "Night of the Living Dead 1968 1080p BluRay",
            "Living Dead Night Collection",
            "Night of the Living Dead 1968",
            "Night of the Living Dead (1990)",
        ]
    );
    assert_eq!(
        sorted(Sort::Age),
        [
            "Night of the Living Dead 1968",
            "Night of the Living Dead 1968 1080p BluRay",
            "Night of the Living Dead (1990)",
            "Night of the Living Dead (1968)",
            "Living Dead Night Collection",
        ]
    );
}

#[test]
fn filters_exclude_unknown_values_and_count_before_the_limit() {
    let mut q = SearchQuery::new("night of the living dead 1968");
    let mut runs = films();
    runs.push(fresh(
        &source("nyaa", 7, false, Privacy::Public),
        vec![with(row(&h(0xf6), "Night of the Living Dead 1968 REMUX"), Some(40), None, None)],
    ));

    q.max_size = Some(3_000);
    let small = search(&q, &runs);
    assert_eq!(
        names(&small),
        ["Night of the Living Dead 1968", "Night of the Living Dead (1990)", "Living Dead Night Collection"]
    );

    q.max_size = None;
    q.min_seeds = Some(1_000);
    q.limit = 1;
    let seeded = search(&q, &runs);
    assert_eq!(names(&seeded), ["Night of the Living Dead (1990)"]);
    assert_eq!(seeded.total, 2);

    q.min_seeds = None;
    q.limit = 10;
    q.category = Some(Category::Video);
    assert_eq!(names(&search(&q, &runs)), ["Night of the Living Dead (1968)"]);
}

#[test]
fn hides_adult_releases_without_eating_lookalike_titles() {
    let mut film = row(&h(0x01), "xXx (2002) 1080p BluRay");
    film.category = Some(Category::Video);
    let by_category = row(&h(0x02), "xXx 2002 scene pack").flag(Flag::Adult, true);
    let by_name = row(&h(0x03), "Brazzers xXx 2002");
    let show = row(&h(0x04), "Sex Education S04 1080p");
    let runs = [fresh(&knaben(), vec![film, by_category, by_name, show])];

    let hidden = search(&SearchQuery::new("xxx 2002 sex education"), &runs);
    assert_eq!(names(&hidden), ["xXx (2002) 1080p BluRay", "Sex Education S04 1080p"]);
    assert_eq!((hidden.total, hidden.hidden_adult), (2, 2));

    let mut q = SearchQuery::new("xxx 2002 sex education");
    q.adult = true;
    let shown = search(&q, &runs);
    let adult: Vec<&str> =
        shown.releases.iter().filter(|r| r.flags.contains(&Flag::Adult)).map(|r| r.name.as_str()).collect();
    assert_eq!(adult, ["Brazzers xXx 2002", "xXx 2002 scene pack"]);
    assert_eq!((shown.total, shown.hidden_adult), (4, 0));
}

#[test]
fn flags_camera_releases_from_any_listing_name() {
    let mut cam = row(&h(0x05), "Some Movie 2024 HDCAM x264");
    cam.category = Some(Category::Video);
    let result = search(&SearchQuery::new("some movie 2024"), &[fresh(&knaben(), vec![cam])]);
    assert_eq!(result.releases[0].flags, BTreeSet::from([Flag::Cam]));
}

#[test]
fn every_source_failing_is_an_error_not_an_empty_list() {
    let q = SearchQuery::new("ubuntu");
    let runs = [
        failed(&apibay(), Failure::Http(503)),
        failed(&knaben(), Failure::Timeout),
        failed(&archive(), Failure::Irrelevant),
    ];
    let err = assemble(&q, Profile::default(), &Terms::parse("ubuntu"), &runs, 6000, &Checks::off(), ArchiveOrg::On)
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::ProvidersUnavailable);
    assert_eq!(err.message, "all sources failed (archive.org, knaben, apibay)");
    assert_eq!(
        err.details,
        Some(Details::Sources(vec![
            SourceReport { source: "archive.org".into(), outcome: SourceOutcome::Irrelevant, elapsed_ms: 6000 },
            SourceReport { source: "knaben".into(), outcome: SourceOutcome::Timeout, elapsed_ms: 6000 },
            SourceReport { source: "apibay".into(), outcome: SourceOutcome::Http { status: 503 }, elapsed_ms: 6000 },
        ]))
    );
}

#[test]
fn one_empty_answer_is_a_successful_search_with_no_results() {
    let runs = [failed(&apibay(), Failure::Http(503)), fresh(&knaben(), Vec::new())];
    let result = search(&SearchQuery::new("zzqqxx"), &runs);
    assert_eq!(result.releases, []);
    assert_eq!(
        result.sources,
        [
            SourceReport { source: "knaben".into(), outcome: SourceOutcome::Ok { results: 0 }, elapsed_ms: 40 },
            SourceReport { source: "apibay".into(), outcome: SourceOutcome::Http { status: 503 }, elapsed_ms: 6000 },
        ]
    );
}

struct XorShift(u64);

impl XorShift {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n as u64) as usize
    }

    fn shuffle<T>(&mut self, items: &mut [T]) {
        for i in (1..items.len()).rev() {
            items.swap(i, self.below(i + 1));
        }
    }
}

fn crowded() -> Vec<(Arc<SourceMeta>, Vec<Observation>)> {
    let titles = [
        "Night of the Living Dead 1968",
        "Night of the Living Dead (1968) 1080p",
        "Night of the Living Dead 1990",
        "Living Dead",
        "Night of the Living Dead",
    ];
    let sources = [archive(), knaben(), apibay(), source("tracker", 8, false, Privacy::Private)];
    let mut by_source: Vec<(Arc<SourceMeta>, Vec<Observation>)> =
        sources.iter().map(|s| (s.clone(), Vec::new())).collect();
    for i in 0..60u32 {
        let id = u8::try_from(i % 23 + 1).unwrap();
        let mut o = row(&h(id), titles[i as usize % titles.len()]);
        o.peers = [None, Some(Peers { seeders: 10, leechers: Some(1) }), Some(Peers { seeders: 10, leechers: None })]
            [i as usize % 3];
        o.size = [None, Some(700), Some(700), Some(1400)][i as usize % 4];
        o.published = [None, Some(50), Some(50)][i as usize % 3];
        o.trackers = vec![format!("udp://t{}.example:80/announce", i % 5)];
        if i % 11 == 0 {
            o.identity = Identity::Locator { torrent_url: format!("https://example.org/{}.torrent", i % 2) };
        }
        by_source[i as usize % sources.len()].1.push(o);
    }
    let hybrid = Observation::new(
        Identity::Hash { hash: InfoHash::Hybrid { v1: [0x01; 20], v2: [0xfe; 32] }, torrent_url: None },
        "Night of the Living Dead 1968 hybrid",
    )
    .unwrap();
    by_source[0].1.push(hybrid);
    by_source[1].1.push(row(&"fe".repeat(32), "Night of the Living Dead 1968"));
    by_source
}

#[test]
fn a_thousand_shuffles_give_one_order() {
    let query = SearchQuery { limit: 100, ..SearchQuery::new("night of the living dead 1968") };
    let terms = Terms::parse(&query.text);
    let base = crowded();
    let runs_from = |groups: &[(Arc<SourceMeta>, Vec<Observation>)]| -> Vec<Run> {
        groups.iter().map(|(s, rows)| fresh(s, rows.clone())).collect()
    };
    let (expected, expected_linked, _) =
        assemble(&query, Profile::default(), &terms, &runs_from(&base), 0, &Checks::off(), ArchiveOrg::On).unwrap();
    assert_eq!(expected.releases.len(), 25);
    let hybrid = expected.releases.iter().find(|r| r.id.to_ref() == h(0x01)).unwrap();
    assert_eq!(hybrid.name, "Night of the Living Dead (1968) 1080p");
    assert_eq!(hybrid.sources, ["archive.org", "knaben", "apibay", "tracker"]);
    assert!(hybrid.magnet.as_deref().unwrap().contains(&format!("xt=urn:btmh:1220{}", "fe".repeat(32))));

    let mut rng = XorShift(0x9e37_79b9_7f4a_7c15);
    for _ in 0..1000 {
        let mut groups = base.clone();
        rng.shuffle(&mut groups);
        for (_, rows) in &mut groups {
            rng.shuffle(rows);
        }
        let (shuffled, linked, _) =
            assemble(&query, Profile::default(), &terms, &runs_from(&groups), 0, &Checks::off(), ArchiveOrg::On)
                .unwrap();
        assert_eq!(shuffled.releases, expected.releases);
        assert_eq!(linked, expected_linked);
        assert_eq!(shuffled.sources, expected.sources);
    }
}

fn night(namesakes: Namesakes, year: u16) -> Wanted {
    Wanted {
        name: "Night of the Living Dead".into(),
        year: Some(year),
        second_year: None,
        rival_years: Vec::new(),
        episode: None,
        namesakes,
        runtime: Some(std::time::Duration::from_secs(96 * 60)),
        season_episodes: None,
        countries: Default::default(),
        absolute: None,
        aliases: Vec::new(),
        anime: false,
        languages: Language::from_locale("en").into_iter().collect(),
    }
}

fn video(byte: u8, name: &str, seeders: Option<u32>, size: u64) -> Observation {
    let mut o = with(row(&h(byte), name), seeders, Some(size), None);
    o.category = Some(Category::Video);
    o
}

fn bluray() -> Observation {
    video(0x60, "Night.of.the.Living.Dead.1968.1080p.BluRay.x264-GRP", Some(120), 8 * GB)
}

fn dvdrip() -> Observation {
    video(0x62, "Night of the Living Dead 1968 DVDRip XviD", Some(3), 700_000_000)
}

fn for_title(wanted: &Wanted, profile: Profile) -> SearchQuery {
    SearchQuery { wanted: Some(wanted.clone()), profile, ..SearchQuery::new(wanted.queries()[0].clone()) }
}

fn played(wanted: &Wanted, profile: Profile, runs: &[Run]) -> Vec<String> {
    names(&search(&for_title(wanted, profile), runs)).iter().map(|n| n.to_string()).collect()
}

#[test]
fn a_cam_ranks_last_even_with_the_most_seeders() {
    let cam = video(0x61, "Night of the Living Dead 1968 HDCAM x264", Some(300), 1_400_000_000);
    let runs = [fresh(&knaben(), vec![cam, dvdrip(), bluray()])];
    assert_eq!(
        played(&night(Namesakes::Leading, 1968), Profile::default(), &runs),
        [
            "Night.of.the.Living.Dead.1968.1080p.BluRay.x264-GRP",
            "Night of the Living Dead 1968 DVDRip XviD",
            "Night of the Living Dead 1968 HDCAM x264",
        ]
    );
}

#[test]
fn a_release_known_to_have_no_seeders_is_dropped_outside_a_lawful_catalog() {
    let dead = video(0x63, "Night.of.the.Living.Dead.1968.720p.BluRay.x264", Some(0), 4 * GB);
    let lawful = video(0x64, "Night of the Living Dead (1968)", Some(0), 500_000_000);
    let runs = [fresh(&archive(), vec![lawful]), fresh(&knaben(), vec![dead, bluray()])];
    let result = search(&for_title(&night(Namesakes::Leading, 1968), Profile::default()), &runs);
    assert_eq!(
        names(&result),
        ["Night.of.the.Living.Dead.1968.1080p.BluRay.x264-GRP", "Night of the Living Dead (1968)"]
    );
    assert_eq!(result.total, 2);
}

#[test]
fn archive_org_without_seeders_counts_as_a_strong_swarm() {
    let lawful = video(0x64, "Night of the Living Dead (1968)", None, 1_200_000_000);
    let dead = video(0x6c, "Night Of The Living Dead ( 1968)", Some(0), 800_000_000);
    let yts = video(0x65, "Night of the Living Dead (1968) 1080p BRRip x264 -YTS", Some(232), 1_600_000_000);
    let runs = [fresh(&archive(), public(vec![dead, lawful])), fresh(&knaben(), vec![dvdrip(), yts])];
    assert_eq!(
        played(&night(Namesakes::Leading, 1968), Profile::default(), &runs),
        [
            "Night of the Living Dead (1968)",
            "Night of the Living Dead (1968) 1080p BRRip x264 -YTS",
            "Night of the Living Dead 1968 DVDRip XviD",
            "Night Of The Living Dead ( 1968)",
        ]
    );
}

#[test]
fn hevc_ranks_after_h264_for_a_player_that_may_not_play_it() {
    let hevc = video(0x66, "Night.of.the.Living.Dead.1968.1080p.BluRay.x265-RARBG", Some(200), 3 * GB);
    let runs = [fresh(&knaben(), vec![hevc, bluray()])];
    let for_player = |playback| {
        let profile = preferring(Preferences { playback: Some(playback), ..Preferences::default() });
        played(&night(Namesakes::Leading, 1968), profile, &runs)
    };
    assert_eq!(
        for_player(Playback::H264),
        [
            "Night.of.the.Living.Dead.1968.1080p.BluRay.x264-GRP",
            "Night.of.the.Living.Dead.1968.1080p.BluRay.x265-RARBG"
        ]
    );
    assert_eq!(
        for_player(Playback::Hevc),
        [
            "Night.of.the.Living.Dead.1968.1080p.BluRay.x265-RARBG",
            "Night.of.the.Living.Dead.1968.1080p.BluRay.x264-GRP"
        ]
    );
}

#[test]
fn a_remux_ranks_after_an_encode_in_its_band() {
    let remux = video(0x67, "Night.of.the.Living.Dead.1968.1080p.BluRay.REMUX.AVC.DTS-HD.MA-FGT", Some(150), 30 * GB);
    let runs = [fresh(&knaben(), vec![remux, bluray()])];
    let wanted = night(Namesakes::Leading, 1968);
    assert_eq!(
        played(&wanted, Profile::default(), &runs),
        [
            "Night.of.the.Living.Dead.1968.1080p.BluRay.x264-GRP",
            "Night.of.the.Living.Dead.1968.1080p.BluRay.REMUX.AVC.DTS-HD.MA-FGT",
        ]
    );
    let raw = SearchQuery { wanted: None, ..for_title(&wanted, Profile::default()) };
    assert_eq!(
        names(&search(&raw, &runs)),
        [
            "Night.of.the.Living.Dead.1968.1080p.BluRay.REMUX.AVC.DTS-HD.MA-FGT",
            "Night.of.the.Living.Dead.1968.1080p.BluRay.x264-GRP",
        ]
    );
}

fn watching_on(width: u32, height: u32, scale: f64) -> Profile {
    Profile { player: Player::Device(Viewer::measured(width, height, scale, Playback::Hevc)), ..mac() }
}

/// An archive.org item of Night of the Living Dead with its video files, as `(extension, size,
/// width, height)`.
fn archived(byte: u8, videos: &[(&str, u64, u32, u32)]) -> Observation {
    let mut o = video(byte, "Night of the Living Dead (1968)", None, videos.iter().map(|v| v.1).sum());
    o.videos = videos
        .iter()
        .map(|&(extension, size, width, height)| {
            let codec = match extension {
                "mp4" => Some(VideoCodec::Modern(Codec::H264)),
                "ogv" => Some(VideoCodec::Old),
                _ => None,
            };
            VideoFile { name: format!("night.{extension}"), size, width, height, codec, length: None }
        })
        .collect();
    o
}

#[test]
fn a_browser_ranks_archive_org_items_by_the_picture_of_the_file_it_would_open() {
    // The most downloaded item holds a 400x300 Ogg, which a browser cannot decode, and a 320x240 MP4.
    let theater = archived(
        0x70,
        &[("mov", 286_303_405, 320, 240), ("ogv", 469_976_138, 400, 300), ("mp4", 416_743_288, 320, 240)],
    );
    let dvd = archived(0x71, &[("mp4", 550_635_511, 854, 480)]);
    let restored = archived(0x72, &[("mp4", 1_902_907_166, 1024, 768)]);
    let narrow = archived(0x75, &[("mp4", 598_000_000, 720, 480), ("ogv", 420_000_000, 450, 300)]);
    let runs = [fresh(&archive(), vec![theater, narrow, dvd, restored])];
    let night = night(Namesakes::Leading, 1968);
    let order = |profile: Profile| {
        let result = search(&for_title(&night, profile), &runs);
        result.releases.iter().map(|r| r.id.to_ref()[..2].to_string()).collect::<Vec<_>>()
    };
    assert_eq!(order(watching_on(800, 600, 1.0)), ["71", "75", "70", "72"], "a headless browser's 800x600 screen");
    let here =
        Profile { player: Player::Browser { playback: Playback::Hevc, measured: None, decoders: None }, ..mac() };
    assert_eq!(order(here), ["72", "71", "75", "70"], "this Mac's 1080p display shows the 1024x768 picture best");
    assert_eq!(order(Profile { player: Player::External, ..mac() })[0], "72", "the player here opens the largest file");
}

#[test]
fn a_browser_plays_what_it_decodes_in_hardware_then_in_software_then_old_codecs() {
    let named = |byte: u8, codec: &str| {
        video(byte, &format!("Night.of.the.Living.Dead.1968.1080p.WEB.{codec}"), Some(40), 3 * GB)
    };
    let runs =
        [fresh(&knaben(), vec![named(0x80, "XviD"), named(0x81, "AV1"), named(0x82, "x265"), named(0x83, "x264")])];
    let night = night(Namesakes::Leading, 1968);
    let order = |profile: Profile| {
        let result = search(&for_title(&night, profile), &runs);
        result.releases.iter().map(|r| r.name.rsplit('.').next().unwrap().to_string()).collect::<Vec<_>>()
    };
    let reported = Decoders { h264: Decoding::Software, hevc: Decoding::Hardware, av1: Decoding::No };
    let browser = |decoders| Profile {
        player: Player::Browser { playback: Playback::HevcHdr, measured: None, decoders },
        ..mac()
    };
    assert_eq!(order(browser(Some(reported))), ["x265", "x264", "AV1", "XviD"]);
    assert_eq!(order(browser(None))[3], "XviD", "a browser that reported nothing still meets XviD last");
}

#[test]
fn a_browser_plays_an_mp4_before_an_ogg_with_the_same_picture() {
    let ogg = archived(0x73, &[("ogv", 500_000_000, 640, 480), ("mp4", 200_000_000, 320, 240)]);
    let mp4 = archived(0x74, &[("mp4", 500_000_000, 640, 480)]);
    let runs = [fresh(&archive(), vec![ogg, mp4])];
    let result = search(&for_title(&night(Namesakes::Leading, 1968), watching_on(1920, 1080, 1.0)), &runs);
    let order: Vec<String> = result.releases.iter().map(|r| r.id.to_ref()[..2].to_string()).collect();
    assert_eq!(order, ["74", "73"], "the Ogg's MP4 is too small to stand in for it");
}

#[test]
fn a_screen_limit_ranks_a_1080p_source_before_a_better_seeded_4k_one() {
    let uhd = "Night of the Living Dead (1968) 2160p BRRip x265 -YTS";
    let hd = "Night of the Living Dead (1968) 1080p BRRip x264 -YTS";
    let runs =
        [fresh(&knaben(), vec![video(0x93, uhd, Some(500), 10_000_000_000), video(0x94, hd, Some(4), 4_000_000_000)])];
    let limited = Profile {
        preferences: Preferences { screen: Some(Screen::Laptop), ..Preferences::default() },
        ..watching_on(3840, 2160, 1.0)
    };
    assert_eq!(played(&night(Namesakes::Leading, 1968), limited, &runs), [hd, uhd]);
}

#[test]
fn a_phone_plays_720p_first_a_4k_tv_2160p_and_this_mac_its_1080p() {
    let uhd = "Night of the Living Dead (1968) 2160p BRRip 5.1 10Bit x265 -YTS";
    let hd = "Night of the Living Dead (1968) 1080p BRRip x264 -YTS";
    let small = "Night Of The Living Dead 1968 720p BRRip x264-x0r";
    let runs = [fresh(
        &knaben(),
        vec![
            video(0x93, uhd, Some(50), 4_700_000_000),
            video(0x94, hd, Some(232), 1_600_000_000),
            video(0x92, small, Some(22), 1_700_000_000),
        ],
    )];
    let wanted = night(Namesakes::Leading, 1968);
    assert_eq!(played(&wanted, watching_on(1170, 2532, 3.0), &runs), [small, hd, uhd]);
    assert_eq!(played(&wanted, watching_on(3840, 2160, 1.0), &runs), [uhd, hd, small]);
    assert_eq!(played(&wanted, mac(), &runs), [hd, small, uhd]);
}

#[test]
fn an_in_band_copy_plays_before_an_off_band_remux_with_more_seeders() {
    let remux = "Night.of.the.Living.Dead.1968.1080p.BluRay.REMUX.AVC.DTS-HD.MA-FGT";
    let small = "Night Of The Living Dead 1968 720p BRRip x264-x0r";
    let runs =
        [fresh(&knaben(), vec![video(0x97, remux, Some(150), 20 * GB), video(0x98, small, Some(3), 1_700_000_000)])];
    let wanted = night(Namesakes::Leading, 1968);
    assert_eq!(played(&wanted, watching_on(1170, 2532, 3.0), &runs), [small, remux]);
    assert_eq!(played(&wanted, watching_on(3840, 2160, 1.0), &runs), [small, remux]);
    assert_eq!(played(&wanted, mac(), &runs), [small, remux]);
}

fn friday() -> Wanted {
    Wanted {
        name: "His Girl Friday".into(),
        year: Some(1940),
        second_year: None,
        rival_years: Vec::new(),
        episode: None,
        namesakes: Namesakes::None,
        runtime: Some(std::time::Duration::from_secs(92 * 60)),
        season_episodes: None,
        countries: Default::default(),
        absolute: None,
        aliases: Vec::new(),
        anime: false,
        languages: Language::from_locale("en").into_iter().collect(),
    }
}

#[test]
fn a_small_encode_that_streams_comfortably_is_in_band() {
    let criterion = "His Girl Friday (1940) Criterion + Extras (1080p BluRay x265 HEVC 10bit AAC 1.0";
    let runs = [fresh(
        &knaben(),
        vec![
            video(0x80, criterion, Some(31), 5_600_000_000),
            video(0x81, "His Girl Friday (1940) 1080p BRRip x264 -YTS", Some(54), 1_500_000_000),
        ],
    )];
    assert_eq!(
        played(&friday(), Profile::default(), &runs),
        ["His Girl Friday (1940) 1080p BRRip x264 -YTS", criterion]
    );
    let runs = [fresh(
        &knaben(),
        vec![
            video(0x92, "Night Of The Living Dead 1968 720p BRRip x264-x0r", Some(22), 1_700_000_000),
            video(0x93, "Night of the Living Dead (1968) 2160p BRRip 5.1 10Bit x265 -YTS", Some(80), 4_700_000_000),
            video(0x94, "Night of the Living Dead (1968) 1080p BRRip x264 -YTS", Some(232), 1_600_000_000),
        ],
    )];
    assert_eq!(
        played(&night(Namesakes::Leading, 1968), Profile::default(), &runs),
        [
            "Night of the Living Dead (1968) 1080p BRRip x264 -YTS",
            "Night of the Living Dead (1968) 2160p BRRip 5.1 10Bit x265 -YTS",
            "Night Of The Living Dead 1968 720p BRRip x264-x0r",
        ]
    );
}

#[test]
fn a_remux_that_fits_the_screen_plays_after_a_copy_that_streams() {
    let remux = "Night of the Living Dead (1968) 4K UHD Blu-ray Remux";
    let runs = [fresh(
        &archive(),
        public(vec![
            video(0x95, remux, None, 59 * GB),
            video(0x96, "Night of the Living Dead (1968)", None, 1_200_000_000),
        ]),
    )];
    let on_4k = preferring(Preferences { screen: Some(Screen::Tv4k), ..Preferences::default() });
    assert_eq!(played(&night(Namesakes::Leading, 1968), on_4k, &runs), ["Night of the Living Dead (1968)", remux]);
}

fn sintel() -> Wanted {
    Wanted {
        name: "Sintel".into(),
        year: Some(2010),
        second_year: None,
        rival_years: Vec::new(),
        episode: None,
        namesakes: Namesakes::None,
        runtime: Some(std::time::Duration::from_secs(15 * 60)),
        season_episodes: None,
        countries: Default::default(),
        absolute: None,
        aliases: Vec::new(),
        anime: false,
        languages: Language::from_locale("en").into_iter().collect(),
    }
}

#[test]
fn the_more_seeded_release_wins_a_tie_in_play_order() {
    let runs = [
        fresh(&knaben(), vec![video(0x82, "Sintel", Some(3), 500_000_000)]),
        fresh(&apibay(), vec![video(0x83, "Sintel.2010.HDRip.XviD.AC3-ViSiON", Some(1), 300_000_000)]),
    ];
    assert_eq!(played(&sintel(), Profile::default(), &runs), ["Sintel", "Sintel.2010.HDRip.XviD.AC3-ViSiON"]);
}

#[test]
fn a_trailer_is_not_the_film() {
    let runs = [fresh(
        &archive(),
        vec![
            video(0x84, "Night Of The Living Dead (1968) Trailer HD 1080p", None, 300_000_000),
            video(0x64, "Night of the Living Dead (1968)", None, 1_200_000_000),
        ],
    )];
    assert_eq!(
        played(&night(Namesakes::Leading, 1968), Profile::default(), &runs),
        ["Night of the Living Dead (1968)"]
    );
    let runs = [fresh(
        &archive(),
        vec![
            video(0x85, "His Girl Friday (1940) Trailer HD", None, 800_000_000),
            video(0x86, "His Girl Friday (1940)", None, 2_300_000_000),
        ],
    )];
    assert_eq!(played(&friday(), Profile::default(), &runs), ["His Girl Friday (1940)"]);
    let boys = Wanted {
        name: "Trailer Park Boys".into(),
        year: Some(2001),
        second_year: None,
        rival_years: Vec::new(),
        episode: Some(torrential_core::catalog::Episode { season: 1, episode: 1 }),
        namesakes: Namesakes::None,
        runtime: Some(std::time::Duration::from_secs(25 * 60)),
        season_episodes: Some(6),
        countries: Default::default(),
        absolute: None,
        aliases: Vec::new(),
        anime: false,
        languages: Language::from_locale("en").into_iter().collect(),
    };
    let runs = [fresh(&knaben(), vec![video(0x87, "Trailer.Park.Boys.S01E01.720p.WEB.x264", Some(40), 500_000_000)])];
    assert_eq!(played(&boys, Profile::default(), &runs), ["Trailer.Park.Boys.S01E01.720p.WEB.x264"]);
}

#[test]
fn a_plainly_named_release_plays_before_an_alternate_version() {
    let flesh = "Night of the Living Dead (1968) - The Flesh Harvest 4k re-sound design (2024)";
    let runs = [fresh(
        &archive(),
        public(vec![
            video(0x88, flesh, None, 15 * GB),
            video(0x89, "Night of the Living Dead (1968) [colorised, 4k, 60FPS]", None, 6_900_000_000),
            video(0x8a, "Night Of The Living Dead (1968) Synthwave Horror Cut", None, 1_900_000_000),
            video(0x8b, "Night Of The Living Dead 1968 Svengoolie", None, 2_700_000_000),
            video(0x8c, "Night Of The Living Dead (1968) Colorized", None, 1_200_000_000),
            video(0x64, "Night of the Living Dead (1968)", None, 1_200_000_000),
        ]),
    )];
    let screen = preferring(Preferences { screen: Some(Screen::Tv), ..Preferences::default() });
    assert_eq!(
        played(&night(Namesakes::Leading, 1968), screen, &runs),
        [
            "Night of the Living Dead (1968)",
            "Night Of The Living Dead 1968 Svengoolie",
            "Night Of The Living Dead (1968) Colorized",
            "Night Of The Living Dead (1968) Synthwave Horror Cut",
            "Night of the Living Dead (1968) [colorised, 4k, 60FPS]",
            flesh,
        ]
    );
}

#[test]
fn a_release_in_another_language_plays_after_the_original() {
    let english = Profile { detected: Some(machine("en-US", None, Arch::Arm64)), ..Profile::default() };
    let dub = "Night Of The Living Dead ( 1968) Doblada Al Español FULL HD";
    let runs = [
        fresh(&archive(), vec![video(0x8d, dub, None, 3_600_000_000)]),
        fresh(
            &knaben(),
            vec![
                video(0x8e, "Night of the Living Dead (1968) 1080p Ita Eng MIRCrew", Some(60), 2_200_000_000),
                video(0x8f, "Night of the Living Dead 1968 1080p BluRay x264-OFT", Some(300), 4_300_000_000),
            ],
        ),
    ];
    assert_eq!(
        played(&night(Namesakes::Leading, 1968), english.clone(), &runs),
        [
            "Night of the Living Dead 1968 1080p BluRay x264-OFT",
            "Night of the Living Dead (1968) 1080p Ita Eng MIRCrew",
            dub,
        ]
    );
    let runs = [fresh(
        &knaben(),
        vec![
            video(0x90, "Sintel.2010.720p.SWESUB.x264-SMS", Some(250), 400_000_000),
            video(0x91, "Sintel.2010.720p.WEB.H264-CLASSiCALHD", Some(80), 400_000_000),
        ],
    )];
    assert_eq!(
        played(&sintel(), english, &runs),
        ["Sintel.2010.720p.WEB.H264-CLASSiCALHD", "Sintel.2010.720p.SWESUB.x264-SMS"]
    );
}

#[test]
fn a_release_too_small_for_the_runtime_is_dropped_as_a_fake() {
    let fake = video(0x6a, "Night.of.the.Living.Dead.1968.1080p.WEB-DL.x264", Some(900), 150_000_000);
    let runs = [fresh(&knaben(), vec![fake, bluray()])];
    assert_eq!(
        played(&night(Namesakes::Leading, 1968), Profile::default(), &runs),
        ["Night.of.the.Living.Dead.1968.1080p.BluRay.x264-GRP"]
    );
}

#[test]
fn an_episode_ranks_before_its_season_pack() {
    let wanted = Wanted {
        name: "Breaking Bad".into(),
        year: Some(2008),
        second_year: None,
        rival_years: Vec::new(),
        episode: Some(torrential_core::catalog::Episode { season: 3, episode: 5 }),
        namesakes: Namesakes::None,
        runtime: Some(std::time::Duration::from_secs(47 * 60)),
        season_episodes: Some(13),
        countries: Default::default(),
        absolute: None,
        aliases: Vec::new(),
        anime: false,
        languages: Language::from_locale("en").into_iter().collect(),
    };
    let runs = [fresh(
        &knaben(),
        vec![
            video(0x70, "Breaking.Bad.S03.1080p.BluRay.x264-ROVERS", Some(300), 19_500_000_000),
            video(0x71, "Breaking.Bad.S03E05.1080p.WEB-DL.DD5.1.H.264", Some(60), 1_600_000_000),
            video(0x72, "Breaking.Bad.S01-S05.1080p.BluRay.x265", Some(900), 60 * GB),
            video(0x73, "Breaking.Bad.The.Complete.Series.720p.BluRay", Some(200), 40 * GB),
            video(0x74, "Breaking.Bad.S03E06.1080p.WEB-DL.DD5.1.H.264", Some(80), 1_600_000_000),
        ],
    )];
    let result = search(&for_title(&wanted, Profile::default()), &runs);
    let spans: Vec<(&str, String)> =
        result.releases.iter().map(|r| (r.name.as_str(), r.span.map(|s| s.to_string()).unwrap_or_default())).collect();
    assert_eq!(
        spans,
        [
            ("Breaking.Bad.S03E05.1080p.WEB-DL.DD5.1.H.264", "s3e5".to_string()),
            ("Breaking.Bad.S03.1080p.BluRay.x264-ROVERS", "s3".to_string()),
            ("Breaking.Bad.S01-S05.1080p.BluRay.x265", "s1-5".to_string()),
            ("Breaking.Bad.The.Complete.Series.720p.BluRay", "complete".to_string()),
        ]
    );

    let scarce = [fresh(
        &knaben(),
        vec![
            video(0x70, "Breaking.Bad.S03.1080p.BluRay.x264-ROVERS", Some(300), 19_500_000_000),
            video(0x71, "Breaking.Bad.S03E05.1080p.WEB-DL.DD5.1.H.264", Some(3), 1_600_000_000),
        ],
    )];
    let first = search(&for_title(&wanted, Profile::default()), &scarce).releases[0].name.clone();
    assert_eq!(first, "Breaking.Bad.S03.1080p.BluRay.x264-ROVERS", "a healthy pack beats a scarce episode");
}

#[test]
fn a_remake_with_another_year_is_absent() {
    let remake = video(0x68, "Night of the Living Dead (1990) 1080p BluRay", Some(500), 9 * GB);
    let dated = video(0x65, "Night Of The Living Dead 1968 720p BRRip x264-x0r", Some(22), 1_700_000_000);
    let yearless = video(0x6b, "night_of_the_living_dead", None, 1_100_000_000);
    let runs = [fresh(&archive(), public(vec![yearless])), fresh(&knaben(), vec![remake, dated])];
    assert_eq!(
        played(&night(Namesakes::Leading, 1968), Profile::default(), &runs),
        ["Night Of The Living Dead 1968 720p BRRip x264-x0r", "night_of_the_living_dead"],
        "beside a namesake, a release that names the year leads a lawful one that does not"
    );
    assert_eq!(
        played(&night(Namesakes::None, 1968), Profile::default(), &runs),
        ["night_of_the_living_dead", "Night Of The Living Dead 1968 720p BRRip x264-x0r"],
        "without one, the lawful source leads"
    );
    assert_eq!(
        played(&night(Namesakes::Shadowed, 1990), Profile::default(), &runs),
        ["Night of the Living Dead (1990) 1080p BluRay"]
    );
}

#[test]
fn a_search_without_a_wanted_title_ranks_and_writes_as_before() {
    let remake = video(0x68, "Night of the Living Dead (1990) 1080p BluRay", Some(500), 9 * GB);
    let cam = video(0x61, "Night of the Living Dead 1968 HDCAM x264", Some(300), 1_400_000_000);
    let runs = [fresh(&knaben(), vec![remake, cam, dvdrip(), bluray()])];
    let result = search(&SearchQuery::new("night of the living dead 1968"), &runs);
    assert_eq!(
        names(&result),
        [
            "Night of the Living Dead 1968 HDCAM x264",
            "Night.of.the.Living.Dead.1968.1080p.BluRay.x264-GRP",
            "Night of the Living Dead 1968 DVDRip XviD",
            "Night of the Living Dead (1990) 1080p BluRay",
        ]
    );
    assert!(result.releases.iter().all(|r| r.span.is_none()));
}

#[test]
fn each_source_reports_once_over_a_titles_queries() {
    let yearless = video(0x69, "Night.of.the.Living.Dead.1080p.WEB-DL", Some(400), 3 * GB);
    let fair = video(0x65, "Night Of The Living Dead 1968 720p BRRip x264", Some(22), 1_200_000_000);
    let runs = [
        fresh(&knaben(), vec![bluray()]),
        fresh(&knaben(), vec![bluray(), yearless]),
        failed(&apibay(), Failure::Timeout),
        fresh(&apibay(), vec![fair]),
        failed(&archive(), Failure::Http(503)),
        failed(&archive(), Failure::Timeout),
    ];
    let result = search(&for_title(&night(Namesakes::Leading, 1968), Profile::default()), &runs);
    assert_eq!(
        result.sources,
        [
            SourceReport {
                source: "archive.org".into(),
                outcome: SourceOutcome::Http { status: 503 },
                elapsed_ms: 6000
            },
            SourceReport { source: "knaben".into(), outcome: SourceOutcome::Ok { results: 3 }, elapsed_ms: 40 },
            SourceReport { source: "apibay".into(), outcome: SourceOutcome::Ok { results: 1 }, elapsed_ms: 6000 },
        ]
    );
    let listed: Vec<(&str, &[String])> = result.releases.iter().map(|r| (r.name.as_str(), &r.sources[..])).collect();
    let knaben = ["knaben".to_string()];
    let apibay = ["apibay".to_string()];
    assert_eq!(
        listed,
        [
            ("Night.of.the.Living.Dead.1968.1080p.BluRay.x264-GRP", &knaben[..]),
            ("Night Of The Living Dead 1968 720p BRRip x264", &apibay[..]),
            ("Night.of.the.Living.Dead.1080p.WEB-DL", &knaben[..]),
        ]
    );
}

#[test]
fn live_counts_rank_in_place_of_the_indexers_unless_no_swarm_answered() {
    let film = |hash: u8, seeders: u32| {
        let mut o = row(&h(hash), &format!("Avengers Endgame 2019 1080p {hash}"));
        o.peers = Some(Peers { seeders, leechers: None });
        o
    };
    let runs = [fresh(&knaben(), vec![film(0x37, 1105), film(0xeb, 15), film(0x01, 40)])];
    let q = SearchQuery { sort: Sort::Seeds, ..SearchQuery::new("avengers endgame") };
    let id = |hash: u8| TorrentId::from_bytes([hash; 20]);
    let ranked = |checks: &Checks| {
        let (result, _, states) =
            assemble(&q, Profile::default(), &Terms::parse(&q.text), &runs, 0, checks, ArchiveOrg::On).unwrap();
        let rows = result.releases.iter().map(|r| (r.seeders, r.live)).collect::<Vec<_>>();
        let states = result.releases.iter().map(|r| states[&r.id].state).collect::<Vec<_>>();
        (rows, states)
    };

    let checks = Checks::off();
    checks.taken(id(0x37), Live::Trackers { seeders: 1, leechers: 0 });
    checks.taken(id(0xeb), Live::Trackers { seeders: 12, leechers: 3 });
    checks.taken(id(0x01), Live::Unreachable);
    assert_eq!(
        ranked(&checks),
        (
            [
                (Some(40), Some(Live::Unreachable)),
                (Some(12), Some(Live::Trackers { seeders: 12, leechers: 3 })),
                (Some(1), Some(Live::Trackers { seeders: 1, leechers: 0 })),
            ]
            .to_vec(),
            vec![CheckState::Unreachable, CheckState::Positive, CheckState::Positive],
        )
    );

    let offline = Checks::off();
    for hash in [0x37, 0xeb, 0x01] {
        offline.taken(id(hash), Live::Unreachable);
    }
    assert_eq!(
        ranked(&offline),
        ([(Some(1105), None), (Some(40), None), (Some(15), None)].to_vec(), vec![CheckState::Unreachable; 3],),
        "with no swarm answered, indexer counts rank as before and unreachable stays checked"
    );
}

fn limetorrents() -> Arc<SourceMeta> {
    source("limetorrents", 100, false, Privacy::Private)
}

fn lime(page: u8, token: &str, seeders: u32) -> Observation {
    let torrent_url = format!("http://127.0.0.1:9117/dl/limetorrents/?jackett_apikey=k3y&path={token}");
    let mut o = Observation::new(Identity::Locator { torrent_url }, "Avengers Endgame 2019 1080p WEBRip x264").unwrap();
    o.info_url = Some(format!("https://www.limetorrents.lol/torrent-{page}.html"));
    o.own_page = true;
    o.peers = Some(Peers { seeders, leechers: None });
    o.category = Some(Category::Video);
    o.size = Some(3 * GB);
    o.origin = Some("limetorrents".into());
    o
}

#[test]
fn a_listing_without_a_hash_is_one_release_across_a_titles_queries() {
    let runs =
        [fresh(&limetorrents(), vec![lime(1, "CfDJ8a", 448)]), fresh(&limetorrents(), vec![lime(1, "CfDJ8b", 448)])];
    let result = search(&for_title(&endgame(), Profile::default()), &runs);
    assert_eq!(result.releases.len(), 1);
}

#[test]
fn a_listing_without_a_hash_ranks_as_unknown_once_swarms_are_counted() {
    let verified = video(0x37, "Avengers Endgame 2019 1080p BluRay x264-GRP", Some(30), 3 * GB);
    let runs = [fresh(&limetorrents(), vec![lime(1, "CfDJ8a", 448)]), fresh(&knaben(), vec![verified])];
    let query = for_title(&endgame(), Profile::default());
    let ranked = |checks: &Checks| {
        let (result, _, _) =
            assemble(&query, Profile::default(), &Terms::parse(&query.text), &runs, 0, checks, ArchiveOrg::On).unwrap();
        result.releases.iter().map(|r| (r.seeders, r.swarm)).collect::<Vec<_>>()
    };

    let checks = Checks::off();
    checks.taken(TorrentId::from_bytes([0x37; 20]), Live::Trackers { seeders: 12, leechers: 3 });
    assert_eq!(ranked(&checks), [(Some(12), Some(Swarm::Weak)), (Some(448), Some(Swarm::Unknown))]);

    let offline = Checks::off();
    offline.taken(TorrentId::from_bytes([0x37; 20]), Live::Unreachable);
    assert_eq!(
        ranked(&offline),
        [(Some(448), Some(Swarm::Strong)), (Some(30), Some(Swarm::Strong))],
        "with no swarm counted, the indexers' counts stand"
    );
}

fn linked(name: &str, link: &str, page: Option<&str>) -> Observation {
    let mut o = Observation::new(Identity::Locator { torrent_url: link.into() }, name).unwrap();
    o.info_url = page.map(str::to_string);
    o
}

#[test]
fn a_page_names_a_row_without_a_hash_only_when_the_row_is_alone_on_it() {
    let mut listing = vec![
        linked("ubuntu-26.04-desktop-amd64.iso", "https://example.org/a.torrent", Some("https://example.org/")),
        linked("ubuntu-26.04-server-amd64.iso", "https://example.org/b.torrent", Some("https://example.org/")),
        linked("ubuntu-26.04-netboot.tar.gz", "https://example.org/c.torrent", None),
        linked("ubuntu-26.04-wsl.tar.gz", "https://example.org/d.torrent", Some("https://example.org/wsl")),
    ];
    crate::observation::own_pages(&mut listing);
    assert_eq!(listing.iter().map(|o| o.own_page).collect::<Vec<_>>(), [false, false, false, true]);
    let result = search(&SearchQuery::new("ubuntu"), &[fresh(&knaben(), listing)]);
    assert_eq!(result.releases.len(), 4, "a shared page joins nothing");
}

#[test]
fn rows_without_a_hash_on_one_page_are_one_release_whatever_lists_them() {
    let page = "https://www.limetorrents.fun/The-Avengers-2012-DVDRIP-Jaybob-torrent-2209900.html";
    let answer = |link: &str| {
        let mut rows = vec![linked("The Avengers 2012 DVDRIP Jaybob", link, Some(page))];
        crate::observation::own_pages(&mut rows);
        rows
    };
    let indexer = source("some-indexer", 101, false, Privacy::Private);
    let result = search(
        &SearchQuery::new("avengers"),
        &[
            fresh(&knaben(), answer("https://knaben.org/live/dl/limetorrents/?path=CfDJ8a")),
            fresh(&limetorrents(), answer("http://127.0.0.1:9696/4/download?link=RDdrZzBF")),
            fresh(&indexer, answer("https://indexer.example/get/77?token=x1")),
            fresh(&indexer, answer("https://indexer.example/get/77?token=x2")),
        ],
    );
    assert_eq!(result.releases.len(), 1);
    assert_eq!(result.releases[0].sources, ["knaben", "limetorrents", "some-indexer"]);
}

fn endgame() -> Wanted {
    Wanted {
        name: "Avengers: Endgame".into(),
        year: Some(2019),
        second_year: None,
        rival_years: Vec::new(),
        episode: None,
        namesakes: Namesakes::None,
        runtime: Some(std::time::Duration::from_secs(181 * 60)),
        season_episodes: None,
        countries: Default::default(),
        absolute: None,
        aliases: Vec::new(),
        anime: false,
        languages: Language::from_locale("en").into_iter().collect(),
    }
}

/// An archive.org item of `name`, in `collections`, whose list of files came with a video of
/// `minutes`, or with no video.
fn item(byte: u8, name: &str, collections: &[&str], minutes: Option<u64>) -> Observation {
    let mut o = video(byte, name, None, 4 * GB);
    o.item = Some(crate::observation::Item {
        collections: collections.iter().map(|c| c.to_string()).collect(),
        year: None,
        listed: true,
    });
    o.videos = minutes
        .map(|minutes| VideoFile {
            name: "film.mp4".into(),
            size: 4 * GB,
            width: 1280,
            height: 720,
            codec: None,
            length: Some(std::time::Duration::from_secs(minutes * 60)),
        })
        .into_iter()
        .collect();
    o
}

fn archive_runs() -> [Run; 2] {
    let items = vec![
        item(0xa1, "Avengers: Endgame (uSer395x)", &["opensource_movies"], None),
        item(0xa2, "Avengers Endgame", &["roosterteetharchive", "podcasts"], Some(129)),
        item(0xa3, "avengers-endgame", &["opensource_movies"], Some(11)),
        item(0xa4, "Avengers Endgame 2019 Interview", &["opensource_movies"], Some(190)),
        item(0xa5, "Avengers Endgame 2019", &["opensource_movies"], Some(181)),
    ];
    let yts = video(0xa6, "Avengers Endgame (2019) 1080p BRRip x264 -YTS", Some(822), 3 * GB);
    [fresh(&archive(), items), fresh(&knaben(), vec![yts])]
}

#[test]
fn archive_org_items_that_are_not_the_film_rank_last_and_say_why() {
    let query = for_title(&endgame(), Profile::default());
    let (result, _, _) = assemble(
        &query,
        Profile::default(),
        &Terms::parse(&query.text),
        &archive_runs(),
        0,
        &Checks::off(),
        ArchiveOrg::Last,
    )
    .unwrap();
    let mut why: Vec<(&str, Option<(&str, bool)>)> = result
        .releases
        .iter()
        .map(|r| (r.name.as_str(), r.demoted.as_ref().map(|d| (d.why.as_str(), d.rejected))))
        .collect();
    let last = "archive.org: not in the public domain, so it ranks after the torrents";
    assert_eq!(
        why[..2],
        [("Avengers Endgame (2019) 1080p BRRip x264 -YTS", None), ("Avengers Endgame 2019", Some((last, false)))]
    );
    why[2..].sort();
    assert_eq!(
        why[2..],
        [
            ("Avengers Endgame", Some(("archive.org: filed under podcasts", true))),
            ("Avengers Endgame 2019 Interview", Some(("archive.org: its name says interview", true))),
            ("Avengers: Endgame (uSer395x)", Some(("archive.org: it holds no video file", true))),
            ("avengers-endgame", Some(("archive.org: 11 min, expected 181", true))),
        ],
        "an item that is likely not the film goes after every other"
    );
}

#[tokio::test]
async fn unverified_counts_are_capped_and_rank_just_below_verified_ones() {
    let checks = Checks::new(5, crate::http::Http::new().unwrap());
    let id = |hash: u8| TorrentId::from_bytes([hash; 20]);
    let raw = video(0x81, "Night.of.the.Living.Dead.1968.1080p.BluRay.x264", Some(100), 3 * GB);
    let verified = video(0x82, "Night.of.the.Living.Dead.1968.1080p.BluRay.x264", Some(8), 3 * GB);
    let zero = video(0x83, "Night.of.the.Living.Dead.1968.1080p.BluRay.x264", Some(100), 3 * GB);
    checks.taken(id(0x82), Live::Trackers { seeders: 30, leechers: 3 });
    checks.taken(id(0x83), Live::Trackers { seeders: 0, leechers: 5 });
    let q = for_title(&night(Namesakes::Leading, 1968), Profile::default());
    let (result, _, states) = assemble(
        &q,
        Profile::default(),
        &Terms::parse(&q.text),
        &[fresh(&knaben(), vec![raw, verified, zero])],
        0,
        &checks,
        ArchiveOrg::On,
    )
    .unwrap();
    let order: Vec<u8> = result
        .releases
        .iter()
        .map(|r| match r.id {
            ReleaseId::Torrent(id) => *id.as_bytes().first().unwrap(),
            ReleaseId::Locator(_) => 0,
        })
        .collect();
    assert_eq!(order, [0x82, 0x81, 0x83], "verified Fair, unverified capped Fair, checked zero low tier");
    let info = |hash: u8| states[&ReleaseId::Torrent(id(hash))];
    assert!(info(0x82).verified && info(0x82).state == CheckState::Positive);
    assert!(!info(0x81).verified, "an unchecked indexer count is unverified");
    assert_eq!(info(0x81).state, CheckState::Counting);
    assert!(info(0x83).verified, "zero-with-leechers is a fresh checked dead observation");
    let swarm = |hash: u8| result.releases.iter().find(|r| r.id == ReleaseId::Torrent(id(hash))).unwrap().swarm;
    assert_eq!((swarm(0x82), swarm(0x81), swarm(0x83)), (Some(Swarm::Strong), Some(Swarm::Fair), Some(Swarm::Unknown)));
}

#[tokio::test]
async fn live_evidence_outranks_indexer_counts_in_order() {
    let checks = Checks::new(5, crate::http::Http::new().unwrap());
    let id = |hash: u8| TorrentId::from_bytes([hash; 20]);
    let row = |hash: u8| video(hash, "Night.of.the.Living.Dead.1968.1080p.BluRay.x264", Some(1), 3 * GB);
    let tracker = row(0x91);
    let dht = row(0x92);
    let mut indexer = row(0x93);
    indexer.peers = Some(Peers { seeders: 5000, leechers: None });
    let mut no_evidence = row(0x94);
    no_evidence.peers = Some(Peers { seeders: 5000, leechers: None });
    checks.taken(id(0x91), Live::Trackers { seeders: 60, leechers: 3 });
    checks.taken(id(0x92), Live::Dht { peers: 60 });
    checks.taken(id(0x94), Live::Trackers { seeders: 0, leechers: 0 });
    let q = for_title(&night(Namesakes::Leading, 1968), Profile::default());
    let (result, _, states) = assemble(
        &q,
        Profile::default(),
        &Terms::parse(&q.text),
        &[fresh(&knaben(), vec![tracker, dht, indexer, no_evidence])],
        0,
        &checks,
        ArchiveOrg::On,
    )
    .unwrap();
    let order: Vec<u8> = result
        .releases
        .iter()
        .map(|r| match r.id {
            ReleaseId::Torrent(id) => *id.as_bytes().first().unwrap(),
            ReleaseId::Locator(_) => 0,
        })
        .collect();
    assert_eq!(order, [0x91, 0x92, 0x93, 0x94], "tracker, DHT, indexer, then no evidence");
    let by_hash = |hash: u8| result.releases.iter().find(|r| r.id == ReleaseId::Torrent(id(hash))).unwrap();
    assert_eq!(
        (by_hash(0x91).seeders, by_hash(0x92).seeders, by_hash(0x93).seeders, by_hash(0x94).seeders),
        (Some(60), Some(60), Some(5000), Some(5000))
    );
    assert!(states[&ReleaseId::Torrent(id(0x91))].verified);
    assert!(states[&ReleaseId::Torrent(id(0x92))].verified);
    assert!(!states[&ReleaseId::Torrent(id(0x93))].verified);
    assert!(!states[&ReleaseId::Torrent(id(0x94))].verified, "(0, 0) is no evidence");
    assert_eq!(states[&ReleaseId::Torrent(id(0x94))].state, CheckState::Unreachable);
}

#[tokio::test(start_paused = true)]
async fn a_stale_live_count_is_not_trusted_and_is_rechecked() {
    let checks = Checks::new(5, crate::http::Http::new().unwrap());
    let id = TorrentId::from_bytes([0x95; 20]);
    let row = video(0x95, "Night.of.the.Living.Dead.1968.1080p.BluRay.x264", Some(300), 3 * GB);
    checks.taken(id, Live::Trackers { seeders: 300, leechers: 0 });
    tokio::time::advance(std::time::Duration::from_secs(61 * 60)).await;
    let q = for_title(&night(Namesakes::Leading, 1968), Profile::default());
    let (result, _, states) = assemble(
        &q,
        Profile::default(),
        &Terms::parse(&q.text),
        &[fresh(&knaben(), vec![row])],
        0,
        &checks,
        ArchiveOrg::On,
    )
    .unwrap();
    assert_eq!(result.releases[0].live, None);
    let info = states[&ReleaseId::Torrent(id)];
    assert!(!info.verified);
    assert_eq!(info.state, CheckState::Counting);
    assert!(checks.started().iter().any(|(seen, _)| *seen == id), "the scheduler checks a stale count again");
}

#[test]
fn a_swarm_bucket_holds_its_edge_between_refreshes() {
    let id = |hash: u8| TorrentId::from_bytes([hash; 20]);
    let checks = Checks::off();
    let buckets = SaturationBuckets::default();
    let better = video(0x91, "Night.of.the.Living.Dead.1968.1080p.BluRay.x264", Some(1), 3 * GB);
    let worse = video(0x90, "Night.of.the.Living.Dead.1080p.BluRay.x264", Some(1), 3 * GB);
    let wanted = night(Namesakes::Leading, 1968);
    let q = for_title(&wanted, Profile::default());
    let order = || -> Vec<u8> {
        let (result, _, _) = assemble_using(
            &q,
            Profile::default(),
            &Terms::parse(&q.text),
            &[fresh(&knaben(), vec![better.clone(), worse.clone()])],
            0,
            &checks,
            &LocatorCache::default(),
            &buckets,
            ArchiveOrg::On,
        )
        .unwrap();
        result
            .releases
            .iter()
            .map(|r| match r.id {
                ReleaseId::Torrent(id) => *id.as_bytes().first().unwrap(),
                ReleaseId::Locator(_) => 0,
            })
            .collect()
    };
    checks.taken(id(0x91), Live::Trackers { seeders: 18, leechers: 0 });
    checks.taken(id(0x90), Live::Trackers { seeders: 30, leechers: 0 });
    assert_eq!(order(), [0x90, 0x91]);
    checks.taken(id(0x91), Live::Trackers { seeders: 22, leechers: 0 });
    assert_eq!(order(), [0x90, 0x91], "crossing the edge does not flip the order yet");
    checks.taken(id(0x91), Live::Trackers { seeders: 27, leechers: 0 });
    assert_eq!(order(), [0x91, 0x90], "a clear margin past the edge moves the bucket");
}

#[tokio::test]
async fn lawful_private_unreachable_and_checks_off_evidence() {
    let q = for_title(&night(Namesakes::Leading, 1968), Profile::default());
    let terms = Terms::parse(&q.text);
    let id = |hash: u8| TorrentId::from_bytes([hash; 20]);
    let private = source("private", 8, false, Privacy::Private);
    let mut lawful_row = video(0x71, "Night of the Living Dead (1968)", None, 2 * GB);
    lawful_row.flags.insert(Flag::PublicDomain);
    let private_row = video(0x72, "Night.of.the.Living.Dead.1968.1080p.BluRay.x264", Some(40), 3 * GB);
    let public_row = video(0x73, "Night.of.the.Living.Dead.1968.1080p.BluRay.x264", Some(40), 3 * GB);

    let checks = Checks::new(5, crate::http::Http::new().unwrap());
    let (_, _, states) = assemble(
        &q,
        Profile::default(),
        &terms,
        &[fresh(&archive(), vec![lawful_row.clone()]), fresh(&private, vec![private_row.clone()])],
        0,
        &checks,
        ArchiveOrg::On,
    )
    .unwrap();
    assert!(states[&ReleaseId::Torrent(id(0x71))].verified, "lawful/public-domain is verified");
    assert!(states[&ReleaseId::Torrent(id(0x72))].verified, "known-private indexer count is verified");
    assert_eq!(states[&ReleaseId::Torrent(id(0x72))].state, CheckState::Uncheckable);
    assert!(checks.started().is_empty(), "lawful and private rows are not checked");

    let checks = Checks::new(5, crate::http::Http::new().unwrap());
    checks.taken(id(0x73), Live::Unreachable);
    let (result, _, states) = assemble(
        &q,
        Profile::default(),
        &terms,
        &[fresh(&knaben(), vec![public_row.clone()])],
        0,
        &checks,
        ArchiveOrg::On,
    )
    .unwrap();
    let info = states[&ReleaseId::Torrent(id(0x73))];
    assert!(!info.verified && info.network_down, "all-unreachable falls back but Unreachable is not verified");
    assert_eq!(info.state, CheckState::Unreachable);
    assert_eq!(result.releases[0].swarm, Some(Swarm::Strong), "network-down lets indexer counts stand");

    let unreachable = video(0x74, "Night.of.the.Living.Dead.1968.1080p.BluRay.x264", Some(40), 3 * GB);
    let positive = video(0x75, "Night.of.the.Living.Dead.1968.1080p.BluRay.x264", Some(8), 3 * GB);
    let checks = Checks::new(5, crate::http::Http::new().unwrap());
    checks.taken(id(0x74), Live::Unreachable);
    checks.taken(id(0x75), Live::Trackers { seeders: 8, leechers: 0 });
    let (result, _, states) = assemble(
        &q,
        Profile::default(),
        &terms,
        &[fresh(&knaben(), vec![unreachable, positive])],
        0,
        &checks,
        ArchiveOrg::On,
    )
    .unwrap();
    let info = states[&ReleaseId::Torrent(id(0x74))];
    assert!(!info.verified && !info.network_down, "mixed evidence keeps Unreachable unverified");
    assert_eq!(
        result.releases[0].id,
        ReleaseId::Torrent(id(0x75)),
        "a counted 8 beats a claimed 40 no tracker confirms"
    );
    let unreachable_swarm = result.releases.iter().find(|r| r.id == ReleaseId::Torrent(id(0x74))).unwrap().swarm;
    assert_eq!(unreachable_swarm, Some(Swarm::Weak), "Unreachable keeps its Weak cap");

    let checks = Checks::new(0, crate::http::Http::new().unwrap());
    let (_, _, states) =
        assemble(&q, Profile::default(), &terms, &[fresh(&knaben(), vec![public_row])], 0, &checks, ArchiveOrg::On)
            .unwrap();
    assert!(states[&ReleaseId::Torrent(id(0x73))].verified, "live_checks 0 trusts indexer counts");
}

#[test]
fn archive_org_items_of_a_film_not_in_the_public_domain_can_rank_with_the_rest_or_not_at_all() {
    let query = for_title(&endgame(), Profile::default());
    let mut unlisted = item(0xa7, "Avengers Endgame (2019)", &["opensource_movies"], None);
    unlisted.item.as_mut().unwrap().listed = false;
    let mut runs = archive_runs();
    runs[0] = fresh(&archive(), vec![item(0xa5, "Avengers Endgame 2019", &["opensource_movies"], Some(181)), unlisted]);
    let ranked = |archive_org| {
        let terms = Terms::parse(&query.text);
        let (result, _, _) =
            assemble(&query, Profile::default(), &terms, &runs, 0, &Checks::off(), archive_org).unwrap();
        result.releases.into_iter().filter(|r| r.demoted.is_none()).map(|r| r.name).collect::<Vec<_>>()
    };
    assert_eq!(
        ranked(ArchiveOrg::On),
        ["Avengers Endgame 2019", "Avengers Endgame (2019) 1080p BRRip x264 -YTS", "Avengers Endgame (2019)"],
        "with archive.org on, an item whose 720p video runs the film's length ranks with the rest, and one \
         whose resolution and seeders are unknown ranks after a known one"
    );
    assert_eq!(ranked(ArchiveOrg::Off), ["Avengers Endgame (2019) 1080p BRRip x264 -YTS"]);
}

#[test]
fn archive_org_items_still_count_when_a_titles_queries_both_return_them() {
    let film = item(0xa5, "Avengers Endgame 2019", &["opensource_movies"], Some(181));
    let mut unlisted = item(0xa7, "Avengers Endgame (2019)", &["opensource_movies"], None);
    unlisted.item.as_mut().unwrap().listed = false;
    let listed = item(0xa7, "Avengers Endgame (2019)", &["opensource_movies"], None);
    let yts = video(0xa6, "Avengers Endgame (2019) 1080p BRRip x264 -YTS", Some(822), 3 * GB);
    let runs = [
        fresh(&archive(), vec![film.clone(), unlisted]),
        fresh(&archive(), vec![film, listed]),
        fresh(&knaben(), vec![yts]),
    ];
    let query = for_title(&endgame(), Profile::default());
    let ranked = |archive_org| {
        let terms = Terms::parse(&query.text);
        let (result, _, _) =
            assemble(&query, Profile::default(), &terms, &runs, 0, &Checks::off(), archive_org).unwrap();
        result.releases
    };

    let last = ranked(ArchiveOrg::Last);
    assert_eq!(last[0].name, "Avengers Endgame (2019) 1080p BRRip x264 -YTS");
    assert_eq!(last[0].demoted, None);
    let demoted = |name: &str| {
        last.iter().find(|r| r.name == name).unwrap().demoted.as_ref().map(|d| (d.why.as_str(), d.rejected))
    };
    assert_eq!(
        demoted("Avengers Endgame 2019"),
        Some(("archive.org: not in the public domain, so it ranks after the torrents", false))
    );
    assert_eq!(demoted("Avengers Endgame (2019)"), Some(("archive.org: it holds no video file", true)));

    let off = ranked(ArchiveOrg::Off);
    let names: Vec<&str> = off.iter().map(|r| r.name.as_str()).collect();
    assert_eq!(names, ["Avengers Endgame (2019) 1080p BRRip x264 -YTS"]);
}

#[test]
fn archive_org_public_domain_is_not_believed_for_films_after_1989() {
    let yts = video(0xa6, "Avengers Endgame (2019) 1080p BRRip x264 -YTS", Some(822), 3 * GB);
    let query = for_title(&endgame(), Profile::default());
    let runs = [
        fresh(&archive(), public(vec![item(0xa5, "Avengers Endgame 2019", &["opensource_movies"], Some(181))])),
        fresh(&knaben(), vec![yts]),
    ];
    let (result, _, _) =
        assemble(&query, Profile::default(), &Terms::parse(&query.text), &runs, 0, &Checks::off(), ArchiveOrg::Last)
            .unwrap();
    let yts_at =
        result.releases.iter().position(|r| r.name == "Avengers Endgame (2019) 1080p BRRip x264 -YTS").unwrap();
    let film = result.releases.iter().find(|r| r.name == "Avengers Endgame 2019").unwrap();
    assert!(result.releases.iter().position(|r| r.id == film.id).unwrap() > yts_at);
    assert_eq!(
        film.demoted.as_ref().map(|d| (d.why.as_str(), d.rejected)),
        Some(("archive.org: not in the public domain, so it ranks after the torrents", false))
    );
    assert!(!film.flags.contains(&Flag::PublicDomain));

    let wanted = night(Namesakes::Leading, 1968);
    let query = for_title(&wanted, Profile::default());
    let runs = [fresh(
        &archive(),
        public(vec![item(0xb5, "Night of the Living Dead (1968)", &["opensource_movies"], Some(96))]),
    )];
    let (result, _, _) =
        assemble(&query, Profile::default(), &Terms::parse(&query.text), &runs, 0, &Checks::off(), ArchiveOrg::Last)
            .unwrap();
    let film = result.releases.iter().find(|r| r.name == "Night of the Living Dead (1968)").unwrap();
    assert_eq!(film.demoted, None);
    assert!(film.flags.contains(&Flag::PublicDomain));
}

/// The releases a play tries, best first, for a film made in `language`, or several joined by a +, with names from real
/// listings whose title is replaced. Each comes with its seeders, and `None` is archive.org's.
fn in_play_order<'a>(language: &str, chosen: Option<&str>, releases: &[(&'a str, Option<u32>)]) -> Vec<&'a str> {
    let film = Wanted {
        name: "Movie".into(),
        year: Some(2024),
        languages: language.split('+').filter_map(Language::of).collect(),
        ..night(Namesakes::None, 2024)
    };
    let profile = Profile {
        preferences: Preferences { language: chosen.and_then(Language::of), ..Preferences::default() },
        ..mac()
    };
    let (lawful, others): (Vec<_>, Vec<_>) = (1..)
        .zip(releases)
        .map(|(n, (name, seeders))| video(n, name, *seeders, 2 * GB))
        .partition(|o| o.peers.is_none());
    let order = played(&film, profile, &[fresh(&archive(), lawful), fresh(&knaben(), others)]);
    let given = |name: String| releases.iter().find(|(given, _)| *given == name).expect("a release given").0;
    order.into_iter().map(given).collect()
}

#[test]
fn a_film_plays_in_the_language_it_was_made_in_before_a_dub() {
    let (tamil, malayalam) =
        ("[ MS] Movie ( 2024) Tamil HDRip 1080p HEVC", "[ MS] Movie ( 2024) Malayalam HDRip 1080p HEVC");
    let both = [(tamil, None), (malayalam, None)];
    assert_eq!(in_play_order("ml", None, &both), [malayalam, tamil]);
    assert_eq!(in_play_order("ta", None, &both), [tamil, malayalam]);
    let hindi = ("Movie. 1080p Hin", Some(500));
    assert_eq!(in_play_order("te", None, &[hindi, ("Movie (2024) 1080p WEB", Some(2))])[1], hindi.0);
    let voiced = ("Movie 2024 English Voiceover 1080p", None);
    assert_eq!(
        in_play_order("ko", None, &[voiced, ("Movie 2024 1080p", Some(3))])[1],
        voiced.0,
        "English is a dub too"
    );
}

#[test]
fn a_release_that_does_not_say_its_language_comes_after_one_that_does_and_has_seeders_enough() {
    let (unsaid, malayalam) = ("Movie ( 2024) 1080p", "Movie (2024) 720p Malayalam");
    let order = |seeders| in_play_order("ml", None, &[(unsaid, None), (malayalam, Some(seeders))]);
    assert_eq!(order(45), [malayalam, unsaid]);
    assert_eq!(order(2), [unsaid, malayalam], "a swarm of two may never start");
}

#[test]
fn a_file_in_one_language_comes_before_an_equal_one_in_several() {
    let (many, one) = ("Movie (2024) 1080p Multi Auds[ Tel + Tam + Mal + Hin + Kan]", "Movie (2024) 1080p Malayalam");
    let dual = "Movie (2024) 1080p Dual Audio [Hindi ORG DD 5.1";
    assert_eq!(in_play_order("ml", None, &[(many, None), (dual, None), (one, None)]), [one, many, dual]);
    assert_eq!(in_play_order("ml", None, &[(many, Some(90)), (one, Some(45))]), [one, many]);
}

#[test]
fn a_language_the_person_chose_comes_before_the_original_and_then_any_other() {
    let (hindi, malayalam, unsaid, tamil) =
        ("Movie (2024) Hindi 1080p", "Movie (2024) Malayalam 1080p", "Movie (2024) 1080p", "Movie (2024) Tamil 1080p");
    let all = [(tamil, None), (unsaid, None), (malayalam, None), (hindi, Some(3))];
    assert_eq!(in_play_order("ml", Some("hi"), &all), [hindi, malayalam, unsaid, tamil]);
    assert_eq!(in_play_order("ml", None, &all), [malayalam, unsaid, tamil, hindi]);
}

#[test]
fn a_chosen_language_comes_first_among_those_a_film_was_made_in() {
    let (malayalam, tamil, unsaid) = ("Movie (2024) Malayalam 1080p", "Movie (2024) Tamil 1080p", "Movie (2024) 1080p");
    let all = [(tamil, Some(90)), (unsaid, Some(90)), (malayalam, Some(45))];
    assert_eq!(in_play_order("ml+ta", Some("ml"), &all), [malayalam, unsaid, tamil]);
    assert_eq!(in_play_order("ml+ta", None, &all)[0], tamil, "either is the original");
    let both = "Movie (2024) 1080p English Spanish";
    assert_eq!(in_play_order("en+es", Some("es"), &[(unsaid, Some(90)), (both, Some(90))]), [both, unsaid]);
}

#[test]
fn nothing_is_marked_down_for_its_language_when_nobody_knows_the_original() {
    let (tamil, unsaid) = ("Movie (2024) Tamil 1080p", "Movie (2024) 1080p");
    assert_eq!(in_play_order("", None, &[(unsaid, Some(4)), (tamil, Some(90))]), [tamil, unsaid]);
}

#[test]
fn an_english_film_ties_whether_or_not_its_name_says_english() {
    let (plain, marked, dual) =
        ("Movie 2024 1080p WEB", "Movie 2024 1080p WEB English", "Movie 2024 1080p WEB Ita Eng");
    assert_eq!(in_play_order("en", None, &[(marked, Some(4)), (plain, Some(90))])[0], plain);
    assert_eq!(in_play_order("en", None, &[(marked, Some(90)), (plain, Some(4))])[0], marked);
    assert_eq!(in_play_order("en", None, &[(plain, Some(4)), (dual, Some(90))])[0], dual, "as before");
}

#[test]
fn seeders_enough_for_the_bitrate_come_before_resolution_and_a_streaming_services_name() {
    let screen = preferring(Preferences { screen: Some(Screen::Tv), ..Preferences::default() });
    let first = |rows: Vec<Observation>| {
        played(&night(Namesakes::Leading, 1968), screen.clone(), &[fresh(&knaben(), rows)])[0].clone()
    };
    let healthy = "Night.of.the.Living.Dead.1968.1080p.AMZN.WEB-DL.H264-GRP";
    let scarce = "Night.of.the.Living.Dead.1968.2160p.WEB-DL.x265-GRP";
    let small = "Night.of.the.Living.Dead.1968.1080p.BluRay.x264-GRP";
    assert_eq!(first(vec![video(1, scarce, Some(15), 12 * GB), video(2, healthy, Some(300), 3 * GB)]), healthy);
    assert_eq!(first(vec![video(1, small, Some(45), 3 * GB), video(2, healthy, Some(300), 3 * GB)]), healthy);
}

#[test]
fn a_merged_count_is_the_middle_one_and_a_stale_zero_does_not_drop_a_live_release() {
    let merged = |counts: &[(&str, u32)]| {
        let rows = counts.iter().map(|(site, seeders)| {
            let mut row = video(1, "Night.of.the.Living.Dead.1968.1080p.BluRay.x264-GRP", Some(*seeders), 3 * GB);
            row.origin = Some(site.to_string());
            row
        });
        let result = search(
            &for_title(&night(Namesakes::Leading, 1968), Profile::default()),
            &[fresh(&knaben(), rows.collect())],
        );
        result.releases.first().and_then(|release| release.seeders)
    };
    assert_eq!(merged(&[("a", 1), ("b", 5000), ("c", 50)]), Some(50));
    assert_eq!(merged(&[("a", 0), ("b", 500)]), Some(500));
    assert_eq!(merged(&[("a", 0), ("b", 0)]), None);
    assert_eq!(merged(&[("a", 40), ("thepiratebay", 1105), ("apibay", 1105)]), Some(40), "one site has one vote");
}

#[test]
fn a_swarm_too_small_for_its_bitrate_is_not_a_strong_one() {
    let rows = vec![
        video(1, "Night.of.the.Living.Dead.1968.1080p.BluRay.x264-GRP", Some(30), 3 * GB),
        video(2, "Night.of.the.Living.Dead.1968.2160p.BluRay.x265-GRP", Some(30), 24 * GB),
    ];
    let result = search(&for_title(&night(Namesakes::Leading, 1968), Profile::default()), &[fresh(&knaben(), rows)]);
    let swarms: Vec<_> = result.releases.iter().map(|release| release.swarm).collect();
    assert_eq!(swarms, [Some(Swarm::Strong), Some(Swarm::Weak)]);
}
