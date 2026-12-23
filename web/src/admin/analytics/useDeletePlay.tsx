import { type ReactNode, useState } from "react";
import { deletePlay, type PlayRow } from "../../api";
import { Actions, useChange } from "../../ui/Actions";
import { Dialog } from "../../ui/Dialog";
import { Problem } from "./parts";
import { ACTIONS, deletePlayTitle, deletePlayWords } from "./words";

function ConfirmDelete({
  play,
  onDeleted,
  onClose,
}: {
  play: PlayRow;
  onDeleted: (id: string) => void;
  onClose: () => void;
}) {
  const { busy, error, run } = useChange();
  return (
    <Dialog id="delete-play-title" title={deletePlayTitle(play)} onClose={onClose}>
      {(close) => (
        <form
          onSubmit={(event) => {
            event.preventDefault();
            run(async () => {
              await deletePlay(play.id);
              close();
              onDeleted(play.id);
            });
          }}
          className="flex flex-col gap-4"
        >
          <p className="text-sm text-pretty text-soft">{deletePlayWords(play)}</p>
          <Problem problem={error} what="delete it" doing />
          <Actions close={close} busy={busy} action={ACTIONS.delete} careful />
        </form>
      )}
    </Dialog>
  );
}

/** Deleting a play, with the dialog that asks first. Render `dialog` once beside the list. */
export function useDeletePlay(onDeleted: (id: string) => void): { ask: (play: PlayRow) => void; dialog: ReactNode } {
  const [asked, setAsked] = useState<PlayRow | null>(null);
  return {
    ask: setAsked,
    dialog: asked !== null && <ConfirmDelete play={asked} onDeleted={onDeleted} onClose={() => setAsked(null)} />,
  };
}
