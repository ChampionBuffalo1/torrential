import { Fragment, useState } from "react";
import type { Job, Storage } from "../../api";
import { listed, moving, STATE_WORDS, useJobs, useStorage, waiting } from "../../lib/jobs";
import { readable } from "../../lib/release";
import { downloadsPath, Link } from "../../router";
import { Button } from "../../ui/Button";
import { Skeleton } from "../../ui/Skeleton";
import { SHORT_ID } from "../../wire";
import { Problem, SectionHeading } from "./parts";
import { useNear } from "./useNear";
import {
  ACTIONS,
  downloadLeft,
  downloadingDetail,
  downloadingNow,
  mostSpaceUser,
  notPlayedDetail,
  playsFolder,
  SEE_LESS_SERVER,
  SEE_MORE_SERVER,
  SERVER_LABELS,
  storageSize,
  storageUsed,
  TITLES,
  waitingDetail,
  waitingJob,
  waitingNow,
  type Phrase,
} from "./words";

/** The label a download carries in the Server summary. */
function jobLabel(job: Job): string {
  const { title, tags } = readable(job.name ?? `${job.id.slice(0, SHORT_ID)}, no name yet`);
  const season = /^S(\d{1,2})\b/i.exec(tags);
  return season ? `${title} S${Number(season[1])}` : title;
}

/** Why a waiting download is not moving, in lower case mid-sentence. */
function waitReason(job: Job): string {
  const words = waiting(job) ?? STATE_WORDS[job.state];
  return words[0]!.toLowerCase() + words.slice(1);
}

function ServerSummary({ shared, downloading, parked }: { shared: Storage; downloading: Job[]; parked: Job[] }) {
  const used: Phrase[] =
    shared.max === null
      ? [
          { text: storageSize(shared.used), strong: true },
          { text: " used", strong: false },
        ]
      : storageUsed(shared.used, shared.max);
  const rate = downloading.reduce((sum, job) => sum + job.progress.down_rate, 0);
  const phrases = [used, downloadingNow(downloading.length, rate), waitingNow(parked.length)];
  return (
    <p className="m-0 flex flex-wrap gap-x-2 gap-y-0.5 tabular-nums max-sm:block">
      {phrases.map((phrase, at) => (
        <Fragment key={at}>
          {at > 0 && (
            <>
              <span aria-hidden="true" className="text-pencil max-sm:ml-[0.3em]">
                ·
              </span>{" "}
            </>
          )}
          <span className="max-sm:whitespace-nowrap">
            {phrase.map((part, index) =>
              part.strong ? (
                <span key={index} className="text-ink">
                  {part.text}
                </span>
              ) : (
                <Fragment key={index}>{part.text}</Fragment>
              ),
            )}
          </span>
        </Fragment>
      ))}
    </p>
  );
}

function ServerDetails({ shared, downloading, parked }: { shared: Storage; downloading: Job[]; parked: Job[] }) {
  const rate = downloading.reduce((sum, job) => sum + job.progress.down_rate, 0);
  const top = [...shared.by_user].sort((a, b) => b.bytes - a.bytes)[0];
  const fraction = shared.max === null ? 0 : Math.min(1, shared.used / shared.max);
  const folder = shared.max === null ? storageSize(shared.used) : playsFolder(shared.used, shared.max);
  const subtitle =
    top && top.bytes > 0 ? <span className="text-[13px] text-soft">{mostSpaceUser(top.name, top.bytes)}</span> : null;
  return (
    <div className="pt-2.5">
      <dl className="m-0 grid grid-cols-[repeat(auto-fill,minmax(220px,1fr))] gap-x-8 gap-y-6 tabular-nums">
        <div>
          <dt className="text-[13px] text-pencil">{SERVER_LABELS.playsFolder}</dt>
          <dd className="mt-1">
            <span className="text-ink">{folder}</span>
            <span aria-hidden="true" className="mt-2.5 mb-2 block h-1 rounded-[2px] bg-white/10">
              <span className="block h-full rounded-[2px] bg-action" style={{ width: `${fraction * 100}%` }} />
            </span>
            {subtitle}
          </dd>
        </div>
        <div>
          <dt className="text-[13px] text-pencil">{SERVER_LABELS.downloading}</dt>
          <dd className="mt-1">
            <span className="text-ink">{downloadingDetail(downloading.length, rate)}</span>
            {downloading.length > 0 && (
              <>
                <br />
                <span className="text-[13px] text-soft">
                  {downloading.map((job, at) => (
                    <Fragment key={job.id}>
                      {at > 0 && <br />}
                      {job.progress.eta === null ? jobLabel(job) : downloadLeft(jobLabel(job), job.progress.eta)}
                    </Fragment>
                  ))}
                </span>
              </>
            )}
          </dd>
        </div>
        <div>
          <dt className="text-[13px] text-pencil">{SERVER_LABELS.waiting}</dt>
          <dd className="mt-1">
            <span className="text-ink">{waitingDetail(parked.length)}</span>
            {parked.length > 0 && (
              <>
                <br />
                <span className="text-[13px] text-soft">
                  {parked.map((job, at) => (
                    <Fragment key={job.id}>
                      {at > 0 && <br />}
                      {waitingJob(jobLabel(job), waitReason(job))}
                    </Fragment>
                  ))}
                </span>
              </>
            )}
          </dd>
        </div>
        <div>
          <dt className="text-[13px] text-pencil">{SERVER_LABELS.notPlayed}</dt>
          <dd className="mt-1">
            <span className="text-ink">{notPlayedDetail(shared.unplayed.bytes, shared.unplayed.count)}</span>
            <br />
            <Link href={downloadsPath()} className="text-[13px] text-action hover:text-ink">
              {SERVER_LABELS.seeDownloads}
            </Link>
          </dd>
        </div>
      </dl>
    </div>
  );
}

function Loading({ open }: { open: boolean }) {
  if (!open) {
    return (
      <div aria-hidden="true" className="mt-1">
        <Skeleton className="h-4 w-72 max-w-full" />
      </div>
    );
  }
  return (
    <div aria-hidden="true" className="pt-2.5">
      <div className="grid grid-cols-[repeat(auto-fill,minmax(220px,1fr))] gap-x-8 gap-y-6">
        {[0, 1, 2, 3].map((at) => (
          <div key={at} className="flex flex-col gap-2">
            <Skeleton className="h-4 w-24" />
            <Skeleton className="h-4 w-40 max-w-full" />
          </div>
        ))}
      </div>
    </div>
  );
}

function ServerData({ open, refresh, onRetry }: { open: boolean; refresh: number; onRetry: () => void }) {
  const { jobs: all } = useJobs();
  const [shared, problem] = useStorage(refresh);
  if (problem && !shared) {
    return (
      <div className="mt-1 flex flex-wrap items-center gap-3">
        <Problem problem={problem} what="the server" />
        <Button variant="secondary" size="small" onClick={onRetry}>
          {ACTIONS.tryAgain}
        </Button>
      </div>
    );
  }
  if (!shared) return <Loading open={open} />;
  const jobs = listed(all);
  const downloading = jobs.filter(moving);
  const parked = jobs.filter((job) => job.state !== "done" && !moving(job));
  return open ? (
    <ServerDetails shared={shared} downloading={downloading} parked={parked} />
  ) : (
    <ServerSummary shared={shared} downloading={downloading} parked={parked} />
  );
}

export function Server({ refresh }: { refresh: number }) {
  const [open, setOpen] = useState(false);
  const [attempt, setAttempt] = useState(0);
  const [nearRef, near] = useNear();
  return (
    <div ref={nearRef} className="text-[14px] leading-[1.45]">
      <SectionHeading
        id="server-h"
        title={TITLES.server}
        more={{
          kind: "toggle",
          expanded: open,
          label: open ? SEE_LESS_SERVER : SEE_MORE_SERVER,
          onToggle: () => setOpen(!open),
        }}
      />
      {near ? (
        <ServerData key={attempt} open={open} refresh={refresh} onRetry={() => setAttempt((n) => n + 1)} />
      ) : (
        <Loading open={open} />
      )}
    </div>
  );
}
