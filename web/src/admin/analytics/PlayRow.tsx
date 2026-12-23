import { TrashIcon } from "@heroicons/react/20/solid";
import { artUrl, type PlayRow as Play } from "../../api";
import { Picture } from "../../titles/Picture";
import { Skeleton } from "../../ui/Skeleton";
import { Bar, CELL, TitleLink, type TableColumn } from "./parts";
import { ACTIONS, COLUMNS, deletePlayLabel, playWords, startedWhen, timeOfDay } from "./words";

export const PLAYED_COLUMNS: TableColumn[] = [
  { label: COLUMNS.title, width: "40%" },
  { label: COLUMNS.person, width: "11%" },
  { label: COLUMNS.watched, width: "24%" },
  { label: COLUMNS.started, width: "20%", align: "right" },
  { label: COLUMNS.delete, width: "5%", align: "right" },
];

const TONE = { error: "text-error", warn: "text-warn", ink: "text-ink" } as const;
const BAR_TONE = { error: "action", warn: "warn", ink: "action" } as const;

function fraction(play: Play): number {
  if (play.end.how === "failed") return 0;
  if (play.end.how === "finished") return 1;
  if (play.duration === null) return 0;
  return Math.min(1, Math.max(0, play.position / play.duration));
}

/** One logged play in the Played table, on the overview and on `/admin/played`. */
export function PlayRow({
  play,
  started,
  onDelete,
}: {
  play: Play;
  started: "time" | "when";
  onDelete: (play: Play) => void;
}) {
  const words = playWords(play);
  const when = started === "when" ? startedWhen(play.started_at) : timeOfDay(play.started_at);
  return (
    <tr>
      <th scope="row" className={`${CELL.played} font-normal max-sm:contents`}>
        <div className="group/title flex items-center gap-[14px] max-sm:contents">
          <TitleLink
            title={play.what.title}
            decorative
            className="block h-[41px] w-[72px] flex-none overflow-hidden rounded-[6px] max-sm:[grid-area:1/1/3/2] max-sm:h-[50px] max-sm:w-[88px]"
          >
            <Picture
              src={play.what.title ? artUrl(play.what.title, "background") : null}
              alt=""
              className="size-full object-cover"
              fallback={<span aria-hidden="true" className="block size-full bg-white/8" />}
            />
          </TitleLink>
          <div className="min-w-0 wrap-anywhere max-sm:[grid-area:1/2/2/4] max-sm:pl-3">
            <TitleLink
              title={play.what.title}
              className={`font-medium text-ink ${play.what.title ? "group-hover/title:underline" : ""}`}
            >
              {play.what.name}
            </TitleLink>
            {play.what.detail && <div className="text-[13px] text-pencil">{play.what.detail}</div>}
          </div>
        </div>
      </th>
      <td
        className={`${CELL.played} wrap-anywhere text-ink max-sm:[grid-area:2/2] max-sm:min-w-0 max-sm:pl-3! max-sm:text-[13px]! max-sm:text-soft!`}
      >
        {play.person}
      </td>
      <td className={`${CELL.played} max-sm:contents`}>
        <div
          className={`${TONE[words.tone]} font-medium max-sm:[grid-area:3/1/4/5] max-sm:mt-2.5 max-sm:justify-self-start max-sm:whitespace-nowrap max-sm:text-[13px]`}
        >
          {words.title}
        </div>
        <Bar
          fraction={fraction(play)}
          tone={BAR_TONE[words.tone]}
          className="mt-[5px] mb-1 max-w-[150px] max-sm:[grid-area:4/1/5/5] max-sm:mx-0! max-sm:mt-1.5! max-sm:mb-0! max-sm:max-w-none!"
        />
        <div className="text-[12px] text-pencil max-sm:[grid-area:3/1/4/5] max-sm:mt-2.5! max-sm:justify-self-end max-sm:text-right max-sm:whitespace-nowrap max-sm:text-[13px]!">
          {words.detail}
        </div>
      </td>
      <td className={`${CELL.played} text-right max-sm:contents`}>
        <div className="max-sm:[grid-area:2/4] max-sm:text-right max-sm:text-[13px]">{when}</div>
        {play.screen && (
          <div className="wrap-anywhere text-[12px] text-pencil max-sm:[grid-area:2/3] max-sm:mr-0! max-sm:mt-0! max-sm:mb-0! max-sm:min-w-0 max-sm:overflow-hidden max-sm:pr-2.5 max-sm:text-left max-sm:text-[13px]! max-sm:text-ellipsis max-sm:whitespace-nowrap max-sm:before:mx-1.5 max-sm:before:content-['·'] max-[389px]:overflow-visible! max-[389px]:whitespace-normal!">
            {play.screen}
          </div>
        )}
      </td>
      <td className={`${CELL.played} text-right max-sm:[grid-area:1/4] max-sm:self-start`}>
        <button
          type="button"
          aria-label={deletePlayLabel(play)}
          title={ACTIONS.delete}
          onClick={() => onDelete(play)}
          className="inline-grid size-8 place-items-center rounded-md text-pencil hover:text-error pointer-coarse:size-11"
        >
          <TrashIcon aria-hidden="true" className="size-4 fill-current" />
        </button>
      </td>
    </tr>
  );
}

const GHOST_TITLE = ["w-[46%]", "w-[34%]", "w-[58%]", "w-[40%]"] as const;
const GHOST_DETAIL = ["w-[30%]", "w-[42%]", "w-[26%]", "w-[36%]"] as const;

/** Placeholder rows in the shape of PlayRow, for opening and for the next page. */
export function GhostRows({ count }: { count: number }) {
  return (
    <>
      {Array.from({ length: count }, (_, at) => (
        <GhostRow key={at} at={at} />
      ))}
    </>
  );
}

function GhostRow({ at }: { at: number }) {
  const title = GHOST_TITLE[at % GHOST_TITLE.length]!;
  const detail = GHOST_DETAIL[at % GHOST_DETAIL.length]!;
  return (
    <tr aria-hidden="true">
      <th className={`${CELL.played} font-normal max-sm:contents`}>
        <div className="flex items-center gap-[14px] max-sm:contents">
          <Skeleton className="h-[41px] w-[72px] flex-none rounded-[4px]! bg-white/8! max-sm:[grid-area:1/1/3/2] max-sm:h-[50px] max-sm:w-[88px]" />
          <div className="flex-1 max-sm:[grid-area:1/2/2/5] max-sm:min-w-0 max-sm:pl-3">
            <Skeleton className={`h-[13px] rounded-[4px]! bg-white/8! ${title}`} />
            <Skeleton className={`mt-2 h-[11px] rounded-[4px]! bg-white/8! ${detail}`} />
          </div>
        </div>
      </th>
      <td className={`${CELL.played} max-sm:[grid-area:2/2] max-sm:pl-3!`}>
        <Skeleton className="h-[13px] w-12 rounded-[4px]! bg-white/8!" />
      </td>
      <td className={`${CELL.played} max-sm:contents`}>
        <Skeleton className="h-[13px] w-[70px] rounded-[4px]! bg-white/8! max-sm:[grid-area:3/1/4/5] max-sm:mt-2.5 max-sm:justify-self-start" />
        <Skeleton className="my-[9px] h-[3px] w-[150px] max-w-full rounded-[4px]! bg-white/8! max-sm:[grid-area:4/1/5/5] max-sm:mx-0! max-sm:mt-1.5! max-sm:mb-0! max-sm:w-auto! max-sm:max-w-none!" />
        <Skeleton className="h-[10px] w-[54px] rounded-[4px]! bg-white/8! max-sm:[grid-area:3/1/4/5] max-sm:mt-2.5! max-sm:justify-self-end" />
      </td>
      <td className={`${CELL.played} max-sm:contents`}>
        <Skeleton className="ml-auto h-[13px] w-[62px] rounded-[4px]! bg-white/8! max-sm:[grid-area:2/4] max-sm:ml-auto!" />
        <Skeleton className="mt-2 ml-auto h-[10px] w-[104px] rounded-[4px]! bg-white/8! max-sm:[grid-area:2/3] max-sm:mr-0! max-sm:mb-0! max-sm:ml-3! max-sm:mt-0! max-sm:w-[114px]! max-sm:pr-2.5" />
      </td>
      <td className={`${CELL.played} max-sm:hidden`} />
    </tr>
  );
}
