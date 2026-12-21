import { useEffect } from "react";
import type { ApiError } from "../../api";
import { setTitle } from "../../lib/brand";
import { navigate, screensPath } from "../../router";
import { useSearchText } from "../../search/SearchField";
import { Button } from "../../ui/Button";
import { Header } from "../../ui/Header";
import { Problem } from "../../ui/Problem";
import { Skeleton } from "../../ui/Skeleton";
import { BackLink, RowTable, SearchBox } from "./parts";
import { ScreenRow } from "./ScreenRow";
import { useSignedIn, useSignOut } from "./useSignOut";
import {
  ACTIONS,
  COLUMNS,
  NO_ONE_SIGNED_IN,
  NO_SCREENS_MATCH,
  SEARCH_SCREENS,
  screensSummary,
  TABLES,
  TITLES,
} from "./words";

/** Problem capitalises the engine's message, so a lead-in keeps its words in the engine's case. */
function loadFailed(problem: ApiError): ApiError {
  return { ...problem, message: `Could not load signed in screens: ${problem.message}` };
}

function LoadingRows() {
  return (
    <div aria-hidden="true" className="flex flex-col">
      <div className="h-[30px] max-sm:hidden" />
      {Array.from({ length: 8 }, (_, row) => (
        <div
          key={row}
          className="flex h-[45px] items-center gap-4 border-t border-white/[0.07] py-1.5 max-sm:h-[84.5px] max-sm:py-2.5"
        >
          <div className="flex min-w-0 flex-col gap-0.5">
            <Skeleton className="h-4 w-24" />
            <Skeleton className="h-3 w-32" />
          </div>
        </div>
      ))}
    </div>
  );
}

export function ScreensPage({ query }: { query: string }) {
  useEffect(() => setTitle(TITLES.signedIn, true), []);
  const { value, problem, retry } = useSignedIn();
  const { ask, dialog } = useSignOut();
  const search = useSearchText(query, (words) => navigate(screensPath(words), { replace: true }));
  const needle = search.text.trim().toLowerCase();
  const sessions = value?.sessions ?? null;
  const shown =
    sessions?.filter(
      (session) => !needle || `${session.person} ${session.browser ?? ""}`.toLowerCase().includes(needle),
    ) ?? null;
  const summary =
    value === null
      ? null
      : screensSummary(
          value.sessions.length,
          new Set(value.sessions.map((session) => session.person)).size,
          value.people,
        );

  return (
    <div className="flex min-h-dvh flex-col">
      <Header current="admin" />
      <main className="shell flex flex-col gap-6 pb-20">
        <section aria-labelledby="all-in-h" className="pt-6 max-sm:pt-2">
          <BackLink />
          <h1
            id="all-in-h"
            className="mt-2 text-[clamp(2rem,3.2vw,2.75rem)] leading-[1.1] font-semibold tracking-[-0.026em] text-ink"
          >
            {TITLES.signedIn}
          </h1>
          {summary !== null ? (
            <p className="mt-2.5 text-[14px] leading-[1.45] tabular-nums">{summary}</p>
          ) : problem === null ? (
            <Skeleton className="mt-2.5 h-[20.3px] w-48 max-w-full" />
          ) : null}
        </section>
        <section aria-label={TABLES.signedIn}>
          <SearchBox
            label={SEARCH_SCREENS.label}
            placeholder={SEARCH_SCREENS.placeholder}
            value={search.text}
            onChange={search.setText}
            className="mb-2.5 block w-[280px] max-w-full max-sm:w-full max-sm:max-w-none"
          />
          {problem !== null && value === null ? (
            <div className="flex flex-wrap items-center gap-4 border-t border-white/[0.07] py-[13px]">
              <Problem problem={loadFailed(problem)} />
              <Button onClick={retry}>{ACTIONS.tryAgain}</Button>
            </div>
          ) : sessions === null || shown === null ? (
            <LoadingRows />
          ) : sessions.length === 0 ? (
            <p className="m-0 border-t border-white/[0.07] py-[13px] text-[14px] leading-[1.45] text-pencil">
              {NO_ONE_SIGNED_IN}
            </p>
          ) : (
            <>
              <RowTable
                label={TABLES.signedIn}
                variant="screens"
                columns={[
                  { label: COLUMNS.person, width: "20%" },
                  { label: COLUMNS.screen, width: "28%" },
                  { label: COLUMNS.lastSeen, width: "20%" },
                  { label: COLUMNS.address, width: "20%" },
                  { label: <span className="sr-only">{COLUMNS.signOut}</span>, width: "12%", align: "right" },
                ]}
              >
                {shown.map((session) => (
                  <ScreenRow key={session.id} session={session} onSignOut={ask} />
                ))}
              </RowTable>
              {shown.length === 0 && (
                <p className="m-0 border-t border-white/[0.07] py-[13px] text-[14px] leading-[1.45] text-pencil">
                  {NO_SCREENS_MATCH}
                </p>
              )}
            </>
          )}
        </section>
      </main>
      {dialog}
    </div>
  );
}
