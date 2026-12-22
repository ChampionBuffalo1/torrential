import { type ReactNode, useState, useSyncExternalStore } from "react";
import { endSession, people, sessions, signInPath } from "../../api";
import { type Answer, useAnswer } from "../../lib/useLatest";
import { Actions, useChange } from "../../ui/Actions";
import { Dialog } from "../../ui/Dialog";
import type { Ended, OpenSession } from "../../wire";
import { Problem } from "./parts";
import { ACTIONS, signOutTitle, signOutWords } from "./words";

/** The signed-in screens, and how many people have an account. */
export type SignedInData = { sessions: OpenSession[]; people: number };

/** Sign-outs made on this page, so every part that shows sessions asks again. */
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

/** How many sign-outs have been made on this page, so a section can ask again when one happens. */
export function useSignOuts(): number {
  return useSyncExternalStore(subscribe, () => signOuts);
}

/**
 * The open sessions, last seen first, and how many people have an account. `retry` asks again,
 * and so does a sign-out or a change of `refresh`.
 */
export function useSignedIn(refresh = 0): Answer<SignedInData> & { retry: () => void } {
  const signOuts = useSignOuts();
  const [retries, setRetries] = useState(0);
  const answer = useAnswer(
    async (signal) => {
      const [open, everyone] = await Promise.all([sessions(null, signal), people(signal)]);
      return { sessions: open.sessions, people: everyone.users.length };
    },
    [],
    signOuts + retries + refresh,
  );
  return { ...answer, retry: () => setRetries((count) => count + 1) };
}

/** Asks before it signs a screen out, and says what failed. */
function ConfirmSignOut({ session, onClose }: { session: OpenSession; onClose: () => void }) {
  const { busy, error, run } = useChange();
  return (
    <Dialog id="sign-out-title" title={signOutTitle(session.person, session.browser)} onClose={onClose}>
      {(close) => (
        <form
          onSubmit={(event) => {
            event.preventDefault();
            run(async () => {
              const ended = await endSession(session.id);
              close();
              after(ended);
            });
          }}
          className="flex flex-col gap-4"
        >
          <p className="text-sm text-pretty text-soft">
            {signOutWords(session.person, session.browser, session.this_browser)}
          </p>
          <Problem problem={error} what="sign out" doing />
          <Actions close={close} busy={busy} action={ACTIONS.signOut} careful />
        </form>
      )}
    </Dialog>
  );
}

/** Signing out a screen, with the dialog that asks first. Render `dialog` once beside the list. */
export function useSignOut(): { ask: (session: OpenSession) => void; dialog: ReactNode } {
  const [asked, setAsked] = useState<OpenSession | null>(null);
  return {
    ask: setAsked,
    dialog: asked !== null && <ConfirmSignOut session={asked} onClose={() => setAsked(null)} />,
  };
}
