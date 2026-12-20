import { memo, type KeyboardEvent, type Ref } from "react";
import { artUrl, type TitleCard } from "../api";
import { Link, titlePath } from "../router";
import { Blank, Picture } from "./Picture";
import { cardFacts } from "./words";

/** A title's poster, or a plain tile when the catalog has none. The name is under it either way. */
function Poster({ card }: { card: TitleCard }) {
  return (
    <div className="relative aspect-2/3 overflow-hidden rounded-lg bg-raised outline-1 -outline-offset-1 outline-white/10 group-hover/card:outline-white/30">
      <Picture
        src={artUrl(card.id, "poster")}
        alt=""
        className="absolute inset-0 size-full object-cover"
        fallback={<Blank kind={card.kind} />}
      />
    </div>
  );
}

const Card = memo(function Card({ card, href }: { card: TitleCard; href: string }) {
  return (
    <li>
      <Link
        href={href}
        aria-label={[card.name, cardFacts(card)].filter(Boolean).join(", ")}
        className="group/card block rounded-lg tv:focus:outline-none"
      >
        {/* On a TV the card grows with its ring when it has focus, and the link keeps the place arrow keys measure. */}
        <div className="flex flex-col gap-2 rounded-lg tv:transition-transform tv:group-focus/card:scale-105 tv:group-focus/card:outline-[0.1875rem] tv:group-focus/card:outline-offset-[0.1875rem] tv:group-focus/card:outline-ink motion-reduce:tv:transition-none">
          <Poster card={card} />
          <div className="flex min-w-0 flex-col px-0.5">
            <p className="line-clamp-2 text-base font-medium text-pretty text-ink sm:text-sm" title={card.name}>
              {card.name}
            </p>
            <p className="min-h-lh text-sm text-pencil tabular-nums">{cardFacts(card)}</p>
          </div>
        </div>
      </Link>
    </li>
  );
});

/** Moves focus through the grid with the arrow keys, a row at a time up and down. */
function move(event: KeyboardEvent<HTMLOListElement>, onLeaveTop?: () => void): void {
  if (event.metaKey || event.ctrlKey || event.altKey || event.shiftKey) return;
  const cards = [...event.currentTarget.querySelectorAll<HTMLAnchorElement>(":scope > li > a")];
  const at = cards.indexOf(event.target as HTMLAnchorElement);
  if (at === -1) return;
  const top = cards[0]!.getBoundingClientRect().top;
  const columns = cards.filter((card) => card.getBoundingClientRect().top === top).length;
  const step = { ArrowLeft: -1, ArrowRight: 1, ArrowUp: -columns, ArrowDown: columns }[event.key];
  if (step === undefined) return;
  event.preventDefault();
  const to = at + step;
  if (to < 0) {
    if (event.key === "ArrowUp") onLeaveTop?.();
    return;
  }
  const lastRow = Math.floor((cards.length - 1) / columns);
  if (to >= cards.length && Math.floor(at / columns) === lastRow) return;
  cards[Math.min(cards.length - 1, to)]!.focus();
}

type Columns = 2 | 3 | 4 | 5 | 6;

/** Columns for the wide pages; their phones always show three 108px posters across. */
const COLUMNS: Record<Columns, string> = {
  2: "grid-cols-2 gap-x-4",
  3: "grid-cols-[repeat(3,108px)] gap-x-3 sm:grid-cols-3",
  4: "grid-cols-[repeat(3,108px)] gap-x-3 min-[30rem]:grid-cols-4",
  5: "grid-cols-[repeat(3,108px)] gap-x-3 sm:grid-cols-5",
  6: "grid-cols-[repeat(3,108px)] gap-x-3 sm:grid-cols-4 lg:grid-cols-5 xl:grid-cols-6",
};

const WIDE = "grid-cols-2 gap-x-4 gap-y-6 min-[30rem]:grid-cols-3 sm:grid-cols-4 md:grid-cols-5";

interface Props {
  titles: TitleCard[];
  label: string;
  /** Shows the titles of a search that is being replaced. */
  stale?: boolean;
  /** Up from the first row. */
  onLeaveTop?: () => void;
  list?: Ref<HTMLOListElement>;
  /** Where each card opens; its own title page by default. */
  hrefFor?: (card: TitleCard) => string;
  /** Columns from `sm` up; three or more use three columns on a phone. Unset keeps the page's old grid. */
  columns?: Columns;
  /** Tighter row gaps on a phone, as in the Saved grid. */
  dense?: boolean;
}

/** Titles as posters. Each opens its title page. */
export function TitleGrid({ titles, label, stale = false, onLeaveTop, list, hrefFor, columns, dense }: Props) {
  const grid =
    columns === undefined
      ? WIDE
      : `${COLUMNS[columns]} ${columns === 2 ? "gap-y-6" : dense ? "gap-y-3" : "gap-y-4"} sm:gap-x-4 sm:gap-y-6`;
  return (
    <ol
      ref={list}
      role="list"
      aria-label={label}
      aria-busy={stale}
      onKeyDown={(event) => move(event, onLeaveTop)}
      className={`grid aria-busy:opacity-50 ${grid}`}
    >
      {titles.map((card) => (
        <Card key={card.id} card={card} href={hrefFor ? hrefFor(card) : titlePath(card.id)} />
      ))}
    </ol>
  );
}
