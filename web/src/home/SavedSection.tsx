import type { TitleCard } from "../api";
import { count } from "../lib/format";
import { TitleGrid } from "../titles/TitleGrid";

/** The titles saved for later, in the wide grid. */
export function SavedSection({ titles }: { titles: TitleCard[] }) {
  if (titles.length === 0) return null;
  return (
    <section aria-labelledby="saved" className="flex flex-col gap-3.5 max-sm:gap-3 tv:gap-[0.8333rem]">
      <div className="flex min-h-8 items-center justify-between gap-4 tv:min-h-[1.3333rem]">
        <h2
          id="saved"
          className="text-lg font-semibold tracking-[-0.005em] text-ink tv:text-[1.1667rem] tv:leading-[normal]"
        >
          Saved
          <span className="ml-2 text-sm font-normal text-pencil tv:hidden">{count(titles.length, "title")}</span>
        </h2>
      </div>
      <TitleGrid titles={titles} label="Saved" columns={6} dense />
    </section>
  );
}
