import { useEffect, useState } from "react";
import { type People, people, type Person, type Range } from "../../api";
import { setTitle } from "../../lib/brand";
import { useAnswer } from "../../lib/useLatest";
import { adminPath, Link, navigate } from "../../router";
import { Button } from "../../ui/Button";
import { Header } from "../../ui/Header";
import { Problem } from "../../ui/Problem";
import { Access } from "./access";
import { PersonCard } from "./card";
import type { Show } from "./duration";
import { LastActivity } from "./last";
import { CARD } from "./parts";
import { PeopleTable } from "./people";
import { RANGES } from "./ranges";
import { Server } from "./server";
import { Watching } from "./watching";

/** What every section of the page shows, and how it picks a person. */
export type Section = {
  /** The person shown, by name, or null for everyone. */
  person: string | null;
  /** The person shown, as `/api/admin/users` lists them, or null for everyone. */
  picked: Person | null;
  range: Range;
  show: Show;
  /** Shows one person, or everyone with null, in place of the current view. */
  pick: (person: string | null) => void;
  everyone: People;
};

const SHOWN: [Show, string][] = [
  ["auto", "d, h and m"],
  ["m", "Minutes"],
  ["h", "Hours"],
];
/** Each section's anchor, which the page puts around it, so a section must not use the id itself. */
const SECTIONS = [
  { id: "server", label: "Server", Body: Server },
  { id: "watching", label: "Watching", Body: Watching },
  { id: "people", label: "People", Body: PeopleTable },
  { id: "last-activity", label: "Last activity", Body: LastActivity },
  { id: "access", label: "Access", Body: Access },
];

const SHOW_KEY = "torrential:show-time";

function storedShow(): Show {
  try {
    const kept = localStorage.getItem(SHOW_KEY);
    return kept === "m" || kept === "h" ? kept : "auto";
  } catch {
    return "auto";
  }
}

/** "Show time in", kept in this browser. */
function useShow(): [Show, (show: Show) => void] {
  const [show, setShow] = useState(storedShow);
  const change = (next: Show) => {
    setShow(next);
    try {
      localStorage.setItem(SHOW_KEY, next);
    } catch {
      // Without storage it lasts until the page reloads.
    }
  };
  return [show, change];
}

const FIELD =
  "col-span-full row-start-1 appearance-none rounded-lg bg-raised py-2 pr-8 pl-3 text-sm text-ink [color-scheme:dark] inset-ring inset-ring-white/10 hover:bg-white/10 focus-visible:outline-2 focus-visible:-outline-offset-1 focus-visible:outline-action pointer-coarse:min-h-11 max-sm:w-full tv:focus:outline-[0.1875rem] tv:focus:outline-ink";

function Select<T extends string>({
  label,
  value,
  options,
  onChange,
}: {
  label: string;
  value: T;
  options: [T, string][];
  onChange: (value: T) => void;
}) {
  return (
    <label className="flex items-center gap-2 text-[0.8125rem] text-pencil max-sm:flex-col max-sm:items-stretch max-sm:gap-1">
      {label}
      <span className="inline-grid grid-cols-[1fr_--spacing(8)] text-ink">
        <select value={value} onChange={(event) => onChange(event.target.value as T)} className={FIELD}>
          {options.map(([option, text]) => (
            <option key={option} value={option}>
              {text}
            </option>
          ))}
        </select>
        <svg
          viewBox="0 0 8 5"
          width="8"
          height="5"
          fill="none"
          aria-hidden="true"
          className="pointer-events-none col-start-2 row-start-1 place-self-center"
        >
          <path d="M.5.5 4 4 7.5.5" stroke="currentcolor" />
        </svg>
      </span>
    </label>
  );
}

/** What the server and every person did, for everyone or one person, over a range. */
export function ActivityPage({ person: asked, range }: { person: string | null; range: Range }) {
  const { value: everyone, problem } = useAnswer(people, []);
  const [show, setShow] = useShow();
  useEffect(() => setTitle("Activity", true), []);
  const users = everyone?.users ?? [];
  // Usernames match in any case, so `?person=ava` shows Ava.
  const picked =
    asked === null ? null : (users.find((user) => user.name.toLowerCase() === asked.toLowerCase()) ?? null);
  const person = picked?.name ?? asked;
  // A name no one has stays in the menu, so the menu says what the page shows.
  const names = users.map((user) => user.name);
  if (person !== null && !names.includes(person)) names.push(person);
  const pick = (next: string | null) => navigate(adminPath({ person: next, range }), { replace: true });
  const section: Section | null = everyone && { person, picked, range, show, pick, everyone };
  const unknown = person !== null && picked === null;
  return (
    <div className="mx-auto flex min-h-dvh max-w-5xl flex-col px-page pb-16">
      <Header current="admin" />
      <main className="flex flex-col gap-5 pt-[min(3vh,--spacing(6))]">
        <header className="flex flex-wrap items-end justify-between gap-3.5">
          <div className="flex items-end justify-between gap-x-6 max-sm:w-full">
            <div>
              <p className="text-xs tracking-wide text-pencil uppercase">Admin</p>
              <h1 className="text-2xl font-semibold tracking-tight text-ink">Activity</h1>
            </div>
            <Link
              href="/admin/people"
              className="inline-flex items-center rounded-lg py-1 text-[0.8125rem] font-medium text-action hover:text-ink pointer-coarse:min-h-11"
            >
              Manage people
            </Link>
          </div>
          <div className="flex flex-wrap items-center gap-2 max-sm:grid max-sm:w-full max-sm:grid-cols-2">
            <Select
              label="Person"
              value={person ?? ""}
              options={[["", `Everyone (${users.length})`], ...names.map((name): [string, string] => [name, name])]}
              onChange={(name) => pick(name || null)}
            />
            <Select label="Show time in" value={show} options={SHOWN} onChange={setShow} />
            <nav
              aria-label="Range"
              className="flex gap-0.5 rounded-[0.625rem] border border-rule bg-raised p-0.75 max-sm:col-span-full"
            >
              {(Object.keys(RANGES) as Range[]).map((value) => (
                <Link
                  key={value}
                  href={adminPath({ person, range: value })}
                  replace
                  aria-current={value === range ? "page" : undefined}
                  className="inline-flex items-center justify-center rounded-[0.4375rem] px-3 py-1.25 text-[0.8125rem] whitespace-nowrap text-soft hover:text-ink aria-[current=page]:bg-white/10 aria-[current=page]:font-medium aria-[current=page]:text-ink max-sm:flex-1 pointer-coarse:min-h-11"
                >
                  {RANGES[value].label}
                </Link>
              ))}
            </nav>
          </div>
        </header>
        <nav
          aria-label="Sections"
          className="flex flex-wrap gap-x-4.5 gap-y-1 border-b border-rule pb-2.5 text-[0.8125rem]"
        >
          {SECTIONS.map(({ id, label }) => (
            <a
              key={id}
              href={`#${id}`}
              className="inline-flex items-center text-action hover:text-ink pointer-coarse:min-h-11"
            >
              {label}
            </a>
          ))}
        </nav>
        <Problem problem={problem} />
        {section && unknown && (
          <section className={`${CARD} flex flex-wrap items-center justify-between gap-3 px-5 py-4`}>
            <p className="text-sm text-pretty text-soft">No one here is named {person}.</p>
            <Button onClick={() => pick(null)}>Show everyone</Button>
          </section>
        )}
        {section && !unknown && (
          <>
            <PersonCard {...section} />
            {SECTIONS.map(({ id, Body }) => (
              <div key={id} id={id} className="scroll-mt-4 empty:hidden">
                <Body {...section} />
              </div>
            ))}
          </>
        )}
      </main>
    </div>
  );
}
