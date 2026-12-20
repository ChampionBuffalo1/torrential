import { PlayIcon } from "@heroicons/react/16/solid";
import { useId, useState } from "react";
import { artUrl } from "../api";
import { useCatalog } from "../lib/catalog";
import { useJobs } from "../lib/jobs";
import { useLinkMode } from "../lib/linkMode";
import { Picture } from "./Picture";

interface Props {
  id: string;
  name: string;
  trailers: string[];
  size: "large" | "small";
}

/** A film or series trailer: its still plays the first trailer in place after a press. */
export function TrailerCard({ id, name, trailers, size }: Props) {
  const headingId = useId();
  const linkMode = useLinkMode();
  const catalog = useCatalog();
  const { link } = useJobs();
  const offline = link === "lost";
  const playable = !linkMode && !offline && catalog.online === true;
  const [playing, setPlaying] = useState<string | null>(null);
  const first = trailers[0];
  if (!first) return null;
  const large = size === "large";
  const current = `${id}:${first}`;
  const active = playing === current;

  const still = (
    <>
      <Picture
        src={artUrl(id, "trailer")}
        alt=""
        className="absolute inset-0 size-full object-cover"
        fallback={<div aria-hidden="true" className="absolute inset-0 bg-raised" />}
      />
      <span aria-hidden="true" className="absolute inset-0 rounded-xl bg-paper/18 inset-ring inset-ring-white/10" />
      {playable && (
        <span
          aria-hidden="true"
          className={`absolute top-1/2 left-1/2 flex -translate-x-1/2 -translate-y-1/2 items-center justify-center rounded-full bg-ink/92 ${
            large ? "size-14" : "size-12"
          }`}
        >
          <PlayIcon aria-hidden="true" className={`fill-paper ${large ? "size-5" : "size-[1.125rem]"}`} />
        </span>
      )}
    </>
  );
  const box = "relative block aspect-video w-full overflow-hidden rounded-xl bg-raised text-ink";

  return (
    <section aria-labelledby={headingId} className={`flex flex-col ${large ? "gap-3" : "gap-2.5"}`}>
      {active ? (
        <iframe
          src={`https://www.youtube-nocookie.com/embed/${first}?autoplay=1&rel=0`}
          title={`${name} trailer`}
          allow="autoplay; encrypted-media; picture-in-picture; fullscreen"
          allowFullScreen
          referrerPolicy="strict-origin-when-cross-origin"
          className="block aspect-video w-full rounded-xl bg-raised"
        />
      ) : playable ? (
        <button type="button" aria-label="Play the trailer" onClick={() => setPlaying(current)} className={box}>
          {still}
        </button>
      ) : (
        <div className={box}>{still}</div>
      )}
      <div className="flex items-baseline justify-between gap-3">
        <h2 id={headingId} className="text-sm leading-[normal] font-medium text-ink">
          Watch the trailer
        </h2>
        <p className="text-[13px] leading-[normal] text-pencil">
          {trailers.length > 1 ? `${trailers.length} trailers · YouTube` : "YouTube"}
        </p>
      </div>
    </section>
  );
}
