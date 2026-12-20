import { ClipboardDocumentIcon, PlayIcon, XMarkIcon } from "@heroicons/react/16/solid";
import { LinkIcon } from "@heroicons/react/24/outline";
import { type KeyboardEvent, useMemo, useRef, useState } from "react";
import { asApiError, download } from "../api";
import { useUser } from "../lib/account";
import { bytes, count, sentence } from "../lib/format";
import { parseLink, type TorrentLink } from "../lib/link";
import { setLinkMode, UNLISTED_STARTED } from "../lib/linkMode";
import { readable } from "../lib/release";
import { isTv } from "../lib/tv";
import { choosePath, navigate, watchPath } from "../router";
import { Button } from "../ui/Button";

const FIELD_BUTTON =
  "relative hit-area flex h-8 cursor-pointer items-center gap-1.5 rounded-lg px-2.5 text-sm font-medium text-action hover:bg-action/12 hover:text-ink";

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
  const admin = useUser().role === "admin";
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

  const status =
    problem ??
    (started ? UNLISTED_STARTED : null) ??
    (empty
      ? "Link mode is on"
      : ref
        ? "Press Enter to play"
        : "This is not a magnet link, an infohash, or a .torrent URL");

  return (
    <>
      <div className="flex flex-col gap-1.5">
        <h1 className="text-[1.625rem] leading-[1.5] font-[650] text-ink">Play from a link</h1>
        <p className="text-[0.9375rem] leading-[1.5] text-soft">
          Paste a magnet link, an infohash or a .torrent URL. Discovery is hidden in link mode.
        </p>
      </div>

      <search className="relative flex items-center">
        <input
          ref={input}
          type="text"
          aria-label="Magnet link, infohash, or .torrent URL"
          placeholder="magnet:?xt=urn:btih:…"
          autoFocus={!isTv() && matchMedia("(pointer: fine)").matches}
          autoComplete="off"
          spellCheck={false}
          enterKeyHint="go"
          value={text}
          onChange={(event) => write(event.target.value)}
          onKeyDown={keyDown}
          className="h-14 w-full rounded-[0.8125rem] bg-raised pr-24 pl-[2.875rem] text-base text-ellipsis text-ink inset-ring-[1.5px] inset-ring-action placeholder:text-pencil focus:outline-none focus-visible:outline-none tv:focus:inset-ring-0 tv:focus:outline-[0.1875rem] tv:focus:outline-ink"
        />
        <div className="pointer-events-none absolute left-4 flex text-action">
          <LinkIcon aria-hidden="true" className="size-[1.125rem]" />
        </div>
        <div className="absolute right-2 flex items-center">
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
      </search>

      <div className="flex flex-col gap-2">
        <div>
          <button
            type="button"
            onClick={play}
            className="inline-flex h-11 items-center justify-center gap-2 rounded-[0.625rem] bg-ink px-[1.125rem] text-[0.9375rem] font-semibold text-paper hover:bg-white"
          >
            <PlayIcon className="size-4 fill-current" />
            Play link
          </button>
        </div>
        <div className="flex min-h-7 items-center justify-between gap-4 px-0.5">
          <p
            aria-live="polite"
            className={`text-sm text-pretty tabular-nums ${problem ? "text-error" : "text-pencil"}`}
          >
            {status}
          </p>
          <Button variant="quiet" size="small" onClick={() => setLinkMode(false)} className="shrink-0 text-pencil">
            Back to searching titles
          </Button>
        </div>
      </div>

      {shown && ref && (
        <section
          aria-labelledby="torrent-name"
          className="flex flex-col gap-3.5 rounded-xl bg-raised p-5 inset-ring inset-ring-rule"
        >
          <div className="flex flex-col gap-1">
            <h2 id="torrent-name" className="truncate text-base font-medium text-ink">
              {shown.title} {shown.tags && <span className="font-normal text-pencil">{shown.tags}</span>}
            </h2>
            <p className="text-sm text-pencil tabular-nums">{shown.facts}</p>
          </div>
          {/* On a phone the two share a row or stack, and the admins' Download only shares the next. */}
          <div className="grid grid-cols-2 gap-2 sm:flex">
            <Button size="large" onClick={() => navigate(choosePath(ref))} className={admin ? "" : "col-span-2"}>
              Choose a file
            </Button>
            {admin && (
              <Button variant="quiet" size="large" disabled={busy} onClick={getOnly}>
                Download only
              </Button>
            )}
          </div>
        </section>
      )}
    </>
  );
}
