import { useEffect } from "react";
import { setTitle } from "../../lib/brand";
import { Header } from "../../ui/Header";
import { Skeleton } from "../../ui/Skeleton";
import { BackLink } from "./parts";
import { type AnalyticsRange } from "./ranges";
import { TITLES } from "./words";

export function PlayedPage(_props: { range: AnalyticsRange; query: string }) {
  useEffect(() => setTitle(TITLES.whatWasPlayed, true), []);
  return (
    <div className="shell flex min-h-dvh flex-col">
      <Header current="admin" />
      <main className="flex flex-col gap-3.5 pb-10">
        <section aria-labelledby="all-played-h" className="pt-6">
          <BackLink />
          <h1
            id="all-played-h"
            className="mt-2 text-[clamp(2rem,3.2vw,2.75rem)] leading-[1.1] font-semibold tracking-[-0.026em] text-ink"
          >
            {TITLES.whatWasPlayed}
          </h1>
          <Skeleton className="mt-2.5 h-4 w-40 max-w-full" />
        </section>
        <section aria-label="All plays">
          <div aria-hidden="true" className="flex flex-col gap-2">
            <Skeleton className="h-9 w-full max-w-md" />
            <Skeleton className="h-[480px] w-full" />
          </div>
        </section>
      </main>
    </div>
  );
}
