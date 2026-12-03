import { type ReactNode, useEffect, useRef } from "react";
import { isBack } from "../lib/tv";

/** A modal dialog, which Back closes too. */
export function Dialog({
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
