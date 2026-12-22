import { useEffect } from "react";
import { setTitle } from "../../lib/brand";
import { analyticsPath, navigate } from "../../router";
import { Header } from "../../ui/Header";
import { MostWatched } from "./MostWatched";
import { NeedsALook } from "./NeedsALook";
import { Now } from "./Now";
import { PlayingNow } from "./PlayingNow";
import { type AnalyticsRange } from "./ranges";
import { Server } from "./Server";
import { SignedIn } from "./SignedIn";
import { useLive } from "./useLive";
import { Watching } from "./Watching";
import { WhatWasPlayed } from "./WhatWasPlayed";
import { TITLES } from "./words";

export function AnalyticsPage({ range, plays }: { range: AnalyticsRange; plays: AnalyticsRange }) {
  useEffect(() => setTitle(TITLES.analytics, true), []);
  const setRange = (next: AnalyticsRange) => navigate(analyticsPath({ range: next, plays }));
  const setPlays = (next: AnalyticsRange) => navigate(analyticsPath({ range, plays: next }));
  const live = useLive();
  return (
    <div className="flex min-h-dvh flex-col">
      <Header current="admin" />
      <main className="shell flex flex-col gap-[52px] pb-20 leading-[1.45] max-sm:gap-10 max-sm:pb-12">
        <section aria-labelledby="now" className="pt-9 max-sm:pt-6">
          <Now live={live} />
        </section>
        <section id="look" aria-labelledby="look-h">
          <NeedsALook />
        </section>
        <section aria-labelledby="playing-h">
          <PlayingNow live={live} />
        </section>
        <section aria-labelledby="watch-h" className="flex flex-wrap items-start gap-x-14 gap-y-11 max-sm:gap-y-10">
          <div className="min-w-0 max-w-full flex-[999_1_560px]">
            <Watching range={range} onRange={setRange} />
          </div>
          <aside
            aria-labelledby="most-h"
            className="min-w-0 max-w-full flex-[1_1_300px] max-sm:basis-full sm:max-w-[360px]"
          >
            <MostWatched range={range} />
          </aside>
        </section>
        <section className="flex flex-wrap items-start gap-x-14 gap-y-11 max-sm:gap-y-10">
          <div id="played" role="region" aria-labelledby="played-h" className="min-w-0 max-w-full flex-[999_1_560px]">
            <WhatWasPlayed range={plays} onRange={setPlays} />
          </div>
          <aside
            id="signed-in"
            aria-labelledby="in-h"
            className="min-w-0 max-w-full flex-[1_1_300px] max-sm:basis-full sm:max-w-[360px]"
          >
            <SignedIn />
          </aside>
        </section>
        <section id="server" aria-labelledby="server-h">
          <Server />
        </section>
      </main>
    </div>
  );
}
