import type { ApiError, LiveStream } from "../../api";
import { Button } from "../../ui/Button";
import { Problem } from "../../ui/Problem";
import { Bar, CELL, RowTable, type TableColumn } from "./parts";
import { ACTIONS, COLUMNS, stateMark, TITLES, watchedLine } from "./words";

/** What an incognito stream says in place of the person, title and screen the engine hides. */
const SOMEONE = "Someone";
const PRIVATE_TITLE = "Private session";
const PRIVATE_DETAIL = "title hidden";
const INCOGNITO_SCREEN = "Incognito";

export function streamText(stream: LiveStream): {
  person: string;
  title: string;
  detail: string | null;
  screen: string;
} {
  return {
    person: stream.person ?? SOMEONE,
    title: stream.what?.name ?? PRIVATE_TITLE,
    detail: stream.what === null ? PRIVATE_DETAIL : (stream.what.detail ?? null),
    screen: stream.screen ?? INCOGNITO_SCREEN,
  };
}

const LIVE_COLUMNS: TableColumn[] = [
  { label: COLUMNS.person, width: "13%" },
  { label: COLUMNS.title, width: "36%" },
  { label: COLUMNS.progress, width: "13%" },
  { label: COLUMNS.watched, width: "20%" },
  { label: COLUMNS.screen, width: "18%" },
];

const SPINNER = "block size-3.5 motion-safe:animate-spin motion-safe:[animation-duration:1.2s]";

/** One live stream: who, what, how far in, and whether it is waiting to buffer or paused. */
export function StreamRow({ stream }: { stream: LiveStream }) {
  const { person, title, detail, screen } = streamText(stream);
  const mark = stateMark(stream.state, stream.since);
  const tone = stream.state === "buffering" ? "warn" : stream.state === "paused" ? "pencil" : "action";
  const fraction = stream.duration !== null && stream.duration > 0 ? stream.position / stream.duration : 0;
  return (
    <tr>
      <th
        scope="row"
        className={`${CELL.live} text-[14px] leading-[1.45] font-medium text-ink max-sm:col-start-1 max-sm:row-start-2 max-sm:text-[13px] max-sm:font-normal max-sm:text-soft`}
      >
        {person}
      </th>
      <td
        className={`${CELL.live} text-[14px] leading-[1.45] max-sm:col-start-1 max-sm:col-end-3 max-sm:row-start-1 max-sm:overflow-hidden max-sm:pr-3 max-sm:text-[15px] max-sm:text-ellipsis max-sm:whitespace-nowrap`}
      >
        <span className="text-ink max-sm:font-medium">{title}</span>
        {detail !== null && (
          <>
            {" "}
            <span className="text-[13px] leading-[1.45] text-pencil">{detail}</span>
          </>
        )}
      </td>
      <td className={`${CELL.live} max-sm:contents`}>
        <div className="flex items-center gap-3 max-sm:contents">
          <Bar
            fraction={fraction}
            tone={tone}
            className="w-[72px] flex-none max-sm:col-start-1 max-sm:col-end-4 max-sm:row-start-3 max-sm:mt-2 max-sm:w-full"
          />
          {mark !== null && (
            <span
              role="img"
              aria-label={mark}
              title={mark}
              className={`flex-none max-sm:col-start-3 max-sm:row-start-1 max-sm:justify-self-end ${
                stream.state === "buffering" ? "text-warn" : "text-pencil"
              }`}
            >
              {stream.state === "buffering" ? (
                <svg
                  aria-hidden="true"
                  width="14"
                  height="14"
                  viewBox="0 0 16 16"
                  fill="none"
                  stroke="currentColor"
                  strokeWidth={2}
                  strokeLinecap="round"
                  className={SPINNER}
                >
                  <circle cx="8" cy="8" r="6" opacity=".3" />
                  <path d="M8 2a6 6 0 0 1 6 6" />
                </svg>
              ) : (
                <svg
                  aria-hidden="true"
                  width="14"
                  height="14"
                  viewBox="0 0 16 16"
                  fill="none"
                  stroke="currentColor"
                  strokeWidth={2}
                  strokeLinecap="round"
                  className="block size-3.5"
                >
                  <path d="M5.5 3.5v9M10.5 3.5v9" />
                </svg>
              )}
            </span>
          )}
        </div>
      </td>
      <td
        className={`${CELL.live} whitespace-nowrap text-[14px] leading-[1.45] max-sm:col-start-3 max-sm:row-start-2 max-sm:text-[13px] max-sm:text-right`}
      >
        {watchedLine(stream.position, stream.duration)}
      </td>
      <td
        className={`${CELL.live} text-[14px] leading-[1.45] max-sm:col-start-2 max-sm:row-start-2 max-sm:overflow-hidden max-sm:pr-3 max-sm:text-[13px] max-sm:text-ellipsis max-sm:whitespace-nowrap max-sm:text-pencil max-sm:before:mx-[6px] max-sm:before:content-['·']`}
      >
        {screen}
      </td>
    </tr>
  );
}

/** The stream table, shared by the overview's Playing now section and the Playing now page. */
export function StreamTable({ label, streams }: { label: string; streams: LiveStream[] }) {
  return (
    <div className="[&_thead_th]:leading-[1.45]">
      <RowTable label={label} variant="live" columns={LIVE_COLUMNS}>
        {streams.map((stream) => (
          <StreamRow key={stream.id} stream={stream} />
        ))}
      </RowTable>
    </div>
  );
}

/** A failed live ask, with a way to ask again. */
export function LiveProblem({ problem, onRetry }: { problem: ApiError | null; onRetry: () => void }) {
  if (problem === null) return null;
  return (
    <div className="mt-2 flex flex-col items-start gap-2.5">
      <Problem problem={{ ...problem, message: `${TITLES.playingNow}: ${problem.message}` }} />
      <Button onClick={onRetry}>{ACTIONS.tryAgain}</Button>
    </div>
  );
}
