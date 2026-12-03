import { EyeIcon, EyeSlashIcon } from "@heroicons/react/24/outline";
import { type FormEvent, type InputHTMLAttributes, type ReactNode, useState } from "react";
import { asApiError, changePassword, keepPassword } from "../api";
import { loadAccount } from "../lib/account";
import { useRemote } from "../lib/remote";
import { useRoute } from "../router";

/** A password input with an eye that shows what is typed. */
export function PasswordInput({ className, ...props }: InputHTMLAttributes<HTMLInputElement>) {
  const [shown, setShown] = useState(false);
  const Eye = shown ? EyeSlashIcon : EyeIcon;
  return (
    <span className="relative flex">
      <input {...props} type={shown ? "text" : "password"} className={`${className} pr-12`} />
      <button
        type="button"
        aria-label="Show password"
        aria-pressed={shown}
        onClick={() => setShown(!shown)}
        className="absolute inset-y-0 right-0 grid w-12 cursor-pointer place-items-center text-pencil hover:text-ink"
      >
        <Eye aria-hidden="true" className="size-5" />
      </button>
    </span>
  );
}

function Field({ name, label, autoComplete }: { name: string; label: string; autoComplete: string }) {
  return (
    <label className="flex flex-col gap-1.5">
      <span className="text-sm text-pencil">{label}</span>
      <PasswordInput
        name={name}
        required
        autoComplete={autoComplete}
        className="w-full rounded-xl border border-rule bg-raised px-3.5 py-3 text-base text-ink outline-none focus:border-action tv:focus:outline-solid"
      />
    </label>
  );
}

/** The current password and a new one twice. `children` are its buttons, one of them the submit. */
export function PasswordForm({ onChanged, children }: { onChanged: () => void; children: ReactNode }) {
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const save = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    const form = new FormData(event.currentTarget);
    const [current, chosen, again] = ["current", "new", "again"].map((name) => String(form.get(name)));
    if (chosen !== again) return setError("The new passwords do not match, so type them again.");
    setBusy(true);
    try {
      await changePassword(current!, chosen!);
      onChanged();
    } catch (thrown) {
      setError(asApiError(thrown).message);
      setBusy(false);
    }
  };
  return (
    <form onSubmit={save}>
      <fieldset disabled={busy} className="flex flex-col gap-4">
        <Field name="current" label="Current password" autoComplete="current-password" />
        <Field name="new" label="New password" autoComplete="new-password" />
        <Field name="again" label="Repeat password" autoComplete="new-password" />
        {children}
        <p role="status" className="min-h-[1.5em] text-sm text-error">
          {error}
        </p>
      </fieldset>
    </form>
  );
}

/** Before anything else loads, a person whose password the admin set chooses their own. */
export function ChoosePassword() {
  useRemote(useRoute());
  const [error, setError] = useState<string | null>(null);
  const skip = () => keepPassword().then(loadAccount, (thrown) => setError(asApiError(thrown).message));
  return (
    <main className="flex min-h-dvh items-center justify-center p-6 text-base">
      <div className="flex w-full max-w-[26rem] flex-col gap-6">
        <div className="flex flex-col gap-2">
          <h1 className="text-lg font-semibold tracking-tight text-ink">Choose a new password</h1>
          <p>The admin set your password. Choose your own before you go on.</p>
        </div>
        <PasswordForm onChanged={() => void loadAccount()}>
          <button
            type="submit"
            className="min-h-12 cursor-pointer rounded-xl bg-action p-3.5 font-medium text-paper disabled:opacity-50"
          >
            Choose password
          </button>
          <button
            type="button"
            onClick={() => void skip()}
            className="min-h-12 cursor-pointer rounded-xl p-3.5 font-medium text-soft hover:text-ink disabled:opacity-50"
          >
            Skip for now
          </button>
        </PasswordForm>
        {error && (
          <p role="alert" className="text-sm text-error">
            {error}
          </p>
        )}
      </div>
    </main>
  );
}
