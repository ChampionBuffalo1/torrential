import { CheckIcon } from "@heroicons/react/16/solid";
import { artUrl, type EpisodeInfo, type TitlePage, type Watched } from "../api";
import { day, minutesLeft } from "../lib/format";
import { videoOf } from "../lib/video";
import { Link, navigate, playPath, titlePath } from "../router";
import { Meter } from "../ui/Meter";
import { Select } from "../ui/Select";
import { Blank, Picture } from "./Picture";
import { episodeName, finaleOf, seasonName, seasonSpan } from "./words";

/** The regular seasons in order, then the specials. */
export function seasonOrder(page: TitlePage): number[] {
  const numbers = page.seasons.map((season) => season.number);
  return [...numbers.filter((n) => n > 0), ...numbers.filter((n) => n === 0)];
}

/** A select of a series' seasons: the regular seasons in order, then the specials. */
export function SeasonPicker({
  page,
  season,
  onSeason,
}: {
  page: TitlePage;
  season: number;
  onSeason: (season: number) => void;
}) {
  return (
    <Select
      label="Season"
      hideLabel
      value={String(season)}
      options={seasonOrder(page).map((number): [string, string] => [String(number), seasonName(number)])}
      onChange={(number) => onSeason(Number(number))}
      className="font-medium sm:py-1.5"
    />
  );
}

function facts(episode: EpisodeInfo, watched: Watched | undefined, next: boolean, finale: number | null): string {
  if (!episode.has_aired) return episode.aired === null ? "Not announced yet" : `Airs ${day(episode.aired)}`;
  const left =
    watched && !watched.finished && watched.duration ? minutesLeft(watched.position, watched.duration) : null;
  return [day(episode.aired!), left, next ? "Up next" : null, episode.episode === finale ? "Season finale" : null]
    .filter(Boolean)
    .join(" · ");
}

const ROW =
  "grid grid-cols-[--spacing(32)_minmax(0,1fr)] items-start gap-x-4 gap-y-2 rounded-lg p-2 sm:grid-cols-[--spacing(44)_minmax(0,1fr)]";

function EpisodeRow({
  id,
  episode,
  watched,
  next,
  finale,
}: {
  id: string;
  episode: EpisodeInfo;
  watched: Watched | undefined;
  next: boolean;
  finale: number | null;
}) {
  const aired = episode.has_aired;
  const video = videoOf(id, episode);
  const started = watched && !watched.finished && watched.duration ? watched.position / watched.duration : null;
  const body = (
    <>
      <div className="relative aspect-video overflow-hidden rounded-md bg-raised outline-1 -outline-offset-1 outline-white/10 sm:row-span-2">
        <Picture
          src={episode.thumbnail ? artUrl(id, episode) : null}
          alt=""
          className="absolute inset-0 size-full object-cover"
          fallback={<Blank kind="series" />}
        />
        {started !== null && (
          <div className="absolute inset-x-0 bottom-0 bg-linear-to-t from-black/70 to-transparent px-2 pt-4 pb-2">
            <Meter fraction={started} label="Watched" />
          </div>
        )}
      </div>
      <div className="flex min-w-0 flex-col gap-0.5 sm:pt-0.5">
        <div className="flex items-start gap-2">
          <p className="min-w-0 flex-1 text-base font-medium text-pretty text-ink sm:text-sm">
            <span className="text-pencil tabular-nums">{episode.episode}.</span> {episodeName(episode)}
          </p>
          {watched?.finished && <CheckIcon aria-label="Watched" className="h-lh w-4 shrink-0 fill-action" />}
        </div>
        <p className="text-sm text-pencil tabular-nums">{facts(episode, watched, next, finale)}</p>
      </div>
      {episode.overview && (
        <p className="line-clamp-2 text-base text-pretty text-soft max-sm:col-span-full sm:col-start-2 sm:text-sm">
          {episode.overview}
        </p>
      )}
    </>
  );
  return (
    <li>
      {aired ? (
        <Link
          href={playPath(video)}
          aria-current={next ? "true" : undefined}
          onClick={(event) => {
            if (
              event.defaultPrevented ||
              event.button !== 0 ||
              event.metaKey ||
              event.ctrlKey ||
              event.shiftKey ||
              event.altKey
            )
              return;
            // Replaces the title entry so Back from the player lands on this episode's sources.
            navigate(titlePath(id, { season: episode.season, sources: video }), { replace: true });
          }}
          className={`${ROW} hover:bg-white/5`}
        >
          {body}
        </Link>
      ) : (
        <div aria-disabled="true" title="This episode has not aired" className={`${ROW} opacity-50`}>
          {body}
        </div>
      )}
    </li>
  );
}

interface Props {
  page: TitlePage;
  season: number;
  onSeason: (season: number) => void;
  /** The episode Play plays. */
  next: string | null;
}

/** A series' episodes, one season at a time. */
export function Episodes({ page, season, onSeason, next }: Props) {
  const shown = page.seasons.find((s) => s.number === season) ?? page.seasons[0];
  const watched = new Map(page.watched.map((entry) => [entry.video, entry]));
  if (!shown) return null;
  const finale = finaleOf(page, shown.number);
  return (
    <section aria-labelledby="episodes" className="flex flex-col gap-3">
      <div className="flex items-center justify-between gap-4">
        <div className="flex flex-col gap-0.5">
          <h2 id="episodes" className="text-lg font-medium text-ink">
            Episodes
          </h2>
          <p className="text-[13px] leading-[normal] text-pencil tabular-nums">{seasonSpan(shown)}</p>
        </div>
        <SeasonPicker page={page} season={shown.number} onSeason={onSeason} />
      </div>
      <ol role="list" aria-label={seasonName(shown.number)} className="-mx-2 flex flex-col gap-1">
        {shown.episodes.map((episode) => {
          const video = videoOf(page.id, episode);
          return (
            <EpisodeRow
              key={video}
              id={page.id}
              episode={episode}
              watched={watched.get(video)}
              next={video === next}
              finale={finale}
            />
          );
        })}
      </ol>
    </section>
  );
}
