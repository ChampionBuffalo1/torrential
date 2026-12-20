import { ArrowUpRightIcon } from "@heroicons/react/24/outline";
import type { Kind } from "../api";
import { buttonClass } from "../ui/Button";

interface Props {
  id: string;
  kind: Kind;
  tmdb?: number | null;
  tvdb?: number | null;
}

/** Links to the title's pages on IMDb, TMDB and, for a series, TVDB. */
export function OutsideLinks({ id, kind, tmdb = null, tvdb = null }: Props) {
  const links: Array<[string, string]> = [["IMDb", `https://www.imdb.com/title/${id}/`]];
  if (tmdb !== null) links.push(["TMDB", `https://www.themoviedb.org/${kind === "series" ? "tv" : "movie"}/${tmdb}`]);
  if (kind === "series" && tvdb !== null) links.push(["TVDB", `https://thetvdb.com/dereferrer/series/${tvdb}`]);
  return (
    <div className="flex flex-wrap gap-2 pt-1">
      {links.map(([label, href]) => (
        <a
          key={label}
          href={href}
          target="_blank"
          rel="noreferrer"
          className={`${buttonClass({ variant: "secondary" })} leading-[normal]`}
        >
          {label}
          <ArrowUpRightIcon aria-hidden="true" className="size-3 text-pencil" />
        </a>
      ))}
    </div>
  );
}
