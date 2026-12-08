import { day } from "../../lib/format";
import { initial } from "../../lib/people";
import { Button } from "../../ui/Button";
import { Chip } from "../../ui/Chip";
import { AccessFacts, SignOutEverywhere } from "./access";
import type { Section } from "./ActivityPage";
import { LastFacts } from "./last";

/** The picked person: who they are, what they did last, and where from. Nothing while everyone is shown. */
export function PersonCard(section: Section) {
  const { person, everyone, pick } = section;
  if (person === null) return null;
  const picked = everyone.users.find((user) => user.name === person);
  if (!picked) {
    return (
      <section className="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-rule bg-raised px-5 py-4">
        <p className="text-sm text-pretty text-soft">No one here is named {person}.</p>
        <Button onClick={() => pick(null)}>Show everyone</Button>
      </section>
    );
  }
  return (
    <section
      aria-labelledby="picked"
      className="flex flex-wrap items-center gap-x-7 gap-y-3.5 rounded-xl border border-action/40 bg-raised px-5 py-4"
    >
      <div className="flex flex-[1_1_16rem] items-center gap-3">
        <span
          aria-hidden="true"
          className="grid size-11 shrink-0 place-items-center rounded-full bg-action text-lg font-semibold text-paper"
        >
          {initial(picked.name)}
        </span>
        <div className="min-w-0">
          <h2 id="picked" className="flex flex-wrap items-center gap-2 text-lg font-semibold text-ink">
            <span className="break-all">{picked.name}</span>
            <Chip>{picked.role === "admin" ? "Admin" : "Viewer"}</Chip>
          </h2>
          <p className="text-[0.8125rem] text-pencil">Added {day(picked.added_at)}</p>
        </div>
      </div>
      <dl className="flex flex-wrap gap-x-6 gap-y-1 text-[0.8125rem] empty:hidden [&_dt]:text-pencil [&_dd]:text-ink">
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
