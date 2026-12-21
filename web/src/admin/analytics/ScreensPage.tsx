import { useEffect } from "react";
import { setTitle } from "../../lib/brand";
import { Header } from "../../ui/Header";
import { Skeleton } from "../../ui/Skeleton";
import { BackLink } from "./parts";
import { TITLES } from "./words";

export function ScreensPage(_props: { query: string }) {
  useEffect(() => setTitle(TITLES.signedIn, true), []);
  return (
    <div className="shell flex min-h-dvh flex-col">
      <Header current="admin" />
      <main className="flex flex-col gap-6 pb-20">
        <section aria-labelledby="all-in-h" className="pt-6">
          <BackLink />
          <h1
            id="all-in-h"
            className="mt-2 text-[clamp(2rem,3.2vw,2.75rem)] leading-[1.1] font-semibold tracking-[-0.026em] text-ink"
          >
            {TITLES.signedIn}
          </h1>
          <Skeleton className="mt-2.5 h-4 w-48 max-w-full" />
        </section>
        <section aria-label="All signed in screens">
          <div aria-hidden="true" className="flex flex-col gap-2">
            <Skeleton className="h-9 w-72 max-w-full" />
            <Skeleton className="h-[440px] w-full" />
          </div>
        </section>
      </main>
    </div>
  );
}
