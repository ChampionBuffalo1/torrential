import { useState } from "react";
import { type ApiError, asApiError } from "../api";
import { Button } from "./Button";

/** A change a dialog makes: whether it is under way, and what failed of it. */
export function useChange() {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<ApiError | null>(null);
  const run = (change: () => Promise<void>) => {
    setBusy(true);
    setError(null);
    change().then(
      () => setBusy(false),
      (thrown) => {
        setBusy(false);
        setError(asApiError(thrown));
      },
    );
  };
  return { busy, error, run };
}

/**
 * A dialog's Cancel and the action it submits. A `careful` action cannot be undone: it is drawn red,
 * and Cancel has the focus, so Enter does not take it by mistake.
 */
export function Actions({
  close,
  busy,
  action,
  careful = false,
}: {
  close: () => void;
  busy: boolean;
  action: string;
  careful?: boolean;
}) {
  return (
    <div className="flex justify-end gap-2">
      <Button autoFocus={careful} onClick={close}>
        Cancel
      </Button>
      <Button type="submit" variant={careful ? "danger" : "primary"} disabled={busy}>
        {action}
      </Button>
    </div>
  );
}
