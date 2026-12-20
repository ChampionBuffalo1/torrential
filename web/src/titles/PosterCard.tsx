import { ChevronRightIcon } from "@heroicons/react/24/outline";
import { artUrl, type TitleCard } from "../api";
import { type ExploreFilter, explorePath } from "../explore/query";
import { Link, titlePath } from "../router";
import { Skeleton } from "../ui/Skeleton";
import { Blank, Picture } from "./Picture";
import { cardFacts } from "./words";

/** The width of one poster card, shared by rails and their skeletons. */
export const RAIL_ITEM = "w-[12.25rem] flex-none snap-start max-sm:w-28 tv:w-[8.9167rem]";

export function PosterCard({ card }: { card: TitleCard }) {
  return (
    <Link
      href={titlePath(card.id)}
      aria-label={[card.name, cardFacts(card)].filter(Boolean).join(", ")}
      className="group/card block rounded-[0.625rem] text-ink tv:focus:outline-none"
    >
      {/* On a TV the card grows with its ring when it has focus, and the link keeps the place arrow keys measure. */}
      <div className="flex min-w-0 flex-col gap-1.5 rounded-[0.625rem] tv:transition-transform tv:group-focus/card:scale-105 tv:group-focus/card:outline-[0.1875rem] tv:group-focus/card:outline-offset-[0.1875rem] tv:group-focus/card:outline-ink motion-reduce:tv:transition-none">
        <div className="relative aspect-2/3 overflow-hidden rounded-[0.625rem] bg-raised inset-ring inset-ring-white/10 group-hover/card:inset-ring-white/30">
          <Picture
            src={artUrl(card.id, "poster")}
            alt=""
            className="absolute inset-0 size-full object-cover"
            fallback={<Blank kind={card.kind} />}
          />
        </div>
        <p className="line-clamp-2 text-sm leading-[1.3] font-medium text-ink tv:hidden" title={card.name}>
          {card.name}
        </p>
        <p className="text-[13px] leading-[normal] text-pencil tabular-nums tv:hidden">{cardFacts(card)}</p>
      </div>
    </Link>
  );
}

/** A link to the Explore filters that list the same titles as a rail. */
export function SeeMore({ filter }: { filter: ExploreFilter }) {
  return (
    <Link
      href={explorePath(filter)}
      className="relative hit-area inline-flex min-h-11 items-center gap-0.5 text-sm font-medium text-soft hover:text-ink tv:hidden sm:h-10 sm:min-h-0 sm:gap-1 sm:rounded-[0.625rem] sm:bg-raised sm:pr-2.5 sm:pl-3.5 sm:font-semibold sm:text-ink sm:inset-ring sm:inset-ring-rule sm:hover:bg-white/8"
    >
      See more
      <ChevronRightIcon aria-hidden="true" className="size-4" />
    </Link>
  );
}

function RailSkeletonBody() {
  return (
    <section aria-hidden="true" className="flex flex-col gap-3.5 max-sm:gap-2 tv:gap-[0.8333rem]">
      <Skeleton className="h-5 w-40" />
      <div className="flex gap-4 overflow-hidden max-sm:gap-3 tv:gap-[1.1667rem]">
        {Array.from({ length: 10 }, (_, at) => (
          <div key={at} className={RAIL_ITEM}>
            <Skeleton className="aspect-2/3 w-full" />
            <Skeleton className="mt-1.5 h-4 w-3/4" />
            <Skeleton className="mt-1.5 h-3 w-1/2" />
          </div>
        ))}
      </div>
    </section>
  );
}

/** The skeleton of one rail, for a section loading on its own. */
export function RailSkeleton({ label }: { label: string }) {
  return (
    <div role="status" aria-label={label} aria-busy="true">
      <RailSkeletonBody />
    </div>
  );
}

/** Home's discovery rails while trending loads. */
export function DiscoverySkeleton() {
  return (
    <div
      role="status"
      aria-label="Loading trending titles"
      aria-busy="true"
      className="flex flex-col gap-7 sm:gap-12 tv:gap-[1.6667rem]"
    >
      {[0, 1].map((rail) => (
        <RailSkeletonBody key={rail} />
      ))}
    </div>
  );
}
