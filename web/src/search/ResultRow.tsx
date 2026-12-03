import { ArrowUpIcon, ClipboardDocumentCheckIcon, ClipboardDocumentIcon } from "@heroicons/react/16/solid";
import { type ReactNode, useEffect, useRef, useState } from "react";
import type { Codec, Flag, Release, Resolution } from "../api";
import { age, bytes } from "../lib/format";
import { isVideo, readable, type SeedKind, seedCount, seedSources } from "../lib/release";
import { isTv } from "../lib/tv";
import { Link, watchPath } from "../router";
import { Chip } from "../ui/Chip";
import { SHORT_ID } from "../wire";

export const RESOLUTIONS: Record<Resolution, string> = { sd: "SD", "720p": "720p", "1080p": "1080p", "2160p": "4K" };
export const CODECS: Record<Codec, string> = { h264: "H.264", hevc: "HEVC", av1: "AV1" };
const FLAGS: Record<Flag, { label: string; tone: "good" | "bad" | "plain"; title: string }> = {
  official: { label: "Official", tone: "good", title: "Published by the project that made it" },
  trusted: { label: "Trusted", tone: "good", title: "The index marks the uploader as trusted" },
  public_domain: { label: "Public domain", tone: "good", title: "The source lists a public-domain license" },
  creative_commons: { label: "CC", tone: "good", title: "The source lists a Creative Commons license" },
  cam: { label: "Cam", tone: "bad", title: "A camera recording, usually low quality" },
  adult: { label: "Adult", tone: "plain", title: "Adult content" },
};

const SEED_BADGES: Record<SeedKind, { badge: string; icon: string }> = {
  counted: { badge: "border-solid border-action/45 bg-action/15 font-semibold text-ink", icon: "fill-action" },
  reported: { badge: "border-dashed border-white/25 text-soft", icon: "fill-pencil" },
  doubted: { badge: "border-dashed border-white/25 text-pencil line-through", icon: "fill-pencil/60" },
  silent: { badge: "border-solid border-rule text-pencil", icon: "fill-pencil/60" },
};

/** Solid when the swarm was counted just now, dashed when the count is only what the sites listed. */
function SeedBadge({ release }: { release: Release }) {
  const { kind, count } = seedCount(release);
  const look = SEED_BADGES[kind];
  return (
    <span
      title={seedSources(release)}
      data-dead={release.seeders === 0 ? "" : undefined}
      className={`inline-flex h-6 items-center gap-1 rounded-full border px-2 whitespace-nowrap data-dead:text-error ${look.badge}`}
    >
      <ArrowUpIcon className={`size-3.5 shrink-0 ${look.icon}`} />
      {count}
    </span>
  );
}

/** The command that downloads a release the player cannot show. */
export function getCommand(release: Release): string {
  return `torrential get ${release.id.slice(0, SHORT_ID)}`;
}

interface Props {
  release: Release;
  /** The search page moves a selection through its rows by keyboard. A title's sources have none. */
  selected?: boolean;
  /** The row was copied by keyboard a moment ago. */
  copied?: boolean;
  onPoint?: () => void;
  onCopy?: () => void;
  /** Where a video release plays. Its own download by default. */
  href?: string;
  /** The release a title's Play tries first. */
  pick?: boolean;
  /** Why the release did not start when Play last tried it, as a sentence. */
  failed?: string;
  /** Another way to play the release, beside the row, such as Play on TV. */
  action?: ReactNode;
}

const ROW =
  "grid w-full min-w-0 grid-cols-1 items-center gap-x-6 gap-y-1.5 rounded-lg px-3 py-2.5 text-left hover:bg-white/5 data-selected:bg-white/8 sm:grid-cols-[minmax(0,1fr)_auto]";

export function ResultRow({
  release,
  selected = false,
  copied = false,
  onPoint,
  onCopy,
  href,
  pick,
  failed,
  action,
}: Props) {
  const row = useRef<HTMLLIElement>(null);
  useEffect(() => {
    if (selected) row.current?.scrollIntoView({ block: "nearest" });
  }, [selected]);

  const name = readable(release.name);
  const { quality } = release;
  const playable = isVideo(release);
  const body = (
    <>
      <div className="flex min-w-0 flex-col gap-1">
        <div className="truncate text-base font-medium text-ink sm:text-sm" title={release.name}>
          {name.title} <span className="font-normal text-pencil">{name.tags}</span>
        </div>
        <div className="flex flex-wrap items-center gap-1.5 text-sm text-pencil">
          {pick && (
            <Chip tone="good" title="Play tries this source first">
              Pick
            </Chip>
          )}
          {failed && <Chip title={failed}>Did not start earlier</Chip>}
          {release.demoted && (
            <Chip tone={release.demoted.rejected ? "bad" : "plain"} title={release.demoted.why}>
              {release.demoted.rejected ? "Likely not the film" : "Ranked last"}
            </Chip>
          )}
          {release.mismatch && (
            <Chip tone="bad" title={`Ranked lower: ${release.mismatch}`}>
              Files differ
            </Chip>
          )}
          {quality.resolution && <Chip>{RESOLUTIONS[quality.resolution]}</Chip>}
          {quality.codec && <Chip>{CODECS[quality.codec]}</Chip>}
          {quality.hdr && <Chip>HDR</Chip>}
          {release.flags.map((flag) => (
            <Chip key={flag} tone={FLAGS[flag].tone} title={FLAGS[flag].title}>
              {FLAGS[flag].label}
            </Chip>
          ))}
          {!playable && <Chip>{release.category ?? "other"}</Chip>}
          <span className="truncate pl-0.5">{release.sources.join(", ")}</span>
        </div>
      </div>
      <div className="flex items-center gap-4 text-sm text-soft tabular-nums sm:justify-end">
        <div className="sm:w-20 sm:text-right" title="Size">
          {release.size === null ? "–" : bytes(release.size)}
        </div>
        <div className="flex sm:w-20 sm:justify-end">
          <SeedBadge release={release} />
        </div>
        <div className="text-pencil sm:w-9 sm:text-right" title="Published">
          {release.published === null ? "–" : age(release.published)}
        </div>
        {!playable && <CopyState copied={copied} />}
      </div>
    </>
  );

  return (
    <li ref={row} className="flex scroll-my-24 items-center gap-1">
      {playable ? (
        <Link
          href={href ?? watchPath(release.id)}
          data-selected={selected ? "" : undefined}
          aria-current={selected ? "true" : undefined}
          onPointerMove={onPoint}
          onFocus={isTv() ? onPoint : undefined}
          className={ROW}
        >
          {body}
        </Link>
      ) : (
        <button
          type="button"
          data-selected={selected ? "" : undefined}
          aria-current={selected ? "true" : undefined}
          aria-label={`Copy the command that downloads ${release.name}`}
          title={`Not a video. Copy "${getCommand(release)}" to download it from a terminal.`}
          onPointerMove={onPoint}
          onFocus={isTv() ? onPoint : undefined}
          onClick={onCopy}
          className={ROW}
        >
          {body}
        </button>
      )}
      {action}
    </li>
  );
}

function CopyState({ copied }: { copied: boolean }) {
  const Icon = copied ? ClipboardDocumentCheckIcon : ClipboardDocumentIcon;
  return <Icon aria-hidden className={`size-4 shrink-0 ${copied ? "fill-action" : "fill-pencil"}`} />;
}

/** Tracks which release's command was copied a moment ago. */
export function useCopied(): [string | null, (release: Release) => void] {
  const [copied, setCopied] = useState<string | null>(null);
  useEffect(() => {
    if (!copied) return;
    const timer = setTimeout(() => setCopied(null), 2000);
    return () => clearTimeout(timer);
  }, [copied]);
  const copy = (release: Release) => {
    void navigator.clipboard?.writeText(getCommand(release)).catch(() => {});
    setCopied(release.id);
  };
  return [copied, copy];
}
