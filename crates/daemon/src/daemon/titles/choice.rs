//! What a season should play from, and the one order its sources are tried in.

use std::cmp::Ordering;

use torrential_core::metrics::{SeasonQuality, SourceChange};
use torrential_core::{
    Language, Player, Preferences, Quality, Release, ReleaseId, Resolution, Spoken, Swarm, TorrentId,
};
use torrential_search::rank::steps_from;

use super::super::accounts::UserId;

/// A source an episode played from.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Source {
    pub release: ReleaseId,
    /// Its download, which may be gone.
    pub job: TorrentId,
    pub name: String,
}

impl Source {
    pub fn is(&self, release: ReleaseId) -> bool {
        release == self.release || release == ReleaseId::Torrent(self.job)
    }
}

/// What everyone's plays of a season go by.
#[derive(Clone, Default, PartialEq, Eq, Debug)]
pub struct Season {
    /// What it should play from: what someone picked, or else what it started from.
    pub chosen: Option<Source>,
    pub picked: bool,
    /// Who picked it though their screen does not decode it, so the engine converts it for them.
    pub converts_for: Option<UserId>,
    /// What its latest episode played from.
    pub last: Option<Source>,
}

impl Season {
    /// What it goes by on the screen of `user`'s `player`. A source that would have to be converted
    /// for it is not forced on anyone but the person who picked it so. An unpicked source above
    /// the configured screen does not set the season's quality.
    pub fn on(mut self, player: Player, user: Option<&UserId>, preferences: Preferences) -> Self {
        let picked = self.picked;
        let plays = |source: &Source| player.plays(Quality::parse(&source.name));
        let fits = |source: &Source| !preferences.over_limit(Quality::parse(&source.name).resolution);
        let within = |source: &Source| picked || fits(source);
        if self.chosen.as_ref().is_none_or(|source| plays(source) && within(source))
            || (user.is_some() && self.converts_for.as_ref() == user)
        {
            self.last = self.last.filter(within);
            return self;
        }
        Self { last: self.last.filter(|source| plays(source) && fits(source)), ..Self::default() }
    }

    /// The quality it should play in, when that is known.
    pub fn quality(&self) -> Option<Quality> {
        let quality = Quality::parse(&self.chosen.as_ref()?.name);
        quality.resolution.map(|_| quality)
    }

    /// The language someone picked, when the name of their source marks one and no other.
    pub fn language(&self) -> Option<Language> {
        let chosen = self.chosen.as_ref().filter(|_| self.picked)?;
        let spoken = Spoken::named_in(&chosen.name, &[]);
        match spoken.languages[..] {
            [language] if !spoken.several => Some(language),
            _ => None,
        }
    }

    /// `preferences` for its plays, in the language of the source someone picked.
    pub fn prefers(&self, preferences: Preferences) -> Preferences {
        Preferences { language: self.language().or(preferences.language), ..preferences }
    }

    /// Whether its latest episode had to play in another quality.
    pub fn fell_back(&self) -> bool {
        self.quality().zip(self.last.as_ref()).is_some_and(|(wanted, last)| !near(wanted, &last.name))
    }

    /// How the release `name` compares to the quality the season should play in.
    pub fn compare(&self, name: &str) -> SeasonQuality {
        let Some(wanted) = self.quality() else { return SeasonQuality::NoWish };
        let found = Quality::parse(name);
        match found.resolution.map(|found| (found as u8).cmp(&(wanted.resolution.unwrap_or(found) as u8))) {
            None => SeasonQuality::Unknown,
            Some(Ordering::Less) => SeasonQuality::Lower,
            Some(Ordering::Greater) => SeasonQuality::Higher,
            Some(Ordering::Equal) if found.hdr != wanted.hdr => SeasonQuality::OtherHdr,
            Some(Ordering::Equal) => SeasonQuality::Wanted,
        }
    }

    /// How close `release` is to what the season plays from. Lower is closer.
    pub fn kin(&self, release: &Release) -> u8 {
        let is = |source: &Option<Source>| source.as_ref().is_some_and(|source| source.is(release.id));
        let by_group =
            || {
                matches!(release.swarm, Some(Swarm::Strong | Swarm::Fair))
                    && self.chosen.as_ref().and_then(|chosen| group(&chosen.name)).is_some_and(|chosen| {
                        group(&release.name).is_some_and(|found| found.eq_ignore_ascii_case(chosen))
                    })
            };
        if is(&self.chosen) {
            0
        } else if is(&self.last) {
            1
        } else if by_group() {
            2
        } else {
            3
        }
    }
}

/// How a source compares to one in the resolution `before`.
pub fn change(before: Option<Resolution>, found: Quality) -> SourceChange {
    match before.zip(found.resolution).map(|(before, found)| (found as u8).cmp(&(before as u8))) {
        None => SourceChange::Unknown,
        Some(Ordering::Greater) => SourceChange::Higher,
        Some(Ordering::Equal) => SourceChange::Same,
        Some(Ordering::Less) => SourceChange::Lower,
    }
}

/// How far the release `name` is from `wanted`: the same quality, the same resolution with the
/// other HDR setting, then a step lower, a step higher, and so on. One that does not say goes last.
pub fn distance(wanted: Quality, name: &str) -> u8 {
    let found = Quality::parse(name);
    let Some(resolution) = wanted.resolution else { return 0 };
    let steps = steps_from(resolution, found.resolution);
    steps.saturating_mul(2).saturating_add(u8::from(found.hdr != wanted.hdr))
}

/// Whether the release `name` has the resolution `wanted` has.
pub fn near(wanted: Quality, name: &str) -> bool {
    distance(wanted, name) <= 1
}

/// The order of a title's sources. The first field that differs decides, and lower plays first.
#[derive(PartialEq, Eq, PartialOrd, Ord, Debug)]
pub struct Order {
    /// 1 when it was too slow for this video lately or is blocked, and 2 when it failed the video
    /// for what it holds, which another try does not change.
    pub last_resort: u8,
    /// Its files differ from its listing.
    pub differs: bool,
    /// The person is not partway through the video in it.
    pub not_own: bool,
    /// What speaks against it: another language, a cam, or likely not the title.
    pub tier: u16,
    /// From the quality someone picked.
    pub picked: u8,
    /// Not all of the video is here.
    pub not_whole: bool,
    /// From the quality the season started in, when no one picked.
    pub started: u8,
    /// Its peers were lately too slow for another video.
    pub struck: bool,
    /// See [`Season::kin`].
    pub kin: u8,
    pub not_here: bool,
    /// The player cannot decode it, so the engine converts it.
    pub converted: bool,
    /// Its place in the search.
    pub rank: usize,
}

/// The group that made a release, which its name ends with, as in `Show.S01.1080p.WEB.x264-GROUP`.
fn group(name: &str) -> Option<&str> {
    let (_, end) = name.rsplit_once('-')?;
    let end = end.split(|c: char| !c.is_alphanumeric()).next()?;
    Some(end).filter(|group| !group.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source(name: &str) -> Source {
        let job = TorrentId::from_bytes([1; 20]);
        Source { release: ReleaseId::Torrent(job), job, name: name.into() }
    }

    fn picked(name: &str) -> Season {
        Season { chosen: Some(source(name)), picked: true, ..Season::default() }
    }

    #[test]
    fn a_quality_is_followed_by_its_other_hdr_setting_then_a_step_lower_then_higher() {
        let wanted = Quality::parse("Harbor.Lights.S01.1080p.WEB.x264");
        let names = [
            "Harbor.Lights.S01E02.1080p.WEB.x265",
            "Harbor.Lights.S01E02.1080p.HDR10.WEB.x265",
            "Harbor.Lights.S01E02.720p.WEB.x264",
            "Harbor.Lights.S01E02.2160p.WEB.x265",
            "Harbor.Lights.S01E02.DVDRip.480p",
            "Harbor.Lights.S01E02",
        ];
        let distances = names.map(|name| distance(wanted, name));
        assert!(distances.is_sorted(), "{distances:?}");
        assert_eq!(names.map(|name| near(wanted, name)), [true, true, false, false, false, false]);
    }

    #[test]
    fn a_picked_dub_sets_the_language_and_a_source_of_several_or_that_no_one_picked_does_not() {
        let italian = Language::from_locale("it");
        assert_eq!(picked("Harbor.Lights.S01.1080p.ITA.WEB.x264").language(), italian);
        assert_eq!(picked("Harbor.Lights.S01.1080p.WEB.x264").language(), None);
        let two = "Harbor.Lights.S01.1080p.ITA.ENG.WEB.x264";
        assert_eq!(picked(two).language(), None);
        let started = Season { picked: false, ..picked("Harbor.Lights.S01.1080p.ITA.WEB.x264") };
        assert_eq!(started.language(), None);
    }

    #[test]
    fn a_pick_a_screen_cannot_decode_counts_only_for_the_person_who_picked_it_so() {
        use torrential_core::Playback;
        let (ada, bo) = (UserId::from("ada"), UserId::from("bo"));
        let h264 = Player::Browser { playback: Playback::H264, measured: None, decoders: None };
        let hevc = picked("Harbor.Lights.S01.2160p.WEB.x265");
        assert_eq!(hevc.clone().on(h264, Some(&ada), Preferences::default()), Season::default());
        assert_eq!(hevc.clone().on(Player::External, Some(&ada), Preferences::default()), hevc);
        let converts = Season { converts_for: Some(ada.clone()), ..hevc };
        assert_eq!(converts.clone().on(h264, Some(&ada), Preferences::default()), converts);
        assert_eq!(converts.on(h264, Some(&bo), Preferences::default()), Season::default());
        let plain = picked("Harbor.Lights.S01.1080p.WEB.x264");
        assert_eq!(plain.clone().on(h264, None, Preferences::default()), plain);
    }

    #[test]
    fn a_season_narrowed_to_a_limit_keeps_a_picked_source_but_drops_an_unpicked_one_above_it() {
        let preferences = Preferences { screen: Some(torrential_core::Screen::Laptop), ..Preferences::default() };
        let started = Season {
            chosen: Some(source("Harbor.Lights.S01.2160p.WEB.x265")),
            last: Some(source("Harbor.Lights.S01.2160p.WEB.x265")),
            ..Season::default()
        };
        assert_eq!(started.clone().on(Player::External, None, preferences), Season::default());
        let picked = Season { picked: true, ..started.clone() };
        assert_eq!(picked.clone().on(Player::External, None, preferences), picked);
        let h264 = Player::Browser { playback: Playback::H264, measured: None, decoders: None };
        assert_eq!(picked.on(h264, None, preferences), Season::default());
        let within = Season {
            chosen: Some(source("Harbor.Lights.S01.1080p.WEB.x264")),
            last: Some(source("Harbor.Lights.S01.1080p.WEB.x264")),
            ..Season::default()
        };
        assert_eq!(within.clone().on(Player::External, None, preferences), within);
    }

    #[test]
    fn a_season_fell_back_once_an_episode_played_in_another_quality() {
        let season = |last: &str| Season { last: Some(source(last)), ..picked("Harbor.Lights.S01.1080p.WEB") };
        assert!(!season("Harbor.Lights.S01E02.1080p.WEB").fell_back());
        assert!(season("Harbor.Lights.S01.720p.WEB").fell_back());
        assert!(!picked("Harbor.Lights.S01.1080p.WEB").fell_back());
        let unknown = Season { last: Some(source("Harbor.Lights.S01.720p")), ..picked("Harbor Lights") };
        assert!(!unknown.fell_back(), "the pick does not say its quality");
    }
}
