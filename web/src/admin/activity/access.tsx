import { useState, useSyncExternalStore } from "react";
import { endSession, sessions, signInPath, signOutPerson } from "../../api";
import { count, when } from "../../lib/format";
import { sharing, useAnswer } from "../../lib/useLatest";
import { Actions, useChange } from "../../ui/Actions";
import { Button } from "../../ui/Button";
import { Chip } from "../../ui/Chip";
import { Dialog } from "../../ui/Dialog";
import { Problem } from "../../ui/Problem";
import type { Ended, Network, OpenSession } from "../../wire";
import type { Section } from "./ActivityPage";
import { CARD, type Column, PersonButton, Table } from "./parts";

/** Sign-outs made on this page, so every part of it that shows who is signed in asks again. */
let signOuts = 0;
const listeners = new Set<() => void>();

function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

/** After a sign-out: this browser goes to sign in if its own session ended, and the page asks again. */
function after(ended: Ended): void {
  if (ended.this_browser) {
    location.assign(signInPath(location.pathname + location.search));
    return;
  }
  signOuts += 1;
  for (const listener of listeners) listener();
}

/** How many sign-outs this page has made, for `useAnswer`'s `again`. */
export function useSignOuts(): number {
  return useSyncExternalStore(subscribe, () => signOuts);
}

const ask = sharing(([person]: [string | null, number]) => sessions(person));

/** The open sessions of `person`, or everyone's, in one request for every part of the page that asks at once. */
function useSessions(person: string | null) {
  const again = useSignOuts();
  return useAnswer(() => ask([person, again]), [person], again);
}

/** Asks before it signs anyone out, and says what failed. */
function ConfirmSignOut({
  id,
  title,
  words,
  end,
  onClose,
}: {
  id: string;
  title: string;
  words: string;
  end: () => Promise<Ended>;
  onClose: () => void;
}) {
  const { busy, error, run } = useChange();
  return (
    <Dialog id={id} title={title} onClose={onClose}>
      {(close) => (
        <form
          onSubmit={(event) => {
            event.preventDefault();
            run(async () => {
              const ended = await end();
              close();
              after(ended);
            });
          }}
          className="flex flex-col gap-4"
        >
          <p className="text-sm text-pretty text-soft">{words}</p>
          <Problem problem={error} />
          <Actions close={close} busy={busy} action="Sign out" careful />
        </form>
      )}
    </Dialog>
  );
}

const TONES: Record<Network, "good" | "info" | "warn"> = { Home: "good", Tailscale: "info", Outside: "warn" };

/** What ending one session does, as its dialog says it. */
function endWords(session: OpenSession): string {
  if (session.this_browser) return "This is the browser you are using, so you sign in again after.";
  return `${session.person} signs in again to use ${session.browser ?? "that browser"}. Their other sessions stay open.`;
}

/** Sign-ins and IPs: each open session, the last seen first, with a Sign out for each. */
export function Access({ person, picked, pick }: Section) {
  const { value, problem } = useSessions(person);
  const open = value?.sessions ?? null;
  const [asked, setAsked] = useState<OpenSession | null>(null);
  const note = person === null ? open && count(open.length, "active session") : `Sessions for ${person}`;
  const columns: Column<OpenSession>[] = [
    {
      head: "Person",
      person: true,
      cell: (session) => <PersonButton name={session.person} person={person} pick={pick} />,
    },
    {
      head: "IP",
      // A long IPv6 address may break after a colon, so the Sign out button stays in view.
      cell: ({ ip }) => (
        <span className="font-mono whitespace-normal text-ink">
          {ip?.split(":").map((part, at) => (at === 0 ? part : [":", <wbr key={at} />, part])) ?? "—"}
        </span>
      ),
    },
    {
      head: "Network",
      label: "bare",
      cell: (session) => session.network && <Chip tone={TONES[session.network]}>{session.network}</Chip>,
    },
    {
      head: "Browser",
      label: "bare",
      wrap: true,
      cell: (session) => (
        <span className="inline-flex flex-wrap items-center gap-2 text-soft">
          {session.browser ?? "Unknown browser"}
          {session.this_browser && <Chip>This browser</Chip>}
        </span>
      ),
    },
    { head: "First seen", cell: (session) => when(session.added_at) },
    { head: "Last seen", cell: (session) => when(session.seen_at) },
    {
      head: "Sign out",
      label: "hidden",
      cell: (session) => (
        <Button
          variant="danger"
          size="small"
          aria-label={`Sign out ${session.person} on ${session.browser ?? "an unknown browser"}`}
          onClick={() => setAsked(session)}
        >
          Sign out
        </Button>
      ),
    },
  ];
  return (
    <section aria-labelledby="access-title" className="flex flex-col gap-2.5">
      <h2 id="access-title" className="text-sm font-medium text-ink">
        Access
      </h2>
      <section aria-labelledby="sign-ins-title" className={`${CARD} flex min-w-0 flex-col gap-2 pt-4 pb-1.5 sm:px-2`}>
        <div className="flex flex-wrap items-baseline justify-between gap-x-3 gap-y-1 px-4 sm:px-3">
          <h3 id="sign-ins-title" className="text-sm font-medium text-ink">
            Sign-ins and IPs
          </h3>
          {note && <span className="text-[0.8125rem] text-pencil">{note}</span>}
        </div>
        {problem && (
          <div className="px-4 pb-3 sm:px-3">
            <Problem problem={problem} />
          </div>
        )}
        {open?.length === 0 && (
          <p className="px-4 pt-1 pb-3 text-sm text-pencil sm:px-3">
            {person === null ? "No one is signed in." : `${person} is not signed in anywhere.`}
          </p>
        )}
        {open && open.length > 0 && (
          <Table
            label="Sign-ins and IPs"
            columns={columns}
            rows={open}
            keyOf={(session) => session.id}
            picked={picked}
          />
        )}
      </section>
      {asked && (
        <ConfirmSignOut
          id="end-session-title"
          title={
            asked.this_browser
              ? "Sign out this browser?"
              : `Sign out ${asked.person} on ${asked.browser ?? "that browser"}?`
          }
          words={endWords(asked)}
          end={() => endSession(asked.id)}
          onClose={() => setAsked(null)}
        />
      )}
    </section>
  );
}

/** The picked person's last IP in their card. */
export function AccessFacts({ person, picked }: Section) {
  const { value } = useSessions(person);
  if (picked === null) return null;
  return (
    <div>
      <dt>Last IP</dt>
      <dd className="font-mono break-all">{value?.sessions[0]?.ip ?? "—"}</dd>
    </div>
  );
}

/** Ends every session of the person picked, once the admin says so. */
export function SignOutEverywhere({ person }: Section) {
  const { value } = useSessions(person);
  const [asking, setAsking] = useState(false);
  const open = value?.sessions;
  if (person === null || !open?.length) return null;
  const here = open.some((session) => session.this_browser);
  const words = here
    ? `This ends your ${count(open.length, "session")}, this browser’s too, so you sign in again after.`
    : `This ends their ${count(open.length, "session")}. ${person} can sign in again with their password.`;
  return (
    <>
      <Button variant="danger" onClick={() => setAsking(true)}>
        Sign out everywhere
      </Button>
      {asking && (
        <ConfirmSignOut
          id="sign-out-everywhere-title"
          title={`Sign out ${person} everywhere?`}
          words={words}
          end={() => signOutPerson(person)}
          onClose={() => setAsking(false)}
        />
      )}
    </>
  );
}
