import { type KeyboardEvent, type ReactNode, useEffect, useRef, useState } from "react";
import { asApiError, clearHistory, signOut } from "../api";
import { useUser } from "../lib/account";
import { sentence } from "../lib/format";
import { forgetHistory } from "../lib/storage";
import { isBack } from "../lib/tv";
import { Button } from "./Button";
import { PasswordForm } from "./PasswordForm";

/** A dialog of the account menu, which Back closes too. */
function Dialog({
  id,
  title,
  onClose,
  children,
}: {
  id: string;
  title: string;
  onClose: () => void;
  children: (close: () => void) => ReactNode;
}) {
  const dialog = useRef<HTMLDialogElement>(null);
  useEffect(() => {
    if (!dialog.current?.open) dialog.current?.showModal();
  }, []);
  const close = () => dialog.current?.close();
  return (
    <dialog
      ref={dialog}
      data-overlay=""
      aria-labelledby={id}
      onClose={onClose}
      onKeyDown={(event) => {
        if (!isBack(event.nativeEvent)) return;
        event.preventDefault();
        close();
      }}
      className="m-auto w-[calc(100%-2rem)] max-w-sm animate-pop rounded-2xl bg-neutral-900/90 p-6 text-ink inset-ring inset-ring-white/10 backdrop-blur-xl backdrop:bg-black/60 motion-reduce:animate-none"
    >
      <h2 id={id} className="pb-4 text-base font-medium">
        {title}
      </h2>
      {children(close)}
    </dialog>
  );
}

function PasswordDialog({ onClose }: { onClose: () => void }) {
  const [changed, setChanged] = useState(false);
  return (
    <Dialog id="change-password-title" title="Change password" onClose={onClose}>
      {(close) =>
        changed ? (
          <div className="flex flex-col gap-4">
            <p role="status" className="text-sm text-soft">
              Password changed. You are signed out everywhere else.
            </p>
            <Button autoFocus onClick={close} className="self-end">
              Close
            </Button>
          </div>
        ) : (
          <PasswordForm onChanged={() => setChanged(true)}>
            <div className="flex justify-end gap-2">
              <Button onClick={close}>Cancel</Button>
              <Button type="submit" variant="primary">
                Save
              </Button>
            </div>
          </PasswordForm>
        )
      }
    </Dialog>
  );
}

function ClearHistoryDialog({ onClose }: { onClose: () => void }) {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  return (
    <Dialog id="clear-history-title" title="Clear my history?" onClose={onClose}>
      {(close) => (
        <div className="flex flex-col gap-4">
          <p className="text-sm text-soft">
            This forgets what you watched and where you stopped. Saved titles stay, and no download is deleted.
          </p>
          {error && (
            <p role="alert" className="text-sm text-error">
              {sentence(error)}
            </p>
          )}
          <div className="flex justify-end gap-2">
            <Button autoFocus onClick={close}>
              Cancel
            </Button>
            <Button
              variant="primary"
              disabled={busy}
              onClick={() => {
                setBusy(true);
                clearHistory().then(
                  () => {
                    forgetHistory();
                    close();
                  },
                  (thrown) => {
                    setError(asApiError(thrown).message);
                    setBusy(false);
                  },
                );
              }}
            >
              Clear history
            </Button>
          </div>
        </div>
      )}
    </Dialog>
  );
}

/** The pill at the end of the header with who is signed in, and their menu. */
export function AccountMenu() {
  const user = useUser();
  const [open, setOpen] = useState(false);
  const [dialog, setDialog] = useState<"password" | "history" | null>(null);
  const root = useRef<HTMLDivElement>(null);
  const pill = useRef<HTMLButtonElement>(null);
  useEffect(() => {
    if (!open) return;
    root.current?.querySelector<HTMLElement>("[role=menuitem]")?.focus();
    const away = (event: PointerEvent) => {
      if (!root.current?.contains(event.target as Node)) setOpen(false);
    };
    addEventListener("pointerdown", away);
    return () => removeEventListener("pointerdown", away);
  }, [open]);

  // Up and Down move through the items, since a TV remote's arrows leave a menu to it.
  const keys = (event: KeyboardEvent) => {
    if (!open) return;
    if (isBack(event.nativeEvent)) {
      event.preventDefault();
      setOpen(false);
      return pill.current?.focus();
    }
    if (event.key !== "ArrowDown" && event.key !== "ArrowUp") return;
    event.preventDefault();
    const items = [...root.current!.querySelectorAll<HTMLElement>("[role=menuitem]")];
    const at = items.indexOf(document.activeElement as HTMLElement);
    items[(at + (event.key === "ArrowDown" ? 1 : items.length - 1)) % items.length]?.focus();
  };
  const closed = () => {
    setDialog(null);
    pill.current?.focus();
  };
  const choose = (action: () => void) => () => {
    setOpen(false);
    action();
  };
  const item =
    "cursor-pointer rounded-lg px-2.5 py-2 text-left text-sm hover:bg-white/10 focus-visible:bg-white/10 focus-visible:outline-none pointer-coarse:py-3 tv:focus:bg-white/25";
  return (
    <div ref={root} onKeyDown={keys} className="relative ml-2 shrink-0">
      <button
        ref={pill}
        type="button"
        aria-haspopup="menu"
        aria-expanded={open}
        aria-label={`Account: ${user.name}`}
        onClick={() => setOpen(!open)}
        className="grid size-9 cursor-pointer place-items-center rounded-full hover:bg-white/5 aria-expanded:bg-white/8 pointer-coarse:size-11"
      >
        <span
          aria-hidden="true"
          className="grid size-7 place-items-center rounded-full bg-incognito text-xs font-semibold text-paper"
        >
          {[...user.name][0]?.toUpperCase()}
        </span>
      </button>
      {open && (
        <div
          role="menu"
          aria-label="Account"
          data-overlay=""
          className="absolute top-full right-0 z-20 mt-2 flex w-60 animate-pop flex-col rounded-xl border border-white/10 bg-raised/97 p-1 shadow-[0_12px_32px_rgba(0,0,0,0.45)] motion-reduce:animate-none"
        >
          <p className="mb-1 border-b border-rule px-2.5 pt-2 pb-2.5 text-[0.8125rem] text-pencil">
            Signed in as <span className="text-ink">{user.name}</span>
          </p>
          <button
            type="button"
            role="menuitem"
            onClick={choose(() => setDialog("password"))}
            className={`${item} text-soft`}
          >
            Change password
          </button>
          <button
            type="button"
            role="menuitem"
            onClick={choose(() => setDialog("history"))}
            className={`${item} text-soft`}
          >
            Clear my history
          </button>
          <button
            type="button"
            role="menuitem"
            onClick={choose(
              () =>
                void signOut().then(
                  () => location.assign("/login"),
                  () => {},
                ),
            )}
            className={`${item} text-error`}
          >
            Sign out
          </button>
        </div>
      )}
      {dialog === "password" && <PasswordDialog onClose={closed} />}
      {dialog === "history" && <ClearHistoryDialog onClose={closed} />}
    </div>
  );
}
