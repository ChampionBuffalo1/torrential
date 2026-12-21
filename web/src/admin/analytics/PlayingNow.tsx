import { playingPath } from "../../router";
import { Skeleton } from "../../ui/Skeleton";
import { SectionHeading } from "./parts";
import { SEE_MORE_LIVE, TITLES } from "./words";

export function PlayingNow() {
  return (
    <>
      <SectionHeading
        id="playing-h"
        title={TITLES.playingNow}
        more={{ kind: "link", href: playingPath(), label: SEE_MORE_LIVE }}
      />
      <div aria-hidden="true" className="mt-2 flex flex-col gap-2">
        <Skeleton className="h-5 w-full" />
        <Skeleton className="h-[260px] w-full" />
      </div>
    </>
  );
}
