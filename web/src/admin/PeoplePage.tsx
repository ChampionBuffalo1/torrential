import { PlusIcon } from "@heroicons/react/20/solid";
import { type FormEvent, type ReactNode, useEffect, useState } from "react";
import {
  addPerson,
  type ApiError,
  type People,
  people,
  type Person,
  removePerson,
  rename,
  type Role,
  setRole,
} from "../api";
import { loadAccount, useUser } from "../lib/account";
import { setTitle } from "../lib/brand";
import { ago, bytes } from "../lib/format";
import { ROLES, temporaryPassword } from "../lib/people";
import { useLatest } from "../lib/useLatest";
import { Actions, useChange } from "../ui/Actions";
import { Button } from "../ui/Button";
import { Dialog } from "../ui/Dialog";
import { Header } from "../ui/Header";
import { PasswordInput } from "../ui/PasswordForm";
import { Problem } from "../ui/Problem";
import { Skeleton } from "../ui/Skeleton";
import { BackLink, Bar } from "./analytics/parts";
import { people as peopleCount } from "./analytics/words";
import { Avatar, type Column, Table } from "./table";
import { Handover, ResetDialog } from "./ResetPassword";

const FIELD =
  "w-full rounded-xl border border-rule bg-raised px-3.5 py-3 text-base text-ink outline-none focus:border-action tv:focus:outline-solid";

type Open =
  | { dialog: "add" }
  | { dialog: "reset"; person: Person }
  | { dialog: "remove"; person: Person }
  | { dialog: "edit"; person: Person };

function Field({ label, children }: { label: string; children: ReactNode }) {
  return (
    <label className="flex flex-col gap-1.5">
      <span className="text-sm text-pencil">{label}</span>
      {children}
    </label>
  );
}

const ROLE_MEANS: [Role, string][] = [
  ["viewer", "Finds and plays titles"],
  ["admin", "Also manages people and downloads, and sees analytics"],
];

/** Picks a role, with what each one allows. */
function RoleField({ role, disabled = false }: { role: Role; disabled?: boolean }) {
  return (
    <fieldset disabled={disabled} className="flex flex-col gap-1.5 disabled:opacity-50">
      <legend className="mb-1.5 text-sm text-pencil">Role</legend>
      {ROLE_MEANS.map(([value, means]) => (
        <label
          key={value}
          className="flex items-start gap-3 rounded-xl border border-rule bg-raised px-3.5 py-2.5 not-has-disabled:cursor-pointer not-has-disabled:hover:bg-white/5 has-checked:border-action has-focus-visible:outline-2 has-focus-visible:outline-offset-2 has-focus-visible:outline-action"
        >
          <input
            type="radio"
            name="role"
            value={value}
            defaultChecked={value === role}
            className="mt-0.5 size-4 shrink-0 accent-action outline-none"
          />
          <span className="flex flex-col">
            <span className="text-sm font-medium text-ink">{ROLES[value]}</span>
            <span className="text-[13px] text-pretty text-pencil">{means}</span>
          </span>
        </label>
      ))}
    </fieldset>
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
              <Problem problem={error} />
              <Actions close={close} busy={busy} action="Add" />
            </fieldset>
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
          <Problem problem={error} />
          <Actions close={close} busy={busy} action="Remove" careful />
        </form>
      )}
    </Dialog>
  );
}

/** Anyone's name and role, and the way to remove them. A new role signs them out everywhere. */
function EditDialog({
  person,
  you,
  onlyAdmin,
  onRemove,
  onClose,
  onDone,
}: {
  person: Person;
  you: boolean;
  /** The one admin left, who the engine keeps as an admin. */
  onlyAdmin: boolean;
  onRemove: () => void;
  onClose: () => void;
  onDone: (people: People) => void;
}) {
  // A new name is kept even when the new role is refused, so trying again starts from it.
  const [named, setNamed] = useState(person.name);
  const { busy, error, run } = useChange();
  const save = (form: FormData, close: () => void) => {
    const name = String(form.get("name"));
    // A disabled field is not in the form.
    const role = (form.get("role") as Role | null) ?? person.role;
    run(async () => {
      if (name !== named) {
        onDone(await rename(named, name));
        setNamed(name);
      }
      if (role !== person.role) onDone(await setRole(name, role));
      if (you) void loadAccount();
      close();
    });
  };
  const roleNote = onlyAdmin
    ? "The only admin keeps this role. Make another person an admin first."
    : `A new role signs ${you ? "you" : "them"} out everywhere.`;
  return (
    <Dialog id="edit-person-title" title={you ? "Edit your account" : `Edit ${person.name}`} onClose={onClose}>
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
                autoComplete={you ? "username" : "off"}
                maxLength={64}
                defaultValue={person.name}
                className={FIELD}
              />
            </Field>
            <div className="flex flex-col gap-1.5">
              <RoleField role={person.role} disabled={onlyAdmin} />
              <p className="text-[13px] text-pretty text-pencil">{roleNote}</p>
            </div>
            <Problem problem={error} />
            <div className="flex flex-wrap items-center justify-between gap-2">
              {you ? (
                <span />
              ) : (
                <Button variant="danger" onClick={onRemove}>
                  Remove
                </Button>
              )}
              <Actions close={close} busy={busy} action="Save" />
            </div>
          </fieldset>
        </form>
      )}
    </Dialog>
  );
}

/** How many have access, the admins among them, and the bytes of all their plays. */
function summary(users: Person[]): string {
  const admins = users.filter((person) => person.role === "admin").length;
  const space = users.reduce((sum, person) => sum + person.space, 0);
  return [
    `${peopleCount(users.length)} ${users.length === 1 ? "has" : "have"} access`,
    `${admins} ${admins === 1 ? "admin" : "admins"}`,
    `${bytes(space)} used`,
  ].join(" · ");
}

function lastSeen(person: Person): string {
  const seen = person.seen_at === null ? "never" : ago(person.seen_at);
  return seen.charAt(0).toUpperCase() + seen.slice(1);
}

/** Who can access the site, signed in or not: add, edit and remove people, and reset their passwords. */
export function PeoplePage() {
  const user = useUser();
  const [everyone, setEveryone] = useState<People | null>(null);
  const [problem, setProblem] = useState<ApiError | null>(null);
  const [attempt, setAttempt] = useState(0);
  const [open, setOpen] = useState<Open | null>(null);
  useEffect(() => setTitle("People", true), []);
  useLatest(
    people,
    (answer) => {
      setEveryone(answer);
      setProblem(null);
    },
    setProblem,
    [attempt],
  );
  const users = everyone?.users ?? [];
  const most = Math.max(1, ...users.map((person) => person.space));
  const admins = users.filter((person) => person.role === "admin");
  const close = () => setOpen(null);
  const columns: Column<Person>[] = [
    {
      head: "Person",
      cell: (person) => (
        <span className="flex items-center gap-3 font-medium text-ink">
          <Avatar name={person.name} place={users.indexOf(person)} />
          <span className="min-w-0 wrap-anywhere">{person.name}</span>
          {person.id === user.id && <span className="text-[13px] font-normal text-pencil">You</span>}
        </span>
      ),
    },
    {
      head: "Role",
      label: "bare",
      cell: (person) => (
        <span className={person.role === "admin" ? "font-medium text-action" : ""}>{ROLES[person.role]}</span>
      ),
    },
    { head: "Last seen", label: "bare", cell: lastSeen },
    { head: "In history", cell: (person) => person.in_history.toLocaleString("en") },
    {
      head: "Space used",
      cell: (person) => (
        <span className="inline-flex items-center gap-3">
          <Bar fraction={person.space / most} className="w-[72px] flex-none max-lg:hidden" />
          {bytes(person.space)}
        </span>
      ),
    },
    {
      head: "Actions",
      label: "hidden",
      cell: (person) => (
        <span className="flex justify-end gap-2 max-md:mt-2 max-md:justify-stretch">
          <Button
            variant="quiet"
            aria-label={`Reset password of ${person.name}`}
            onClick={() => setOpen({ dialog: "reset", person })}
            className="max-md:flex-1 max-md:inset-ring max-md:inset-ring-white/15"
          >
            Reset password
          </Button>
          <Button
            aria-label={person.id === user.id ? "Edit your account" : `Edit ${person.name}`}
            onClick={() => setOpen({ dialog: "edit", person })}
            className="max-md:flex-1"
          >
            Edit
          </Button>
        </span>
      ),
    },
  ];
  return (
    <div className="flex min-h-dvh flex-col">
      <Header current="admin" />
      <main className="shell flex flex-col gap-7 pb-20 leading-[1.45]">
        <div className="pt-2 sm:pt-6">
          <BackLink />
          <div className="mt-2 flex items-start justify-between gap-4">
            <h1
              id="people"
              className="text-[clamp(2rem,3.2vw,2.75rem)] leading-[1.1] font-semibold tracking-[-0.026em] text-ink"
            >
              People
            </h1>
            <Button variant="primary" onClick={() => setOpen({ dialog: "add" })} className="mt-1.5 shrink-0">
              <PlusIcon aria-hidden="true" className="size-4 fill-current" />
              Add person
            </Button>
          </div>
          {everyone ? (
            <p className="mt-2.5 text-sm tabular-nums">{summary(users)}</p>
          ) : (
            problem === null && <Skeleton className="mt-2.5 h-5 w-60 max-w-full" />
          )}
        </div>
        <section aria-labelledby="people">
          {everyone ? (
            <Table label="People" columns={columns} rows={users} keyOf={(person) => person.id} />
          ) : problem !== null ? (
            <div className="flex flex-col items-start gap-2.5">
              <Problem problem={problem} />
              <Button onClick={() => setAttempt((count) => count + 1)}>Try again</Button>
            </div>
          ) : (
            <Skeleton className="h-64 w-full" />
          )}
        </section>
      </main>
      {open?.dialog === "add" && <AddDialog onClose={close} onDone={setEveryone} />}
      {open?.dialog === "reset" && <ResetDialog name={open.person.name} onClose={close} onDone={setEveryone} />}
      {open?.dialog === "remove" && (
        <RemoveDialog
          person={open.person}
          heir={admins.find((other) => other.id !== open.person.id)?.name}
          onClose={close}
          onDone={setEveryone}
        />
      )}
      {open?.dialog === "edit" && (
        <EditDialog
          person={open.person}
          you={open.person.id === user.id}
          onlyAdmin={open.person.role === "admin" && admins.length === 1}
          onRemove={() => setOpen({ dialog: "remove", person: open.person })}
          onClose={close}
          onDone={setEveryone}
        />
      )}
    </div>
  );
}
