import { type RefObject, useRef } from "react";
import { setIncognito, useIncognito } from "../lib/incognito";
import { isBack } from "../lib/tv";
import { Button } from "./Button";

export function IncognitoIcon({
  filled = false,
  className = "size-5.5 shrink-0",
}: {
  filled?: boolean;
  className?: string;
}) {
  return (
    <svg
      aria-hidden="true"
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth={1.6}
      strokeLinecap="round"
      strokeLinejoin="round"
      className={className}
    >
      <path d="M3 11h18" />
      <path
        d="M6.5 11 8 5.5c.2-.6.8-.9 1.4-.7L12 5.6l2.6-.8c.6-.2 1.2.1 1.4.7L17.5 11Z"
        fill={filled ? "currentColor" : "none"}
      />
      <circle cx="7.5" cy="16.5" r="2.75" />
      <circle cx="16.5" cy="16.5" r="2.75" />
      <path d="M10.25 16.5c1.1-.8 2.4-.8 3.5 0" />
    </svg>
  );
}

/** Asks before incognito ends, since that deletes what it downloaded. */
function LeaveDialog({ dialog }: { dialog: RefObject<HTMLDialogElement | null> }) {
  const close = () => dialog.current?.close();
  const leave = () => {
    close();
    setIncognito(false);
  };
  return (
    <dialog
      ref={dialog}
      aria-labelledby="leave-incognito-title"
      onKeyDown={(event) => {
        if (!isBack(event.nativeEvent)) return;
        event.preventDefault();
        close();
      }}
      onClick={(event) => event.target === event.currentTarget && close()}
      className="m-auto w-[calc(100%-2rem)] max-w-xs animate-pop rounded-2xl bg-neutral-900/90 p-0 text-ink inset-ring inset-ring-white/10 backdrop-blur-xl backdrop:bg-black/60 motion-reduce:animate-none"
    >
      <h2 id="leave-incognito-title" className="flex items-center gap-2 px-6 pt-5 pb-4 text-base font-medium">
        <span className="text-incognito">
          <IncognitoIcon filled />
        </span>
        Leave incognito?
      </h2>
      <div className="flex justify-end gap-2 px-6 pb-5">
        <Button autoFocus onClick={close}>
          No
        </Button>
        <Button variant="primary" onClick={leave}>
          Yes
        </Button>
      </div>
    </dialog>
  );
}

export function IncognitoButton() {
  const on = useIncognito();
  const dialog = useRef<HTMLDialogElement>(null);
  return (
    <>
      <button
        type="button"
        aria-pressed={on}
        aria-label={on ? "Turn off incognito" : "Turn on incognito"}
        title="Incognito"
        onClick={() => (on ? dialog.current?.showModal() : setIncognito(true))}
        className={`grid size-9 cursor-pointer place-items-center rounded-lg max-sm:size-11 max-sm:rounded-[0.625rem] pointer-coarse:size-11 pointer-coarse:rounded-[0.625rem] ${on ? "text-incognito" : "text-soft hover:bg-white/5 hover:text-ink"}`}
      >
        <IncognitoIcon filled={on} className="size-[1.125rem]" />
      </button>
      <LeaveDialog dialog={dialog} />
    </>
  );
}
