import { type KeyboardEvent, type ReactNode, useEffect, useId, useState } from "react";
import { railScrollBehavior, useRail } from "../home/useRail";
import { isTv } from "../lib/tv";

function Chevron({ direction }: { direction: "left" | "right" }) {
  return (
    <svg
      aria-hidden="true"
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth={1.8}
      strokeLinecap="round"
      strokeLinejoin="round"
      className="size-[1.125rem]"
    >
      <path d={direction === "left" ? "m15 6-6 6 6 6" : "m9 6 6 6-6 6"} />
    </svg>
  );
}

/** Scroll buttons are a desktop pointer's aid: a phone swipes and a TV moves focus with its remote. */
function useDesktopPointer(): boolean {
  const [shown, setShown] = useState(
    () => typeof matchMedia === "function" && matchMedia("(min-width: 40rem) and (pointer: fine)").matches && !isTv(),
  );
  useEffect(() => {
    if (typeof matchMedia !== "function") return;
    const media = matchMedia("(min-width: 40rem) and (pointer: fine)");
    const update = () => setShown(media.matches && !isTv());
    update();
    media.addEventListener("change", update);
    return () => media.removeEventListener("change", update);
  }, []);
  return shown;
}

/** Whether the browser asks for reduced motion. */
function reduced(): boolean {
  return typeof matchMedia === "function" && matchMedia("(prefers-reduced-motion: reduce)").matches;
}

/** A section heading with optional count and controls, above a single-row snapping rail of cards. */
export function HorizontalRail({
  title,
  subtitle,
  label = title,
  count,
  controls,
  children,
  gapClass = "gap-3.5",
  className = "",
}: {
  /** The section heading. */
  title: string;
  /** A line under the heading, such as a related rail's relation to the title. */
  subtitle?: string;
  /** The scrolling region's accessible name; the title by default. */
  label?: string;
  /** A count beside the heading, such as `4 titles`. */
  count?: string;
  /** Controls at the right of the heading, such as a See more link, before the scroll buttons. */
  controls?: ReactNode;
  children: ReactNode;
  gapClass?: string;
  className?: string;
}) {
  const headingId = useId();
  const rail = useRail<HTMLDivElement>();
  const desktop = useDesktopPointer();
  const buttons = rail.over && desktop;

  const keys = (event: KeyboardEvent<HTMLDivElement>) => {
    if (event.target !== event.currentTarget) return;
    if (event.key === "ArrowLeft") {
      event.preventDefault();
      rail.prev();
    } else if (event.key === "ArrowRight") {
      event.preventDefault();
      rail.next();
    } else if (event.key === "Home") {
      event.preventDefault();
      event.currentTarget.scrollTo({ left: 0, behavior: railScrollBehavior(reduced()) });
    } else if (event.key === "End") {
      event.preventDefault();
      event.currentTarget.scrollTo({ left: event.currentTarget.scrollWidth, behavior: railScrollBehavior(reduced()) });
    }
  };

  const button =
    "grid size-10 shrink-0 cursor-pointer place-items-center rounded-full bg-raised text-ink inset-ring inset-ring-rule focus-visible:-outline-offset-2 enabled:hover:bg-white/8 disabled:cursor-default disabled:opacity-30";
  const back = `Scroll ${label.toLowerCase()} back`;
  const forward = `Scroll ${label.toLowerCase()} forward`;

  const heading = (
    <h2
      id={headingId}
      className="text-lg leading-[normal] font-semibold tracking-[-0.005em] text-ink tv:text-[1.1667rem] tv:leading-[normal]"
    >
      {title}
      {count && <span className="ml-2 text-sm font-normal text-pencil tv:hidden">{count}</span>}
    </h2>
  );

  return (
    <section aria-labelledby={headingId} className={`flex flex-col ${gapClass} tv:gap-[0.8333rem] ${className}`}>
      <div className="flex min-h-8 flex-wrap items-center justify-between gap-4 tv:min-h-[1.3333rem]">
        {subtitle ? (
          <div className="flex flex-col gap-0.5">
            {heading}
            <p className="text-[13px] leading-[normal] text-pencil">{subtitle}</p>
          </div>
        ) : (
          heading
        )}
        {(controls || buttons) && (
          <div className="flex items-center gap-3">
            {controls}
            {buttons && (
              <div className="flex items-center gap-2">
                <button type="button" aria-label={back} disabled={rail.atStart} onClick={rail.prev} className={button}>
                  <Chevron direction="left" />
                </button>
                <button type="button" aria-label={forward} disabled={rail.atEnd} onClick={rail.next} className={button}>
                  <Chevron direction="right" />
                </button>
              </div>
            )}
          </div>
        )}
      </div>
      <div
        ref={rail.ref}
        role="region"
        aria-label={label}
        tabIndex={isTv() ? -1 : 0}
        onKeyDown={keys}
        className="no-scrollbar -m-[3px] flex snap-x snap-proximity gap-4 overflow-x-auto overflow-y-clip rounded-xl px-[3px] py-[3px] scroll-px-[3px] focus-visible:outline-offset-4 max-sm:-mx-4 max-sm:my-0 max-sm:snap-mandatory max-sm:gap-3 max-sm:px-4 max-sm:py-0 max-sm:scroll-px-4 tv:mx-[-0.5rem] tv:my-[-0.4167rem] tv:snap-mandatory tv:gap-[1.1667rem] tv:px-[0.5rem] tv:py-[0.4167rem] tv:scroll-px-0"
      >
        <ul role="list" className="contents">
          {children}
        </ul>
      </div>
    </section>
  );
}
