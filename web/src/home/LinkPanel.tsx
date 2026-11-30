import { ClipboardDocumentIcon, PlayIcon, XMarkIcon } from "@heroicons/react/16/solid";
import { type KeyboardEvent, useMemo, useRef, useState } from "react";
import { asApiError, download } from "../api";
import { ago, bytes, count, minutesLeft, sentence } from "../lib/format";
import { useIncognito } from "../lib/incognito";
import { parseLink, type TorrentLink } from "../lib/link";
import { linkPlays, setLinkMode, UNLISTED_STARTED } from "../lib/linkMode";
import { fileName, readable } from "../lib/release";
import { forgetPosition, type Position } from "../lib/storage";
import { isTv } from "../lib/tv";
import { choosePath, Link, navigate, watchPath } from "../router";
import { Button, buttonClass } from "../ui/Button";
import { MagnetIcon } from "../ui/MagnetIcon";
import { Meter } from "../ui/Meter";

const FIELD_BUTTON =
  "relative hit-area flex h-8 cursor-pointer items-center gap-1.5 rounded-lg px-2.5 text-sm font-medium text-soft hover:bg-white/10 hover:text-ink";

interface Card {
  title: string;
  tags: string;
  facts: string;
}

function card(link: TorrentLink | null): Card | null {
  if (!link) return null;
  switch (link.kind) {
    case "magnet": {
      const short = link.hash.slice(0, 8);
      const name = link.name ? readable(link.name) : { title: `Infohash ${short}`, tags: "" };
      const facts = ["Magnet link", link.size ? bytes(link.size) : null, count(link.trackers, "tracker"), short];
      return { ...name, facts: facts.filter(Boolean).join(" · ") };
    }
    case "infohash":
      return { title: `Infohash ${link.hash.slice(0, 8)}`, tags: "", facts: "The name arrives with the file list" };
    case "url":
      return { ...readable(link.file.replace(/\.torrent$/i, "")), facts: `.torrent URL · ${link.host}` };
  }
}

/** Home in link mode: plays a magnet link, an infohash or a .torrent URL instead of searching titles. */
export function LinkPanel() {
  const input = useRef<HTMLInputElement>(null);
  const [text, setText] = useState("");
  const [problem, setProblem] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [started, setStarted] = useState(false);
  const [canPaste, setCanPaste] = useState(() => typeof navigator.clipboard?.readText === "function");
  const link = useMemo(() => parseLink(text), [text]);
  const ref = link ? text.trim() : null;
  const shown = card(link);
  const empty = !text;

  const write = (value: string) => {
    setProblem(null);
    setStarted(false);
    setBusy(false);
    setText(value);
  };
  const play = () => ref && navigate(watchPath(ref));
  const paste = () => {
    navigator.clipboard.readText().then(
      (pasted) => {
        write(pasted.trim());
        if (matchMedia("(pointer: fine)").matches) input.current?.focus();
      },
      () => setCanPaste(false),
    );
  };
  const getOnly = () => {
    if (!ref) return;
    setBusy(true);
    download(ref).then(
      (job) => (job.unlisted ? setStarted(true) : navigate("/downloads")),
      (thrown) => {
        setBusy(false);
        setProblem(sentence(asApiError(thrown).message));
      },
    );
  };
  const keyDown = (event: KeyboardEvent<HTMLInputElement>) => {
    if (event.key === "Escape" && !empty) {
      event.preventDefault();
      write("");
    } else if (event.key === "Enter" && ref) {
      event.preventDefault();
      play();
    }
  };

  const status = problem ?? (started ? UNLISTED_STARTED : null) ?? (empty ? "Link mode is on" : ref ? "Press Enter to play" : "This is not a magnet link, an infohash, or a .torrent URL");

  return (
    <>
      <search className="flex flex-col gap-2 pt-3 pb-2">
        <div className="grid grid-cols-[--spacing(11)_1fr_auto] items-center">
          <input
            ref={input}
            type="text"
            aria-label="Magnet link, infohash, or .torrent URL"
            placeholder="Paste a magnet link, an infohash, or a .torrent URL"
            autoFocus={!isTv() && matchMedia("(pointer: fine)").matches}
            autoComplete="off"
            spellCheck={false}
            enterKeyHint="go"
            value={text}
            onChange={(event) => write(event.target.value)}
            onKeyDown={keyDown}
            className="col-span-full row-start-1 h-12 w-full rounded-xl bg-raised pr-24 pl-11 text-base text-ellipsis text-ink inset-ring inset-ring-white/10 outline-2 -outline-offset-1 outline-action/70 placeholder:text-pencil tv:focus:outline-[0.1875rem] tv:focus:outline-ink"
          />
          <div className="pointer-events-none col-start-1 row-start-1 flex justify-center">
            <MagnetIcon className="size-4 text-action" />
          </div>
          <div className="col-start-3 row-start-1 flex items-center pr-2">
            {!empty ? (
              <button type="button" onClick={() => (write(""), input.current?.focus())} className={FIELD_BUTTON}>
                <XMarkIcon className="size-4 fill-current" />
                Clear
              </button>
            ) : (
              canPaste && (
                <button type="button" onClick={paste} className={FIELD_BUTTON}>
                  <ClipboardDocumentIcon className="size-4 fill-current" />
                  Paste
                </button>
              )
            )}
          </div>
        </div>
        <div className="flex min-h-7 items-center justify-between gap-4 px-0.5">
          <p aria-live="polite" className={`text-sm text-pretty tabular-nums ${problem ? "text-error" : "text-pencil"}`}>
            {status}
          </p>
          <Button variant="quiet" size="small" onClick={() => setLinkMode(false)} className="shrink-0 text-pencil">
            Back to searching titles
          </Button>
        </div>
      </search>

      {shown && ref && (
        <section aria-labelledby="torrent-name" className="flex flex-col gap-3.5 rounded-xl bg-raised p-5 inset-ring inset-ring-white/10">
          <div className="flex flex-col gap-1">
            <h2 id="torrent-name" className="truncate text-base font-medium text-ink">
              {shown.title} {shown.tags && <span className="font-normal text-pencil">{shown.tags}</span>}
            </h2>
            <p className="text-sm text-pencil tabular-nums">{shown.facts}</p>
          </div>
          <div className="flex flex-wrap gap-2">
            <Button variant="primary" size="large" onClick={play}>
              <PlayIcon className="size-3.5 fill-current" />
              Play
            </Button>
            <Button size="large" onClick={() => navigate(choosePath(ref))}>
              Choose a file
            </Button>
            <Button variant="quiet" size="large" disabled={busy} onClick={getOnly}>
              Download only
            </Button>
          </div>
        </section>
      )}

      <Played />
    </>
  );
}

function PlayedRow({ entry, onForget }: { entry: Position; onForget: () => void }) {
  const name = readable(fileName(entry.path));
  const facts = [entry.finished ? "Watched" : minutesLeft(entry.time, entry.duration), ago(entry.at / 1000)].join(" · ");
  return (
    <li className="relative">
      <Link
        href={watchPath(entry.id, entry.file)}
        className="flex items-center gap-4 rounded-lg py-2.5 pr-12 pl-3 hover:bg-white/5 max-sm:rounded-none max-sm:border-b max-sm:border-white/6 max-sm:py-3 max-sm:pl-0"
      >
        <div className="flex min-w-0 flex-1 flex-col gap-1.5">
          <p className="truncate text-base font-medium text-ink sm:text-sm">
            {name.title} <span className="font-normal text-pencil">{name.tags}</span>
          </p>
          <div className="max-w-80">
            <Meter fraction={entry.finished ? 1 : entry.time / entry.duration} label="Watched" />
          </div>
          <p className="text-[0.8125rem] text-pencil tabular-nums">{facts}</p>
        </div>
        <span className={`${buttonClass({})} shrink-0 max-sm:hidden`}>{entry.finished ? "Play again" : "Resume"}</span>
      </Link>
      <button
        type="button"
        aria-label={`Forget where ${name.title} stopped`}
        title="Forget this position"
        onClick={onForget}
        className="absolute top-1/2 right-1 hit-area flex size-7 -translate-y-1/2 items-center justify-center rounded-md hover:bg-white/10 max-sm:right-0"
      >
        <XMarkIcon className="size-4 fill-pencil" />
      </button>
    </li>
  );
}

/** This browser's plays, newest first. Hidden while incognito is on. */
function Played() {
  const incognito = useIncognito();
  const [, setForgotten] = useState(0);
  const plays = linkPlays(incognito);
  if (plays === null) return <p className="pt-5 text-sm text-pencil">Incognito is on. What you play from links is not kept.</p>;
  if (plays.length === 0) return null;
  const forget = (entry: Position) => {
    forgetPosition(entry.id, entry.file);
    setForgotten((n) => n + 1);
  };
  return (
    <section aria-labelledby="played" className="flex flex-col gap-1 pt-5">
      <h2 id="played" className="text-sm font-medium text-pencil">
        Played from links
      </h2>
      <ol role="list" className="-mx-3 mt-1 flex flex-col gap-px max-sm:mx-0">
        {plays.map((entry) => (
          <PlayedRow key={`${entry.id}:${entry.file}`} entry={entry} onForget={() => forget(entry)} />
        ))}
      </ol>
    </section>
  );
}
