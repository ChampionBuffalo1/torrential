//! Link previews: the small OpenGraph page a chat app reads for a title or episode link.

use std::time::Duration;

use torrential_core::catalog::Episode;
use torrential_core::metrics::{self, PreviewOutcome};
use torrential_core::{ArtKind, EpisodeInfo, Kind, TitleDetails, TitleId, VideoRef};

use super::super::ctx::Ctx;
use super::super::http::Request;
use super::super::titles::catalog_port::CatalogPort;
use super::html;

/// Torrential's paper color, the warm brown of its pages, which Discord draws the card's stripe
/// in.
const STRIPE: &str = "#14120f";
/// The site name when config.yaml names none.
const SITE: &str = "torrential";
/// The most characters of a description a card carries.
const DESCRIPTION_MOST: usize = 200;
/// How long a catalog lookup may take before the crawler gets the redirect as before.
const LOOKUP_WITHIN: Duration = Duration::from_secs(3);
const UNFURLERS: &[&str] = &[
    "discordbot",
    "twitterbot",
    "facebookexternalhit",
    "slackbot-linkexpanding",
    "slack-imgproxy",
    "telegrambot",
    "whatsapp",
    "linkedinbot",
    "embedly",
    "skypeuripreview",
    "iframely",
    "applebot",
];

/// What a preview page answers with: crawlers may keep it for an hour, and the page loads nothing.
pub(super) const PREVIEW_HEADERS: &str =
    "Cache-Control: public, max-age=3600\r\nContent-Security-Policy: default-src 'none'\r\n";

/// Whether `agent` is a chat or link-preview bot that reads OpenGraph tags.
pub(super) fn unfurler(agent: Option<&str>) -> bool {
    let Some(agent) = agent else { return false };
    let agent = agent.to_ascii_lowercase();
    UNFURLERS.iter().any(|bot| agent.contains(bot))
}

/// The preview page for `/title/{id}` or `/play/{video}`, or `None` for any other path or when the
/// catalog cannot answer.
pub(super) async fn page(ctx: &Ctx, request: &Request) -> Option<String> {
    // With lookups off, only titles someone opened are kept, so a card would show what was watched.
    if !ctx.titles.catalog.online() {
        metrics::preview_request(PreviewOutcome::Offline);
        return None;
    }
    let video = if let Some(id) = request.path.strip_prefix("/title/") {
        let Ok(id) = id.parse::<TitleId>() else {
            metrics::preview_request(PreviewOutcome::InvalidPath);
            return None;
        };
        VideoRef { title: id, episode: None }
    } else if let Some(video) = request.path.strip_prefix("/play/") {
        let Ok(video) = video.parse::<VideoRef>() else {
            metrics::preview_request(PreviewOutcome::InvalidPath);
            return None;
        };
        video
    } else {
        metrics::preview_request(PreviewOutcome::InvalidPath);
        return None;
    };
    let (details, outcome) = match ctx.titles.catalog.kept(&video.title).await {
        Some(details) => (details, PreviewOutcome::KeptFallback),
        None => {
            let details = match tokio::time::timeout(LOOKUP_WITHIN, ctx.titles.catalog.title(&video.title)).await {
                Ok(Ok(details)) => details,
                Ok(Err(_)) => {
                    metrics::preview_request(PreviewOutcome::LookupFailed);
                    return None;
                }
                Err(_) => {
                    metrics::preview_request(PreviewOutcome::LookupTimeout);
                    return None;
                }
            };
            (details, PreviewOutcome::Rendered)
        }
    };
    let episode = video.episode.filter(|_| details.card.kind == Kind::Series);
    let info = episode.and_then(|episode| {
        details.seasons.iter().flat_map(|season| &season.episodes).find(|info| info.episode == episode)
    });
    let (picture, wide) = picture(ctx.titles.catalog.as_ref(), &video.title, &details, episode, info).await;
    let origin = ctx.gate.addressing().exposure.public_addresses.first().map(|public| public.origin.clone());
    let site = ctx.branding.name.as_deref().unwrap_or(SITE);
    let page = render(&details, episode, info, picture.as_deref(), wide, site, origin.as_deref(), &request.path);
    metrics::preview_request(outcome);
    Some(page)
}

/// The first picture there is, as an https address, and whether it is a wide one.
async fn picture(
    catalog: &dyn CatalogPort,
    id: &TitleId,
    details: &TitleDetails,
    episode: Option<Episode>,
    info: Option<&EpisodeInfo>,
) -> (Option<String>, bool) {
    let mut pictures = Vec::with_capacity(3);
    if let Some(episode) = episode {
        pictures.push((ArtKind::Thumbnail(episode), info.is_some_and(|info| info.thumbnail)));
    }
    pictures.push((ArtKind::Background, details.art.background));
    pictures.push((ArtKind::Poster, details.art.poster));
    for (kind, present) in pictures {
        if present
            && let Ok(Some(url)) = catalog.picture_address(id, kind).await
            && url.scheme() == "https"
        {
            let wide = matches!(kind, ArtKind::Background | ArtKind::Thumbnail(_));
            return (Some(url.to_string()), wide);
        }
    }
    (None, false)
}

/// A description cut to about [`DESCRIPTION_MOST`] characters at a word boundary, ending in `…`.
fn describe(text: &str) -> String {
    let mut chars = text.trim().chars();
    let mut cut: String = chars.by_ref().take(DESCRIPTION_MOST).collect();
    if chars.next().is_some() {
        if let Some(at) = cut.rfind(char::is_whitespace) {
            cut.truncate(at);
        }
        let end = cut.trim_end().len();
        cut.truncate(end);
        cut.push('…');
    }
    cut
}

#[allow(clippy::too_many_arguments)]
fn render(
    details: &TitleDetails,
    episode: Option<Episode>,
    info: Option<&EpisodeInfo>,
    picture: Option<&str>,
    wide: bool,
    site: &str,
    origin: Option<&str>,
    path: &str,
) -> String {
    let (title, kind) = match episode {
        Some(episode) => {
            let mut title = format!("{} · S{}E{}", details.card.name, episode.season, episode.episode);
            if let Some(name) = info.and_then(|info| info.name.as_deref()).filter(|name| !name.trim().is_empty()) {
                title.push_str(" · ");
                title.push_str(name);
            }
            (title, "video.episode")
        }
        None => {
            let title = match details.card.year {
                Some(year) => format!("{} ({year})", details.card.name),
                None => details.card.name.clone(),
            };
            let kind = match details.card.kind {
                Kind::Film => "video.movie",
                Kind::Series => "video.tv_show",
            };
            (title, kind)
        }
    };
    let description = match episode {
        Some(_) => info
            .and_then(|info| info.overview.as_deref())
            .filter(|text| !text.trim().is_empty())
            .or(details.synopsis.as_deref()),
        None => details.synopsis.as_deref(),
    }
    .filter(|text| !text.trim().is_empty())
    .map(describe);
    let mut page = String::from("<!doctype html>\n<html>\n<head>\n<meta charset=\"utf-8\">\n");
    page.push_str(&format!("<meta property=\"og:site_name\" content=\"{}\">\n", html(site)));
    page.push_str(&format!("<meta property=\"og:title\" content=\"{}\">\n", html(&title)));
    if let Some(description) = &description {
        page.push_str(&format!("<meta property=\"og:description\" content=\"{}\">\n", html(description)));
    }
    page.push_str(&format!("<meta property=\"og:type\" content=\"{kind}\">\n"));
    if let Some(origin) = origin {
        page.push_str(&format!("<meta property=\"og:url\" content=\"{}\">\n", html(&format!("{origin}{path}"))));
    }
    if let Some(picture) = picture {
        page.push_str(&format!("<meta property=\"og:image\" content=\"{}\">\n", html(picture)));
    }
    let twitter = if wide { "summary_large_image" } else { "summary" };
    page.push_str(&format!("<meta name=\"twitter:card\" content=\"{twitter}\">\n"));
    page.push_str(&format!("<meta name=\"theme-color\" content=\"{STRIPE}\">\n"));
    page.push_str(&format!("<title>{}</title>\n", html(&title)));
    page.push_str("</head>\n<body></body>\n</html>\n");
    page
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::daemon::titles::catalog_port::Fake;

    #[tokio::test]
    async fn an_episode_card_renders_its_tags_escaped() {
        let catalog = Fake::default();
        let id: TitleId = "tt9999901".parse().unwrap();
        let mut details = catalog.kept(&id).await.unwrap();
        details.card.name = "Harbor \"Lights\" <Show>".into();
        let chosen = Episode { season: 1, episode: 2 };
        let season = details.seasons.iter_mut().find(|season| season.number == 1).unwrap();
        let episode = season.episodes.iter_mut().find(|info| info.episode == chosen).unwrap();
        episode.name = Some("Under\"tow\" <Two>".into());
        let info = details.seasons.iter().flat_map(|season| &season.episodes).find(|info| info.episode == chosen);
        let (picture, wide) = picture(&catalog, &id, &details, Some(chosen), info).await;
        assert_eq!(picture.as_deref(), Some("https://pictures.test/tt9999901/s1e2.jpg"));
        assert!(wide);
        let page =
            render(&details, Some(chosen), info, picture.as_deref(), wide, "torrential", None, "/play/tt9999901:1:2");
        assert!(
            page.contains(
                "<meta property=\"og:title\" content=\"Harbor &quot;Lights&quot; &lt;Show&gt; · S1E2 · Under&quot;tow&quot; &lt;Two&gt;\">"
            ),
            "{page}"
        );
        assert!(
            page.contains("<meta property=\"og:image\" content=\"https://pictures.test/tt9999901/s1e2.jpg\">"),
            "{page}"
        );
        assert!(!page.contains("<Show>"), "{page}");
    }
}
