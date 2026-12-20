import { artUrl, type Continue } from "../api";
import { Blank, Picture } from "../titles/Picture";
import { useTitle } from "../titles/useTitle";
import { episodeCode, episodeName } from "../titles/words";
import { continueLeft } from "./ContinueWatching";

/** The full-width backdrop behind the TV home hero. */
export function TvBackdrop({ item }: { item: Continue }) {
  return (
    <div aria-hidden="true" className="absolute inset-x-0 top-0 -z-10 h-[30rem] overflow-hidden bg-raised">
      <Picture
        src={artUrl(item.title.id, "background")}
        alt=""
        className="size-full object-cover"
        fallback={<Blank kind={item.title.kind} />}
        priority
      />
      <div className="absolute inset-0 bg-linear-to-r from-paper/97 via-paper/70 via-38% to-transparent to-70%" />
      <div className="absolute inset-0 bg-linear-to-t from-paper from-0% to-transparent to-40%" />
    </div>
  );
}

/** The focused or first Continue title, read from across the room. */
export function TvHero({ item }: { item: Continue }) {
  const [state] = useTitle(item.title.id);
  const synopsis = state.kind === "ready" ? state.page.synopsis : null;
  const kind = item.title.kind === "series" ? "SERIES" : "FILM";
  const episode = item.episode;
  const line = episode
    ? `${episodeCode(episode)} · ${episodeName(episode)} · ${continueLeft(item)}`
    : [item.title.year, continueLeft(item) === "Not started" ? null : continueLeft(item)].filter(Boolean).join(" · ");

  return (
    <div className="flex max-w-[36.6667rem] flex-col gap-[0.75rem] pt-[2.9167rem]">
      <div className="text-[0.8333rem] leading-[normal] font-bold tracking-[0.12em] text-soft">
        {kind} <span className="text-pencil">·</span> <span className="text-warn">CONTINUE WATCHING</span>
      </div>
      <h1 className="text-[4rem] leading-none font-bold tracking-[0.14em] text-ink uppercase">{item.title.name}</h1>
      <div className="text-[1rem] leading-[normal] text-soft">{line}</div>
      {synopsis && <p className="text-[1rem] leading-[1.5] text-soft">{synopsis}</p>}
    </div>
  );
}
