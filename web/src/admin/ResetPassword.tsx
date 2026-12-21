import { type FormEvent, useState } from "react";
import { type People, resetPassword } from "../api";
import { temporaryPassword } from "../lib/people";
import { ACTIONS, handoverNote, RESET_PASSWORD_BODY, resetPasswordTitle } from "./analytics/words";
import { Actions, useChange } from "../ui/Actions";
import { Button } from "../ui/Button";
import { Dialog } from "../ui/Dialog";
import { Problem } from "../ui/Problem";

/** A temporary password, shown this once so the admin can hand it over. */
export function Handover({ name, password, close }: { name: string; password: string; close: () => void }) {
  return (
    <div className="flex flex-col gap-4">
      <p role="status" className="text-sm text-soft">
        {handoverNote(name)}
      </p>
      <p className="rounded-xl bg-raised px-3.5 py-3 font-mono text-base text-ink select-all">{password}</p>
      <Button autoFocus onClick={close} className="self-end">
        {ACTIONS.done}
      </Button>
    </div>
  );
}

/** Resets `name`'s password after the admin says so, then shows the temporary password once. */
export function ResetDialog({
  name,
  onClose,
  onDone,
}: {
  name: string;
  onClose: () => void;
  onDone?: (people: People) => void;
}) {
  const [password, setPassword] = useState<string | null>(null);
  const { busy, error, run } = useChange();
  const reset = (event: FormEvent) => {
    event.preventDefault();
    const chosen = temporaryPassword();
    run(async () => {
      onDone?.(await resetPassword(name, chosen));
      setPassword(chosen);
    });
  };
  return (
    <Dialog id="reset-password-title" title={resetPasswordTitle(name)} onClose={onClose}>
      {(close) =>
        password ? (
          <Handover name={name} password={password} close={close} />
        ) : (
          <form onSubmit={reset} className="flex flex-col gap-4">
            <p className="text-sm text-soft">{RESET_PASSWORD_BODY}</p>
            <Problem problem={error} />
            <Actions close={close} busy={busy} action={ACTIONS.resetPassword} />
          </form>
        )
      }
    </Dialog>
  );
}
