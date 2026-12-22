import { Fragment } from "react";
import { sessions, watching } from "../../api";
import { useAnswer } from "../../lib/useLatest";
import { Button } from "../../ui/Button";
import { Skeleton } from "../../ui/Skeleton";
import type { LiveStream } from "../../wire";
import { Problem } from "./parts";
import type { Live } from "./useLive";
import { useSignOuts } from "./useSignOut";
import { ACTIONS, liveLine, screensSignedIn, watchedToday, watchingHeading } from "./words";

/** People whose stream is not paused, counting each private stream as one. */
function peopleWatching(streams: LiveStream[]): number {
  const named = new Set<string>();
  let privateStreams = 0;
  for (const stream of streams) {
    if (stream.state === "paused") continue;
    if (stream.person === null) privateStreams += 1;
    else named.add(stream.person);
  }
  return named.size + privateStreams;
}

function Loading() {
  return (
    <div aria-hidden="true" className="flex flex-col gap-2.5">
      <Skeleton className="h-[35.2px] w-72 max-w-full sm:h-[48.4px]" />
      <Skeleton className="h-[20.3px] w-56 max-w-full max-sm:h-[40.6px]" />
    </div>
  );
}

export function Now({ live, refresh }: { live: Live; refresh: number }) {
  const signOuts = useSignOuts();
  const sessionsAnswer = useAnswer((signal) => sessions(null, signal), [], signOuts + refresh);
  const watchAnswer = useAnswer((signal) => watching("24h", signal), [], refresh);

  const { streams } = live;
  if (streams === null) {
    if (live.problem === null) return <Loading />;
    return (
      <div id="now" className="flex flex-col items-start gap-3">
        <Problem problem={live.problem} what="who is watching" />
        <Button onClick={live.again}>{ACTIONS.tryAgain}</Button>
      </div>
    );
  }

  const buffering = streams.filter((stream) => stream.state === "buffering").length;
  const paused = streams.filter((stream) => stream.state === "paused").length;
  const signedIn = sessionsAnswer.value?.sessions.length ?? null;
  const watch = watchAnswer.value;

  const parts = streams.length > 0 ? [liveLine(buffering, paused)] : [];
  if (signedIn !== null) parts.push(screensSignedIn(signedIn));
  if (watch?.tracking === "on") parts.push(watchedToday(watch.today));

  return (
    <>
      <h1
        id="now"
        className="m-0 text-[length:clamp(32px,3.2cqw,44px)] leading-[1.1] font-semibold tracking-[-.026em] text-balance text-ink"
      >
        {watchingHeading(peopleWatching(streams))}
      </h1>
      <p className="mt-2.5 mb-0 flex min-h-[1.45em] flex-wrap gap-x-2 gap-y-0.5 text-sm leading-[1.45] tabular-nums text-soft max-sm:block">
        {parts.map((part, at) => (
          <Fragment key={part}>
            {at > 0 && (
              <>
                <span aria-hidden="true" className="text-pencil max-sm:ml-[0.3em]">
                  ·
                </span>{" "}
              </>
            )}
            <span className="max-sm:whitespace-nowrap">{part}</span>
          </Fragment>
        ))}
      </p>
    </>
  );
}
