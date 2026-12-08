import { type ReactNode, useEffect, useState } from "react";
import { useUser } from "../lib/account";
import { useBrand } from "../lib/brand";
import { useIncognito } from "../lib/incognito";
import { isActive, listed, useJobs } from "../lib/jobs";
import { headerLine, setLinkMode, useLinkMode } from "../lib/linkMode";
import { homePath, Link, navigate } from "../router";
import { AccountMenu } from "./AccountMenu";
import { IncognitoButton } from "./IncognitoButton";
import { LinkModeButton } from "./LinkModeButton";
import { UpdateNotice } from "./UpdateNotice";

/** The engine listens on loopback for the Mac it runs on. A phone or TV reaches it by the Mac's address on the home network. */
const ON_MAC = ["127.0.0.1", "localhost", "[::1]"].includes(location.hostname);

function Icon({ children }: { children: ReactNode }) {
  return (
    <svg
      aria-hidden="true"
      viewBox="0 0 16 16"
      fill="none"
      stroke="currentColor"
      strokeWidth={1.6}
      strokeLinecap="round"
      strokeLinejoin="round"
      className="size-4"
    >
      {children}
    </svg>
  );
}

/** `/` from a page without a search field goes to the one on home. A page with one focuses it itself. */
function useSearchKey() {
  useEffect(() => {
    const pressed = (event: KeyboardEvent) => {
      if (event.key !== "/" || event.metaKey || event.ctrlKey || event.altKey) return;
      if ((event.target as Element).closest("input, textarea, select") || document.querySelector("search input"))
        return;
      event.preventDefault();
      setLinkMode(false);
      navigate(homePath());
    };
    addEventListener("keydown", pressed);
    return () => removeEventListener("keydown", pressed);
  }, []);
}

/** `current` is the page of the main navigation this one is, if any. */
export function Header({ current }: { current: "search" | "downloads" | "admin" | null }) {
  useSearchKey();
  const { jobs, link } = useJobs();
  const brand = useBrand();
  const [iconFailed, setIconFailed] = useState(false);
  const icon = brand.icon && !iconFailed ? brand.icon : null;
  const incognito = useIncognito();
  const linkMode = useLinkMode();
  const admin = useUser().role === "admin";
  const active = listed(jobs).filter(isActive).length;
  const item =
    "relative grid size-9 place-items-center rounded-lg text-soft hover:bg-white/5 hover:text-ink aria-[current=page]:bg-white/8 aria-[current=page]:text-ink pointer-coarse:size-11";
  return (
    <header
      className={`flex flex-wrap items-center justify-between gap-x-2 border-b py-4 pointer-coarse:py-2 ${headerLine(incognito, linkMode)}`}
    >
      <Link
        href="/"
        className="flex items-center gap-2 rounded-lg text-base font-semibold tracking-tight text-ink pointer-coarse:py-2.5"
      >
        {icon && (
          <img src={icon} alt="" onError={() => setIconFailed(true)} className="size-6 rounded-sm object-contain" />
        )}
        {/* On a phone the icon alone stands for the name, so the header keeps to one row. */}
        <span className={icon ? "max-sm:sr-only" : undefined}>{brand.name}</span>
      </Link>
      {/* A line about the engine. On a phone it takes a row of its own under the navigation. */}
      <div className="min-w-0 max-sm:order-last max-sm:basis-full sm:flex-1">
        {link === "lost" ? (
          <p role="status" className="text-sm text-pretty text-error sm:truncate sm:px-3">
            {ON_MAC ? (
              <>
                The engine is not running. Start it with <code className="font-mono">torrential web</code>.
              </>
            ) : (
              "torrential cannot be reached. Check that the computer running it is awake and on this network."
            )}
          </p>
        ) : (
          <UpdateNotice link={link} />
        )}
      </div>
      <nav aria-label="Main" className="flex shrink-0 items-center gap-1">
        <Link
          href="/"
          aria-label="Search"
          title="Search (/)"
          aria-current={current === "search" ? "page" : undefined}
          className={item}
        >
          <Icon>
            <circle cx="7" cy="7" r="4.5" />
            <path d="M10.5 10.5 14 14" />
          </Icon>
        </Link>
        {admin && (
          <Link
            href="/downloads"
            aria-label={active > 0 ? `Downloads, ${active} active` : "Downloads"}
            title="Downloads"
            aria-current={current === "downloads" ? "page" : undefined}
            className={item}
          >
            <Icon>
              <path d="M8 2.5v8M4.5 7 8 10.5 11.5 7" />
              <path d="M2.5 13.5h11" />
            </Icon>
            {active > 0 && (
              <span className="absolute top-0.5 right-0.5 h-3.75 min-w-3.75 rounded-full bg-action px-0.75 text-center text-[0.625rem]/3.75 font-semibold text-paper tabular-nums pointer-coarse:top-1.5 pointer-coarse:right-1.5">
                {active}
              </span>
            )}
          </Link>
        )}
        {admin && (
          <Link
            href="/admin"
            aria-label="Users and watch time"
            title="Users and watch time"
            aria-current={current === "admin" ? "page" : undefined}
            className={item}
          >
            <Icon>
              <path d="M3 13V9M8 13V4M13 13V7" />
            </Icon>
          </Link>
        )}
        <span aria-hidden="true" className="mx-1.5 h-5 w-px bg-rule max-sm:hidden" />
        <LinkModeButton />
        <IncognitoButton />
        <AccountMenu />
      </nav>
    </header>
  );
}
