import { KeyIcon, PencilIcon, TrashIcon } from "@heroicons/react/20/solid";
import { type FormEvent, type ReactNode, useEffect, useState } from "react";
import {
  addPerson,
  type ApiError,
  asApiError,
  type People,
  people,
  type Person,
  removePerson,
  rename,
  resetPassword,
  type Role,
  setRole,
} from "../api";
import { loadAccount, useUser } from "../lib/account";
import { setTitle } from "../lib/brand";
import { ago, bytes, sentence } from "../lib/format";
import { initial, personColor, temporaryPassword } from "../lib/people";
import { adminPath, Link } from "../router";
import { Button } from "../ui/Button";
import { Dialog } from "../ui/Dialog";
import { Header } from "../ui/Header";
import { PasswordInput } from "../ui/PasswordForm";

const FIELD =
  "w-full rounded-xl border border-rule bg-raised px-3.5 py-3 text-base text-ink outline-none focus:border-action tv:focus:outline-solid";
const ROLES: Record<Role, string> = { admin: "Admin", viewer: "Viewer" };

type Open =
  | { dialog: "add" }
  | { dialog: "reset"; person: Person }
  | { dialog: "remove"; person: Person }
  | { dialog: "edit"; person: Person };

/** A change to the people, and what failed of it. */
function useChange() {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const run = (change: () => Promise<void>) => {
    setBusy(true);
    setError(null);
    change().then(
      () => setBusy(false),
      (thrown) => {
        setBusy(false);
        setError(asApiError(thrown).message);
      },
    );
  };
  return { busy, error, run };
}

function Failed({ error }: { error: string | null }) {
  return error ? (
    <p role="alert" className="text-sm text-error">
      {sentence(error)}
    </p>
  ) : null;
}

function Field({ label, children }: { label: string; children: ReactNode }) {
  return (
    <label className="flex flex-col gap-1.5">
      <span className="text-sm text-pencil">{label}</span>
      {children}
    </label>
  );
}

function RoleField({ role }: { role: Role }) {
  return (
    <Field label="Role">
      <select name="role" defaultValue={role} className={FIELD}>
        {Object.entries(ROLES).map(([value, label]) => (
          <option key={value} value={value}>
            {label}
          </option>
        ))}
      </select>
    </Field>
  );
}

/** A temporary password, shown this once so the admin can hand it over. */
function Handover({ name, password, close }: { name: string; password: string; close: () => void }) {
  return (
    <div className="flex flex-col gap-4">
      <p role="status" className="text-sm text-soft">
        Give {name} this password. It is shown only now, and they choose their own when they sign in.
      </p>
      <p className="rounded-xl bg-raised px-3.5 py-3 font-mono text-base text-ink select-all">{password}</p>
      <Button autoFocus onClick={close} className="self-end">
        Done
      </Button>
    </div>
  );
}

function Actions({ close, busy, action }: { close: () => void; busy: boolean; action: string }) {
  return (
    <div className="flex justify-end gap-2">
      <Button onClick={close}>Cancel</Button>
      <Button type="submit" variant="primary" disabled={busy}>
        {action}
      </Button>
    </div>
  );
}

function AddDialog({ onClose, onDone }: { onClose: () => void; onDone: (people: People) => void }) {
  const [added, setAdded] = useState<{ name: string; password: string } | null>(null);
  const { busy, error, run } = useChange();
  const add = (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    const form = new FormData(event.currentTarget);
    const [name, password] = [String(form.get("name")), String(form.get("password"))];
    run(async () => {
      onDone(await addPerson({ name, password, role: form.get("role") as Role }));
      setAdded({ name, password });
    });
  };
  return (
    <Dialog id="add-person-title" title="Add person" onClose={onClose}>
      {(close) =>
        added ? (
          <Handover {...added} close={close} />
        ) : (
          <form onSubmit={add}>
            <fieldset disabled={busy} className="flex flex-col gap-4">
              <Field label="Username">
                <input name="name" required autoComplete="off" maxLength={64} className={FIELD} />
              </Field>
              <Field label="Temporary password">
                <PasswordInput
                  name="password"
                  required
                  autoComplete="off"
                  defaultValue={temporaryPassword()}
                  className={`${FIELD} font-mono`}
                />
              </Field>
              <RoleField role="viewer" />
              <Failed error={error} />
              <Actions close={close} busy={busy} action="Add" />
            </fieldset>
          </form>
        )
      }
    </Dialog>
  );
}

function ResetDialog({
  person,
  onClose,
  onDone,
}: {
  person: Person;
  onClose: () => void;
  onDone: (people: People) => void;
}) {
  const [password, setPassword] = useState<string | null>(null);
  const { busy, error, run } = useChange();
  const reset = (event: FormEvent) => {
    event.preventDefault();
    const chosen = temporaryPassword();
    run(async () => {
      onDone(await resetPassword(person.name, chosen));
      setPassword(chosen);
    });
  };
  return (
    <Dialog id="reset-password-title" title={`Reset ${person.name}’s password?`} onClose={onClose}>
      {(close) =>
        password ? (
          <Handover name={person.name} password={password} close={close} />
        ) : (
          <form onSubmit={reset} className="flex flex-col gap-4">
            <p className="text-sm text-soft">
              They are signed out everywhere, and sign in again with a temporary password you hand them.
            </p>
            <Failed error={error} />
            <Actions close={close} busy={busy} action="Reset password" />
          </form>
        )
      }
    </Dialog>
  );
}

function RemoveDialog({
  person,
  heir,
  onClose,
  onDone,
}: {
  person: Person;
  heir: string | undefined;
  onClose: () => void;
  onDone: (people: People) => void;
}) {
  const { busy, error, run } = useChange();
  return (
    <Dialog id="remove-person-title" title={`Remove ${person.name}?`} onClose={onClose}>
      {(close) => (
        <form
          onSubmit={(event) => {
            event.preventDefault();
            run(async () => {
              onDone(await removePerson(person.name));
              close();
            });
          }}
          className="flex flex-col gap-4"
        >
          <p className="text-sm text-soft">
            This deletes their history, their sessions and their watch time. The downloads they started stay, and count
            for {heir ?? "the admin"}.
          </p>
          <Failed error={error} />
          <Actions close={close} busy={busy} action="Remove" />
        </form>
      )}
    </Dialog>
  );
}

/** The admin's own name and role. A new role signs them out everywhere. */
function EditDialog({
  person,
  onClose,
  onDone,
}: {
  person: Person;
  onClose: () => void;
  onDone: (people: People) => void;
}) {
  // A new name is kept even when the new role is refused, so trying again starts from it.
  const [named, setNamed] = useState(person.name);
  const { busy, error, run } = useChange();
  const save = (form: FormData, close: () => void) => {
    const [name, role] = [String(form.get("name")), form.get("role") as Role];
    run(async () => {
      if (name !== named) {
        onDone(await rename(named, name));
        setNamed(name);
      }
      if (role !== person.role) onDone(await setRole(name, role));
      void loadAccount();
      close();
    });
  };
  return (
    <Dialog id="edit-person-title" title="Edit your account" onClose={onClose}>
      {(close) => (
        <form
          onSubmit={(event) => {
            event.preventDefault();
            save(new FormData(event.currentTarget), close);
          }}
        >
          <fieldset disabled={busy} className="flex flex-col gap-4">
            <Field label="Username">
              <input
                name="name"
                required
                autoComplete="username"
                maxLength={64}
                defaultValue={person.name}
                className={FIELD}
              />
            </Field>
            <RoleField role={person.role} />
            <p className="text-sm text-pencil">A new role signs you out everywhere.</p>
            <Failed error={error} />
            <Actions close={close} busy={busy} action="Save" />
          </fieldset>
        </form>
      )}
    </Dialog>
  );
}

function PersonRow({
  person,
  place,
  you,
  open,
}: {
  person: Person;
  place: number;
  you: boolean;
  open: (open: Open) => void;
}) {
  const cell = "border-t border-white/6 px-4 py-3";
  const action = "inline-grid size-8 place-items-center rounded-lg text-soft hover:bg-white/10 hover:text-ink";
  const [Change, change] = you ? [PencilIcon, "Edit your account"] : [TrashIcon, `Remove ${person.name}`];
  const seen = person.seen_at === null ? "never" : ago(person.seen_at);
  return (
    <tr>
      <td className={`${cell} sticky left-0 bg-paper`}>
        <span className="flex items-center gap-2.5 font-medium text-ink">
          <span
            aria-hidden="true"
            style={{ backgroundColor: personColor(place) }}
            className="grid size-6 shrink-0 place-items-center rounded-full text-[0.6875rem] font-semibold text-paper"
          >
            {initial(person.name)}
          </span>
          {person.name}
        </span>
      </td>
      <td className={cell}>{ROLES[person.role]}</td>
      <td className={`${cell} text-right`}>{person.in_history}</td>
      <td className={`${cell} text-right`}>{bytes(person.space)}</td>
      <td className={`${cell} whitespace-nowrap text-pencil`}>{seen.charAt(0).toUpperCase() + seen.slice(1)}</td>
      <td className={`${cell} py-2 text-right whitespace-nowrap`}>
        <button
          type="button"
          aria-label={`Reset password of ${person.name}`}
          title="Reset password"
          onClick={() => open({ dialog: "reset", person })}
          className={action}
        >
          <KeyIcon aria-hidden="true" className="size-4" />
        </button>
        <button
          type="button"
          aria-label={change}
          title={you ? "Edit" : "Remove"}
          onClick={() => open({ dialog: you ? "edit" : "remove", person })}
          className={action}
        >
          <Change aria-hidden="true" className="size-4" />
        </button>
      </td>
    </tr>
  );
}

function SignInElsewhere({ reach }: { reach: People["reach"] }) {
  return (
    <section
      aria-labelledby="sign-in-elsewhere"
      className="flex flex-wrap items-center gap-5 rounded-xl border border-rule bg-raised p-4"
    >
      {reach && (
        <img
          src={`data:image/svg+xml,${encodeURIComponent(reach.qr_svg)}`}
          alt={`QR code of ${reach.address}`}
          className="size-32 rounded-lg"
        />
      )}
      <div className="flex max-w-[52ch] flex-col gap-1">
        <h2 id="sign-in-elsewhere" className="text-sm font-medium text-ink">
          Sign in from another device
        </h2>
        {reach ? (
          <p className="text-sm text-pretty">
            Open <span className="font-mono break-all text-ink select-all">{reach.address}</span> on a phone, TV or
            computer, or scan the code, and sign in with the username and password you gave them.
          </p>
        ) : (
          <p className="text-sm text-pretty">This computer has no address another device can reach yet.</p>
        )}
      </div>
    </section>
  );
}

/** Account management: add, reset and remove people, and where another device signs in. */
export function PeoplePage() {
  const user = useUser();
  const [everyone, setEveryone] = useState<People | null>(null);
  const [problem, setProblem] = useState<ApiError | null>(null);
  const [open, setOpen] = useState<Open | null>(null);
  useEffect(() => {
    setTitle("People", true);
    const stop = new AbortController();
    people(stop.signal).then(setEveryone, (thrown) => {
      if (!stop.signal.aborted) setProblem(asApiError(thrown));
    });
    return () => stop.abort();
  }, []);
  const users = everyone?.users ?? [];
  const close = () => setOpen(null);
  const head = "border-b border-rule px-4 py-2.5 font-medium whitespace-nowrap";
  return (
    <div className="mx-auto flex min-h-dvh max-w-5xl flex-col px-page pb-16">
      <Header current="admin" />
      <main className="flex flex-col gap-7 pt-[min(3vh,--spacing(6))]">
        <section aria-labelledby="people" className="flex flex-col gap-3">
          <div className="flex flex-wrap items-end justify-between gap-3">
            <div>
              <Link
                href={adminPath({ person: null, range: "30d" })}
                className="relative hit-area rounded-sm text-xs tracking-wide text-pencil uppercase hover:text-ink"
              >
                Activity
              </Link>
              <h1 id="people" className="text-2xl font-semibold tracking-tight text-ink">
                People
              </h1>
            </div>
            <Button variant="primary" onClick={() => setOpen({ dialog: "add" })}>
              <svg
                aria-hidden="true"
                viewBox="0 0 16 16"
                fill="none"
                stroke="currentColor"
                strokeWidth={1.8}
                strokeLinecap="round"
                className="size-3.5"
              >
                <path d="M8 3v10M3 8h10" />
              </svg>
              Add person
            </Button>
          </div>
          {problem && (
            <p role="alert" className="text-sm text-pretty text-error">
              {sentence(problem.message)}
              {problem.hint && <span className="text-pencil"> {sentence(problem.hint)}</span>}
            </p>
          )}
          {everyone && (
            <>
              <div className="relative overflow-x-auto rounded-xl border border-rule">
                <table className="w-full min-w-150 border-collapse text-left text-sm tabular-nums">
                  <thead className="text-[0.8125rem] text-pencil">
                    <tr>
                      <th scope="col" className={`${head} sticky left-0 bg-paper`}>
                        Username
                      </th>
                      <th scope="col" className={head}>
                        Role
                      </th>
                      <th scope="col" className={`${head} text-right`}>
                        In history
                      </th>
                      <th scope="col" className={`${head} text-right`}>
                        Space used
                      </th>
                      <th scope="col" className={head}>
                        Last seen
                      </th>
                      <th scope="col" className={head}>
                        <span className="sr-only">Actions</span>
                      </th>
                    </tr>
                  </thead>
                  <tbody>
                    {users.map((person, place) => (
                      <PersonRow
                        key={person.id}
                        person={person}
                        place={place}
                        you={person.id === user.id}
                        open={setOpen}
                      />
                    ))}
                  </tbody>
                </table>
              </div>
              <p className="text-sm text-pretty text-pencil">
                Each person keeps their own history.{" "}
                {everyone.max === null
                  ? "Downloads all go to one folder, with no limit."
                  : `Downloads all go to one folder and count against the ${bytes(everyone.max)} shared limit.`}
              </p>
            </>
          )}
        </section>
        {everyone && <SignInElsewhere reach={everyone.reach} />}
      </main>
      {open?.dialog === "add" && <AddDialog onClose={close} onDone={setEveryone} />}
      {open?.dialog === "reset" && <ResetDialog person={open.person} onClose={close} onDone={setEveryone} />}
      {open?.dialog === "remove" && (
        <RemoveDialog
          person={open.person}
          heir={users.find((other) => other.role === "admin" && other.id !== open.person.id)?.name}
          onClose={close}
          onDone={setEveryone}
        />
      )}
      {open?.dialog === "edit" && <EditDialog person={open.person} onClose={close} onDone={setEveryone} />}
    </div>
  );
}
