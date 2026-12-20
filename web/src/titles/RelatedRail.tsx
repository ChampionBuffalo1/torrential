import type { ReactNode } from "react";
import type { TitleCard } from "../api";
import { HorizontalRail } from "../ui/HorizontalRail";
import { PosterCard, RAIL_ITEM, RailSkeleton } from "./PosterCard";

interface Props {
  title: string;
  subtitle?: string;
  controls?: ReactNode;
  /** Null while the cards load, empty to hide the rail. */
  cards: TitleCard[] | null;
  className?: string;
}

export function RelatedRail({ title, subtitle, controls, cards, className }: Props) {
  if (cards !== null && cards.length === 0) return null;
  if (cards === null) return <RailSkeleton label={`Loading ${title}`} className={className} />;
  return (
    <HorizontalRail
      title={title}
      subtitle={subtitle}
      controls={controls}
      gapClass="gap-3.5 max-sm:gap-2"
      className={className}
    >
      {cards.map((card) => (
        <li key={card.id} className={RAIL_ITEM}>
          <PosterCard card={card} />
        </li>
      ))}
    </HorizontalRail>
  );
}
