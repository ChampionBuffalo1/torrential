import { ArrowPathIcon, UsersIcon } from "@heroicons/react/20/solid";
import { useEffect, useState } from "react";
import { setTitle } from "../../lib/brand";
import { analyticsPath, Link, navigate } from "../../router";
import { Button, buttonClass } from "../../ui/Button";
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
import { ACTIONS, TITLES } from "./words";

/** Asks for the whole page again. The icon turns once for each press. */
function Refresh({ count, onClick }: { count: number; onClick: () => void }) {
  return (
    <Button onClick={onClick} aria-label={ACTIONS.refresh} className="shrink-0">
      <ArrowPathIcon
        key={count}
        aria-hidden="true"
        className={`size-4 fill-current ${count > 0 ? "motion-safe:animate-[spin_.6s_ease-out]" : ""}`}
      />
      <span className="max-sm:hidden">{ACTIONS.refresh}</span>
    </Button>
  );
}

export function AnalyticsPage({ range, plays }: { range: AnalyticsRange; plays: AnalyticsRange }) {
  useEffect(() => setTitle(TITLES.analytics, true), []);
  const setRange = (next: AnalyticsRange) => navigate(analyticsPath({ range: next, plays }));
  const setPlays = (next: AnalyticsRange) => navigate(analyticsPath({ range, plays: next }));
  const live = useLive();
  // Counts presses of Refresh. Each section asks again when it changes.
  const [refresh, setRefresh] = useState(0);
  const refreshAll = () => {
    setRefresh((count) => count + 1);
    live.again();
  };
  return (
    <div className="flex min-h-dvh flex-col">
      <Header current="admin" />
      <main className="shell flex flex-col gap-[52px] pb-20 leading-[1.45] max-sm:gap-10 max-sm:pb-12">
        <section aria-labelledby="now" className="flex items-start justify-between gap-4 pt-9 max-sm:pt-6">
          <div className="min-w-0 flex-1">
            <Now live={live} refresh={refresh} />
          </div>
          <div className="mt-1.5 flex shrink-0 gap-2">
            <Link href="/admin/people" aria-label={TITLES.people} className={buttonClass({})}>
              <UsersIcon aria-hidden="true" className="size-4 fill-current" />
              <span className="max-sm:hidden">{TITLES.people}</span>
            </Link>
            <Refresh count={refresh} onClick={refreshAll} />
          </div>
        </section>
        <NeedsALook refresh={refresh} />
        <section aria-labelledby="playing-h">
          <PlayingNow live={live} />
        </section>
        <section aria-labelledby="watch-h" className="flex flex-wrap items-start gap-x-14 gap-y-11 max-sm:gap-y-10">
          <div className="min-w-0 max-w-full flex-[999_1_560px]">
            <Watching range={range} onRange={setRange} refresh={refresh} />
          </div>
          <aside
            aria-labelledby="most-h"
            className="min-w-0 max-w-full flex-[1_1_300px] max-sm:basis-full sm:max-w-[360px]"
          >
            <MostWatched range={range} refresh={refresh} />
          </aside>
        </section>
        <section className="flex flex-wrap items-start gap-x-14 gap-y-11 max-sm:gap-y-10">
          <div id="played" role="region" aria-labelledby="played-h" className="min-w-0 max-w-full flex-[999_1_560px]">
            <WhatWasPlayed range={plays} onRange={setPlays} refresh={refresh} />
          </div>
          <aside
            id="signed-in"
            aria-labelledby="in-h"
            className="min-w-0 max-w-full flex-[1_1_300px] max-sm:basis-full sm:max-w-[360px]"
          >
            <SignedIn refresh={refresh} />
          </aside>
        </section>
        <section id="server" aria-labelledby="server-h">
          <Server refresh={refresh} />
        </section>
      </main>
    </div>
  );
}
