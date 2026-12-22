import { type MouseEvent, type ReactNode, useEffect, useLayoutEffect, useState } from "react";
import { useUser } from "../lib/account";
import { useBrand } from "../lib/brand";
import { useCatalog } from "../lib/catalog";
import { useIncognito } from "../lib/incognito";
import { isActive, listed, useJobs } from "../lib/jobs";
import { headerBorder, setLinkMode, useLinkMode } from "../lib/linkMode";
import { isTv } from "../lib/tv";
import { DEFAULT_EXPLORE, explorePath } from "../explore/query";
import { homePath, Link, navigate, useRoute } from "../router";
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
      className="size-[1.125rem] tv:size-[1.25rem]"
    >
      {children}
    </svg>
  );
}

/** The Torrential mark, shown beside the name when config.yaml names no icon of its own. */
function Mark() {
  return (
    <svg
      aria-hidden="true"
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth={2}
      strokeLinecap="round"
      strokeLinejoin="round"
      className="size-6 shrink-0 tv:size-[0.75rem]"
    >
      <path d="M7 17 11 7" />
      <path d="M11 17 15 7" />
      <path d="M15 17 19 7" />
    </svg>
  );
}

/** Keeps `--frame-width` at the window's layout width, so the full-bleed header spans it without overflowing. */
function useFrameWidth() {
  useLayoutEffect(() => {
    const root = document.documentElement;
    const update = () => root.style.setProperty("--frame-width", `${root.clientWidth}px`);
    update();
    addEventListener("resize", update);
    const observer = typeof ResizeObserver === "undefined" ? null : new ResizeObserver(update);
    observer?.observe(root);
    return () => {
      removeEventListener("resize", update);
      observer?.disconnect();
    };
  }, []);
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
      navigate(homePath("", { openSearch: true }));
    };
    addEventListener("keydown", pressed);
    return () => removeEventListener("keydown", pressed);
  }, []);
}

/** `current` is the page of the main navigation this one is, if any. */
export function Header({
  current,
  embedded = false,
}: {
  current: "search" | "downloads" | "admin" | "explore" | null;
  /** A TV page that lays the header out in its own padded column supplies the padding around it. */
  embedded?: boolean;
}) {
  useSearchKey();
  useFrameWidth();
  const { jobs, link } = useJobs();
  const brand = useBrand();
  const catalog = useCatalog();
  const route = useRoute();
  const tv = isTv();
  const [iconFailed, setIconFailed] = useState(false);
  const icon = brand.icon && !iconFailed ? brand.icon : null;
  const incognito = useIncognito();
  const linkMode = useLinkMode();
  const admin = useUser().role === "admin";
  const active = listed(jobs).filter(isActive).length;
  const offline = link === "lost";
  const onExplore = current === "explore" || route.page === "explore";
  const showExplore = catalog.online !== false;
  const item =
    "relative grid size-9 place-items-center rounded-lg text-soft hover:bg-white/5 hover:text-ink aria-[current=page]:bg-white/8 aria-[current=page]:text-ink max-sm:size-11 max-sm:rounded-[0.625rem] pointer-coarse:size-11 pointer-coarse:rounded-[0.625rem] tv:size-[2.6667rem] tv:rounded-[0.5833rem]";
  const focusSearch = (event: MouseEvent<HTMLAnchorElement>) => {
    const field = document.querySelector<HTMLInputElement>("search input[name='q']");
    if (!field) return;
    event.preventDefault();
    field.focus();
    field.select();
  };
  const search = (
    <Link
      href={homePath("", { openSearch: true })}
      onClick={focusSearch}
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
  );
  const explore = (
    <Link
      href={explorePath(DEFAULT_EXPLORE)}
      aria-label="Explore"
      title="Explore"
      aria-current={onExplore ? "page" : undefined}
      className={item}
    >
      <Icon>
        <circle cx="8" cy="8" r="5.5" />
        <path d="m10.5 5.5-1.5 3.5-3.5 1.5 1.5-3.5Z" />
      </Icon>
    </Link>
  );
  const idle = !incognito && !linkMode && !offline;
  const inColumn = tv && embedded;
  return (
    <header
      className={`${inColumn ? "" : "full-bleed"} ${inColumn || (tv && idle) ? "" : headerBorder(incognito, linkMode, offline)}`}
    >
      <div
        className={
          inColumn
            ? "flex w-full flex-wrap items-center gap-x-8 gap-y-0"
            : "mx-auto flex w-full max-w-(--shell-max) flex-wrap items-center gap-x-3 gap-y-2.5 px-(--shell-gutter) py-3.5 tv:max-w-none tv:gap-x-8 tv:gap-y-0 tv:px-16 tv:pt-8 tv:pb-0 max-sm:gap-x-0 max-sm:gap-y-1 max-sm:px-1 max-sm:py-1.5"
        }
      >
        <Link
          href="/"
          aria-label={`${brand.name}, Home`}
          className="flex shrink-0 items-center gap-2 rounded-lg text-[1.1875rem] leading-none font-bold tracking-[-0.01em] text-ink tv:gap-[0.5833rem] tv:text-[1.25rem] tv:leading-[1.2] tv:tracking-normal max-sm:size-11 max-sm:justify-center pointer-coarse:min-h-11"
        >
          {icon ? (
            <img
              src={icon}
              alt=""
              onError={() => setIconFailed(true)}
              className="size-6 rounded-sm object-contain tv:size-[0.75rem]"
            />
          ) : (
            <Mark />
          )}
          {/* On a phone the mark alone stands for the name. */}
          <span className="max-sm:sr-only">{brand.name}</span>
        </Link>
        {tv && (
          <nav aria-label="Main" className="flex shrink-0 items-center gap-0.5 tv:gap-[0.3333rem]">
            {showExplore && explore}
            {search}
          </nav>
        )}
        {/* A line about the engine. On a phone it takes a row of its own under the navigation. */}
        <div className="min-w-0 sm:flex-1 tv:hidden max-sm:order-3 max-sm:basis-full max-sm:empty:hidden">
          {offline ? (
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
        {!tv && (
          <div className="flex shrink-0 items-center gap-0.5 max-sm:ml-auto max-sm:gap-0">
            {showExplore && explore}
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
                  <span className="absolute top-1.5 right-1.5 h-3.75 min-w-3.75 rounded-full bg-action px-0.75 text-center text-[0.625rem]/3.75 font-semibold text-paper tabular-nums ring-2 ring-paper">
                    {active}
                  </span>
                )}
              </Link>
            )}
            {admin && (
              <Link
                href="/admin"
                aria-label="Analytics"
                title="Analytics"
                aria-current={current === "admin" ? "page" : undefined}
                className={item}
              >
                <Icon>
                  <path d="M3 13V9M8 13V4M13 13V7" />
                </Icon>
              </Link>
            )}
            <span aria-hidden="true" className="mx-1.5 h-[1.375rem] w-px bg-rule max-sm:hidden" />
            <LinkModeButton />
            <IncognitoButton />
            <AccountMenu />
          </div>
        )}
      </div>
    </header>
  );
}
