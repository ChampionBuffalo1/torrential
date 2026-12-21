import { useEffect } from "react";
import { setTitle } from "../../lib/brand";
import { Header } from "../../ui/Header";
import { Skeleton } from "../../ui/Skeleton";
import { BackLink } from "./parts";
import { type PlayKind } from "./ranges";
import { TITLES } from "./words";

export function PlayingPage(_props: { query: string; kind: PlayKind }) {
  useEffect(() => setTitle(TITLES.playingNow, true), []);
  return (
    <div className="shell flex min-h-dvh flex-col">
      <Header current="admin" />
      <main className="flex flex-col gap-7 pb-20">
        <section aria-labelledby="all-live-h" className="pt-6">
          <BackLink />
          <h1
            id="all-live-h"
            className="mt-2 text-[clamp(2rem,3.2vw,2.75rem)] leading-[1.1] font-semibold tracking-[-0.026em] text-ink"
          >
            {TITLES.playingNow}
          </h1>
          <Skeleton className="mt-2.5 h-4 w-56 max-w-full" />
        </section>
        <section aria-label="All streams">
          <div aria-hidden="true" className="flex flex-col gap-2">
            <Skeleton className="h-9 w-full" />
            <Skeleton className="h-[520px] w-full" />
          </div>
        </section>
      </main>
    </div>
  );
}
