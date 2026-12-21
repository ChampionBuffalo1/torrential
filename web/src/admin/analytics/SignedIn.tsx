import type { ApiError } from "../../api";
import { screensPath } from "../../router";
import { Button } from "../../ui/Button";
import { Problem } from "../../ui/Problem";
import { Skeleton } from "../../ui/Skeleton";
import { SectionHeading } from "./parts";
import { useSignedIn, useSignOut } from "./useSignOut";
import {
  ACTIONS,
  NO_ONE_SIGNED_IN,
  screensSummary,
  SEE_MORE_SCREENS,
  signOutLabel,
  THIS_BROWSER,
  TITLES,
} from "./words";

/** Problem capitalises the engine's message, so a lead-in keeps its words in the engine's case. */
function loadFailed(problem: ApiError): ApiError {
  return { ...problem, message: `Could not load who is signed in: ${problem.message}` };
}

function Loading() {
  return (
    <div aria-hidden="true" className="flex flex-col">
      <Skeleton className="mb-2.5 h-[18.9px] w-48 max-w-full" />
      {[0, 1, 2, 3].map((row) => (
        <div key={row} className="flex items-center justify-between gap-3 border-t border-white/[0.07] py-[11px]">
          <div className="flex min-w-0 flex-col">
            <Skeleton className="h-[20.3px] w-24 max-w-full" />
            <Skeleton className="h-[18.9px] w-32 max-w-full" />
          </div>
          <Skeleton className="h-8 w-[51px]" />
        </div>
      ))}
    </div>
  );
}

export function SignedIn() {
  const { value, problem, retry } = useSignedIn();
  const { ask, dialog } = useSignOut();
  const heading = (
    <SectionHeading
      id="in-h"
      title={TITLES.signedIn}
      more={{ kind: "link", href: screensPath(), label: SEE_MORE_SCREENS }}
    />
  );

  if (value === null) {
    return (
      <>
        {heading}
        {problem === null ? (
          <Loading />
        ) : (
          <div className="flex flex-col items-start gap-2">
            <Problem problem={loadFailed(problem)} />
            <Button size="small" onClick={retry}>
              {ACTIONS.tryAgain}
            </Button>
          </div>
        )}
      </>
    );
  }

  const { sessions, people } = value;
  const peopleIn = new Set(sessions.map((session) => session.person)).size;
  const shown = sessions.slice(0, 4);
  return (
    <>
      {heading}
      <p className="mt-0 mb-2.5 text-[13px] leading-[1.45] text-pencil">
        {screensSummary(sessions.length, peopleIn, people)}
      </p>
      {shown.length === 0 ? (
        <p className="m-0 text-[14px] leading-[1.45] text-pencil">{NO_ONE_SIGNED_IN}</p>
      ) : (
        <ul className="m-0 list-none p-0 leading-[1.45] tabular-nums">
          {shown.map((session) => (
            <li
              key={session.id}
              className="flex items-center justify-between gap-3 border-t border-white/[0.07] py-[11px]"
            >
              <div className="min-w-0 wrap-anywhere">
                <div className="text-[14px] font-medium text-ink">{session.person}</div>
                <div className="text-[13px] text-pencil">{session.browser ?? "Unknown browser"}</div>
              </div>
              {session.this_browser ? (
                <span className="shrink-0 text-[13px] whitespace-nowrap text-pencil">{THIS_BROWSER}</span>
              ) : (
                <button
                  type="button"
                  aria-label={signOutLabel(session.person, session.browser)}
                  onClick={() => ask(session)}
                  className="min-h-8 shrink-0 text-[13px] font-medium whitespace-nowrap text-error hover:bg-transparent hover:text-action pointer-coarse:min-h-11"
                >
                  {ACTIONS.signOut}
                </button>
              )}
            </li>
          ))}
        </ul>
      )}
      {dialog}
    </>
  );
}
