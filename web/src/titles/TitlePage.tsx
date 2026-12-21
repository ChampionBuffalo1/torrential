import { BookmarkIcon, PlayIcon, StarIcon } from "@heroicons/react/16/solid";
import { Fragment, type ReactNode, useEffect } from "react";
import { artUrl, setSaved, titlesBy, type TitlePage as Title } from "../api";
import { DEFAULT_EXPLORE, GENRES, exploreKey } from "../explore/query";
import { cachedExplore, firstExplorePage } from "../explore/useExplore";
import { setTitle } from "../lib/brand";
import { useCatalogEnabled } from "../lib/catalog";
import { count, day, list, minutes, minutesLeft, sentence } from "../lib/format";
import { isTv } from "../lib/tv";
import { useAnswer } from "../lib/useLatest";
import { videoOf } from "../lib/video";
import { Link, navigate, playPath, titlePath } from "../router";
import { CastButton } from "../cast/CastButton";
import { useFeatures } from "../lib/account";
import { Button, buttonClass } from "../ui/Button";
import { Header } from "../ui/Header";
import { Spinner } from "../ui/Spinner";
import { Episodes, seasonOrder } from "./Episodes";
import { Logo } from "./Logo";
import { OutsideLinks } from "./OutsideLinks";
import { Picture } from "./Picture";
import { SeeMore } from "./PosterCard";
import { RelatedRail } from "./RelatedRail";
import { Sources } from "./Sources";
import { hasInfo, TitleInfo, type TitleInfoItem } from "./TitleInfo";
import { TrailerCard } from "./TrailerCard";
import { useTitle } from "./useTitle";
import { cadence, episodeCode, episodeTotal, findEpisode, placesLabel, statusNote } from "./words";

/** What the page's Play button plays. */
interface Primary {
  video: string;
  label: string;
  /** How much is left of a film or an episode that was started. */
  left: string | null;
}

function primaryOf(page: Title): Primary | null {
  const target = page.play_target;
  if (!target) return null;
  const episode = findEpisode(page, target.video);
  const resuming = target.resume_at !== null;
  const verb = resuming ? "Resume" : "Play";
  const duration =
    page.watched.find((entry) => entry.video === target.video)?.duration ??
    (page.runtime_min ? page.runtime_min * 60 : null);
  return {
    video: target.video,
    label: episode ? `${verb} ${episodeCode(episode)}` : verb,
    left: resuming && duration ? minutesLeft(target.resume_at!, duration) : null,
  };
}

function Facts({ page }: { page: Title }) {
  const seasons = page.seasons.filter((season) => season.number > 0).length;
  const facts: ReactNode[] = [
    page.year,
    page.kind === "series" && seasons > 0 ? count(seasons, "season") : null,
    page.runtime_min ? minutes(page.runtime_min) : null,
    page.genres.length ? page.genres.join(", ") : null,
    page.rating !== null ? (
      <span className="inline-flex items-center gap-1" title="IMDb rating">
        <StarIcon aria-hidden="true" className="size-3.5 fill-pencil" />
        {page.rating.toFixed(1)}
      </span>
    ) : null,
  ].filter((fact) => fact !== null && fact !== undefined);
  return (
    <p className="flex flex-wrap items-center gap-x-2 text-sm text-soft tabular-nums">
      {facts.map((fact, at) => (
        <Fragment key={at}>
          {at > 0 && (
            <span aria-hidden="true" className="text-pencil">
              ·
            </span>
          )}
          {fact}
        </Fragment>
      ))}
    </p>
  );
}

function SaveButton({ page, onChange }: { page: Title; onChange: (page: Title) => void }) {
  const toggle = () => {
    const wanted = !page.saved;
    onChange({ ...page, saved: wanted });
    setSaved(page.id, wanted).then(
      (saved) => saved !== wanted && onChange({ ...page, saved }),
      () => onChange({ ...page, saved: !wanted }),
    );
  };
  return (
    <Button size="large" aria-pressed={page.saved} onClick={toggle}>
      <BookmarkIcon aria-hidden="true" className={`size-4 ${page.saved ? "fill-action" : "fill-soft"}`} />
      {page.saved ? "Saved" : "Save"}
    </Button>
  );
}

/** The title's picture across the top of the page, fading into the page. */
function Backdrop({ page }: { page: Title }) {
  return (
    <div
      aria-hidden="true"
      className="absolute inset-x-0 top-0 -z-10 h-[min(62vh,--spacing(120))] overflow-hidden sm:h-[min(88vh,--spacing(208))]"
    >
      {page.art.background && (
        <Picture src={artUrl(page.id, "background")} alt="" className="size-full object-cover object-[50%_20%]" />
      )}
      <div className="absolute inset-0 bg-linear-to-r from-paper via-paper/75 to-paper/10 max-sm:hidden" />
      <div className="absolute inset-0 bg-linear-to-t from-paper from-15% via-paper/45 to-paper/50 sm:from-0% sm:via-paper/40 sm:to-paper/60" />
      <div className="absolute inset-x-0 top-0 h-24 bg-linear-to-b from-paper/80 to-transparent" />
    </div>
  );
}

function Name({ page }: { page: Title }) {
  const name = (
    <span className="text-4xl font-semibold tracking-tight text-balance text-ink sm:text-5xl">{page.name}</span>
  );
  return (
    <h1 className="flex min-h-24 items-end sm:min-h-32">
      {page.art.logo ? <Logo src={artUrl(page.id, "logo")} alt={page.name} fallback={name} /> : name}
    </h1>
  );
}

interface Props {
  id: string;
  /** The season shown, or null for the one of the episode Play plays. */
  season: number | null;
  /** The film or episode whose sources are listed and open, from a link to them. */
  sources: string | null;
}

/** One film or series: what it is, Play, its sources, and a series' episodes. */
export function TitlePage({ id, season, sources }: Props) {
  const [state, update] = useTitle(id);
  const page = state.kind === "ready" ? state.page : null;

  useEffect(() => {
    setTitle(page ? `${page.name}${page.year ? ` (${page.year})` : ""}` : null);
  }, [page]);

  return (
    <div className="relative isolate min-h-dvh">
      {page && <Backdrop page={page} />}
      <div className="shell flex flex-col pb-24">
        <Header current={null} />
        {state.kind === "loading" && (
          <div className="flex justify-center pt-[30vh]">
            <Spinner className="size-5 text-soft" />
          </div>
        )}
        {state.kind === "failed" && (
          <main className="flex max-w-[60ch] flex-col items-start gap-2 pt-[min(3vh,--spacing(6))]">
            <h1 className="text-lg font-medium text-ink">This title cannot be shown</h1>
            <p className="text-base text-pretty text-soft sm:text-sm">{sentence(state.error.message)}</p>
            {state.error.hint && (
              <p className="text-base text-pretty text-pencil sm:text-sm">{sentence(state.error.hint)}</p>
            )}
            <Link href="/" className="relative hit-area mt-2 rounded-sm text-sm text-action hover:text-ink">
              Search for a film or a show
            </Link>
          </main>
        )}
        {page && <Details page={page} season={season} sources={sources} onChange={update} />}
      </div>
    </div>
  );
}

function filmRailGenre(genres: readonly string[]): string | null {
  const approved = genres.filter((genre) => GENRES.includes(genre));
  return approved.find((genre) => genre !== "Drama") ?? (approved.includes("Drama") ? "Drama" : null);
}

function GenreRail({ pageId, genre }: { pageId: string; genre: string }) {
  const filter = { ...DEFAULT_EXPLORE, type: "movies" as const, genre };
  const key = exploreKey(filter);
  const cached = cachedExplore(key);
  const { value, problem } = useAnswer((signal) => firstExplorePage(filter, signal), [key]);
  if (problem || value?.offline) return null;
  const title = `${genre} movies`;
  const controls = <SeeMore filter={filter} />;
  const items = value ? value.items : cached?.items;
  const cards = items
    ? items
        .filter((item) => item.id !== pageId)
        .slice(0, 10)
        .map(({ id, kind, name, year, rating }) => ({ id, kind, name, year, rating }))
    : null;
  return <RelatedRail title={title} controls={controls} cards={cards} className="pt-2" />;
}

function FilmRail({ page }: { page: Title }) {
  const enabled = useCatalogEnabled();
  const genre = filmRailGenre(page.genres);
  if (!enabled || genre === null) return null;
  return <GenreRail key={`${page.id}:${genre}`} pageId={page.id} genre={genre} />;
}

function CreatorRail({ page, writer }: { page: Title; writer: string }) {
  const { value, problem } = useAnswer((signal) => titlesBy(writer, page.id, signal), [writer, page.id]);
  if (problem) return null;
  const title = `More from ${writer}`;
  const subtitle = `${page.writers.length > 1 ? "Co-creator" : "Creator"} of ${page.name}`;
  const cards = value === null ? null : value.offline ? [] : value.titles;
  return <RelatedRail title={title} subtitle={subtitle} cards={cards} className="pt-2" />;
}

function SeriesRail({ page }: { page: Title }) {
  const enabled = useCatalogEnabled();
  const writer = page.writers[0];
  if (!enabled || !writer) return null;
  return <CreatorRail key={`${page.id}:${writer}`} page={page} writer={writer} />;
}

function SeriesRow({
  page,
  shownSeason,
  next,
  onSeason,
}: {
  page: Title;
  shownSeason: number | null;
  next: string | null;
  onSeason: (season: number) => void;
}) {
  const tv = isTv();
  const status = page.status;
  const note = status ? statusNote(page) : null;
  const info: TitleInfoItem[] = [
    { label: "Created by", value: page.writers.join(", "), wide: true },
    {
      label: "Status",
      wide: true,
      value: status ? (
        <span className="flex items-center gap-2">
          <span
            aria-hidden="true"
            className={`size-[7px] shrink-0 rounded-full ${status === "continuing" ? "bg-action" : "bg-pencil"}`}
          />
          {status === "continuing" ? "Continuing" : "Ended"} {note && <span className="text-pencil">· {note}</span>}
        </span>
      ) : null,
    },
    {
      label: "Premiered",
      value: page.released !== null ? day(page.released) : null,
      numeric: true,
    },
    { label: "Aired", value: cadence(page) ?? "" },
    { label: "Episodes", value: episodeTotal(page), numeric: true },
    { label: placesLabel(page.country_names), value: page.country_names.join(", ") },
  ];
  const showDetails = !tv || hasInfo(info);
  const showTrailer = !tv && page.trailers.length > 0;
  return (
    <div className="flex flex-wrap items-start gap-x-14 gap-y-12">
      {shownSeason !== null && (
        <div className="min-w-0 flex-[999_1_35rem]">
          <Episodes page={page} season={shownSeason} next={next} onSeason={onSeason} />
        </div>
      )}
      {(showDetails || showTrailer) && (
        <aside aria-label="About the series" className="flex max-w-[22.5rem] min-w-0 flex-[1_1_20rem] flex-col gap-7">
          {showTrailer && (
            <section aria-labelledby="trailer" className="flex flex-col gap-4">
              <h2 id="trailer" className="text-lg leading-[normal] font-medium text-ink">
                Trailer
              </h2>
              <TrailerCard id={page.id} name={page.name} trailers={page.trailers} size="small" />
            </section>
          )}
          {showDetails && (
            <section className="flex flex-col gap-4">
              <h2 className="text-lg leading-[normal] font-medium text-ink">Details</h2>
              <TitleInfo items={info} columns="two" />
              {!tv && <OutsideLinks id={page.id} kind={page.kind} tmdb={page.tmdb_id} tvdb={page.tvdb_id} />}
            </section>
          )}
        </aside>
      )}
    </div>
  );
}

function FilmFacts({ page }: { page: Title }) {
  const tv = isTv();
  const countries = page.country_names;
  const info: TitleInfoItem[] = [
    { label: "Directed by", value: page.directors.join(", ") },
    { label: "Written by", value: page.writers.join(", ") },
    { label: "Released", value: page.released !== null ? day(page.released) : null, numeric: true },
    { label: "Awards", value: page.awards },
    { label: placesLabel(countries), value: countries.join(", "), wide: true },
  ];
  const showDetails = !tv || hasInfo(info);
  const showTrailers = !tv && page.trailers.length > 0;
  if (!showDetails && !showTrailers) return null;
  return (
    <div className="flex flex-wrap items-start gap-x-14 gap-y-10">
      {showDetails && (
        <section className="flex min-w-0 flex-[1_1_27.5rem] flex-col gap-5">
          <h2 className="text-lg leading-[normal] font-semibold text-ink">Details</h2>
          <TitleInfo items={info} columns="fill" />
          {!tv && <OutsideLinks id={page.id} kind={page.kind} tmdb={page.tmdb_id} />}
        </section>
      )}
      {showTrailers && (
        <section aria-labelledby="trailer" className="flex min-w-0 flex-[0_1_32.5rem] flex-col gap-5">
          <h2 id="trailer" className="text-lg leading-[normal] font-semibold text-ink">
            Trailer
          </h2>
          <TrailerCard id={page.id} name={page.name} trailers={page.trailers} size="large" />
        </section>
      )}
    </div>
  );
}

function Details({
  page,
  season,
  sources,
  onChange,
}: {
  page: Title;
  season: number | null;
  sources: string | null;
  onChange: (page: Title) => void;
}) {
  const { cast } = useFeatures();
  const primary = primaryOf(page);
  const played = primary?.video ?? null;
  const seasonOf = (video: string | null | undefined) => (video ? (findEpisode(page, video)?.season ?? null) : null);
  const shownSeason = season ?? seasonOf(sources) ?? seasonOf(played) ?? seasonOrder(page)[0] ?? null;
  const shownEpisodes =
    shownSeason === null ? [] : (page.seasons.find((s) => s.number === shownSeason)?.episodes ?? []);
  const inShownSeason = seasonOf(played) === shownSeason;
  const aired = shownEpisodes.find((episode) => episode.has_aired) ?? null;
  const listed = sources ?? (page.kind === "series" && !inShownSeason && aired ? videoOf(page.id, aired) : played);
  const listedEpisode = listed ? findEpisode(page, listed) : null;
  const onSeason = (number: number) =>
    navigate(
      titlePath(page.id, {
        season: number,
        sources: sources && seasonOf(sources) === number ? sources : undefined,
      }),
      { replace: true },
    );

  return (
    <main className="flex flex-col gap-12 pt-[min(24vh,--spacing(52))]">
      <section className="flex max-w-xl flex-col gap-5">
        <Name page={page} />
        <Facts page={page} />
        {page.synopsis && <p className="max-w-[60ch] text-base text-pretty text-soft">{page.synopsis}</p>}
        {page.cast.length > 0 && <p className="text-sm text-pretty text-pencil">Starring {list(page.cast)}</p>}
        <div className="flex flex-wrap items-center gap-2 pt-1">
          {primary ? (
            <Link href={playPath(primary.video)} className={buttonClass({ variant: "primary", size: "large" })}>
              <PlayIcon aria-hidden="true" className="size-4 fill-paper" />
              {primary.label}
              {primary.left && <span className="font-normal text-paper/65 tabular-nums">{primary.left}</span>}
            </Link>
          ) : (
            <p className="text-sm text-pencil">No episode has aired yet.</p>
          )}
          {cast && primary && <CastButton look="page" start={{ video: primary.video }} />}
          <SaveButton page={page} onChange={onChange} />
        </div>
      </section>

      {listed && (
        <Sources
          key={listed}
          video={listed}
          label={listedEpisode ? episodeCode(listedEpisode) : null}
          kind={page.kind === "film" ? "film" : "episode"}
          open={sources !== null}
        />
      )}
      {page.kind === "film" && (
        <>
          <FilmFacts page={page} />
          <FilmRail page={page} />
        </>
      )}
      {page.kind === "series" && (
        <>
          <SeriesRow page={page} shownSeason={shownSeason} next={primary?.video ?? null} onSeason={onSeason} />
          <SeriesRail page={page} />
        </>
      )}
    </main>
  );
}
