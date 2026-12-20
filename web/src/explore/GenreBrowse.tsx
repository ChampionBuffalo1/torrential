import { artUrl, type CatalogItem } from "../api";
import { Link } from "../router";
import { Picture } from "../titles/Picture";
import { explorePath, type ExploreFilter, patchExplore } from "./query";
import { useGenreRow } from "./useGenres";

function TileFallback() {
  return <span aria-hidden="true" className="absolute inset-0 block bg-linear-to-br from-raised to-field" />;
}

function GenreTile({
  genre,
  active,
  href,
  art,
}: {
  genre: string;
  active: boolean;
  href: string;
  art: CatalogItem | null | undefined;
}) {
  return (
    <Link
      href={href}
      aria-current={active ? "true" : undefined}
      className={`relative block h-[104px] overflow-hidden rounded-xl bg-raised ${
        active ? "inset-ring-2 inset-ring-action" : "inset-ring inset-ring-white/8 hover:inset-ring-white/20"
      }`}
    >
      <TileFallback />
      {art && (
        <Picture
          src={artUrl(art.id, "background")}
          alt=""
          className="absolute inset-0 size-full object-cover brightness-50"
        />
      )}
      <span aria-hidden="true" className="absolute inset-0 bg-linear-to-r from-paper/92 from-0% to-paper/30 to-75%" />
      <span className="absolute bottom-3.5 left-4 text-[17px] font-semibold text-ink">{genre}</span>
    </Link>
  );
}

export function GenreBrowse({
  filter,
  onChange,
}: {
  filter: ExploreFilter;
  onChange: (change: Partial<ExploreFilter>) => void;
}) {
  const { genres, art } = useGenreRow(filter.type);

  return (
    <>
      <section className="hidden flex-col gap-3 sm:flex">
        <div className="flex min-h-8 flex-wrap items-center justify-between gap-4">
          <h2 className="text-[18px] leading-[27px] font-semibold tracking-[-0.005em] text-ink">Browse by genre</h2>
          <span className="text-[13.5px] text-pencil">Every genre is in the Genre filter</span>
        </div>
        <div className="grid grid-cols-[repeat(auto-fit,minmax(170px,1fr))] gap-3.5">
          {genres.map((genre) => {
            const active = filter.genre === genre;
            return (
              <GenreTile
                key={genre}
                genre={genre}
                active={active}
                href={explorePath(patchExplore(filter, { genre: active ? null : genre }))}
                art={art[genre]}
              />
            );
          })}
        </div>
      </section>
      <section className="flex flex-col gap-2.5 sm:hidden">
        <h2 className="text-[16px] leading-[20px] font-semibold text-ink">Browse by genre</h2>
        <div className="flex flex-wrap gap-2">
          {genres.map((genre) => {
            const active = filter.genre === genre;
            return (
              <button
                key={genre}
                type="button"
                aria-pressed={active}
                onClick={() => onChange({ genre: active ? null : genre })}
                className={`relative hit-area h-10 shrink-0 cursor-pointer rounded-full px-[13px] text-sm text-ink ${
                  active ? "bg-action/14 inset-ring-[1.5px] inset-ring-action" : "bg-raised inset-ring inset-ring-rule"
                }`}
              >
                {genre}
              </button>
            );
          })}
        </div>
      </section>
    </>
  );
}
