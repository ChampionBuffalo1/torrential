import { when } from "../../lib/format";
import { ROLES } from "../../lib/people";
import { Button } from "../../ui/Button";
import { Chip } from "../../ui/Chip";
import { AccessFacts, SignOutEverywhere } from "./access";
import type { Section } from "./ActivityPage";
import { LastFacts } from "./last";
import { Avatar } from "./parts";

/** The picked person: who they are, what they did last, and where from. Nothing while everyone is shown. */
export function PersonCard(section: Section) {
  const { picked, pick } = section;
  if (picked === null) return null;
  return (
    <section
      aria-labelledby="picked"
      className="flex flex-wrap items-center gap-x-7 gap-y-3.5 rounded-xl border border-action/40 bg-raised px-5 py-4"
    >
      <div className="flex flex-[1_1_16rem] items-center gap-3">
        <Avatar name={picked.name} large />
        <div className="min-w-0">
          <h2 id="picked" className="flex flex-wrap items-center gap-2 text-lg font-semibold text-ink">
            <span className="break-all">{picked.name}</span>
            <Chip>{ROLES[picked.role]}</Chip>
          </h2>
          <p className="text-[0.8125rem] text-pencil">Added {when(picked.added_at)}</p>
        </div>
      </div>
      <dl className="flex flex-wrap gap-x-6 gap-y-1 text-[0.8125rem] empty:hidden [&_dd]:text-ink [&_dt]:text-pencil">
        <LastFacts {...section} />
        <AccessFacts {...section} />
      </dl>
      <div className="flex flex-wrap gap-2">
        <SignOutEverywhere {...section} />
        <Button onClick={() => pick(null)}>Show everyone</Button>
      </div>
    </section>
  );
}
