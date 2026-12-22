import { useState } from "react";
import { alerts, dismissAlert } from "../../api";
import { useAnswer } from "../../lib/useLatest";
import type { WrongPasswords } from "../../wire";
import { ResetDialog } from "../ResetPassword";
import { useChange } from "../../ui/Actions";
import { Button } from "../../ui/Button";
import { Problem, SectionHeading } from "./parts";
import { ACTIONS, alertDetail, alertTitle, resetPasswordAction, TITLES } from "./words";

function WarningMark() {
  return (
    <svg
      aria-hidden="true"
      width="18"
      height="18"
      viewBox="0 0 16 16"
      fill="none"
      stroke="currentColor"
      strokeWidth={1.5}
      strokeLinecap="round"
      strokeLinejoin="round"
      className="mt-px size-[18px] flex-none text-error"
    >
      <path d="M8 2.2 14 13H2zM8 6.2v3.4M8 11.4v.2" />
    </svg>
  );
}

const ACTION =
  "min-h-[34px] rounded-lg px-3 text-[13px] leading-[1.45] font-medium whitespace-nowrap hover:bg-white/10 max-sm:min-h-11 max-sm:flex-1";

function AlertRow({
  alert,
  busy,
  onReset,
  onDismiss,
}: {
  alert: WrongPasswords;
  busy: boolean;
  onReset: () => void;
  onDismiss: () => void;
}) {
  return (
    <div className="flex flex-wrap items-center gap-x-5 gap-y-2 border-t border-white/[0.08] py-[13px]">
      <div className="flex min-w-0 flex-[1_1_300px] gap-3">
        <WarningMark />
        <div>
          <p className="m-0 flex flex-wrap gap-x-3 text-sm leading-[1.45]">
            <span className="font-medium text-ink">{alertTitle(alert.count, alert.person)}</span>
            <span>{alertDetail(alert)}</span>
          </p>
        </div>
      </div>
      <div className="ml-[30px] flex gap-1.5 max-sm:ml-0 max-sm:w-full">
        <button
          type="button"
          onClick={onReset}
          className={`${ACTION} text-ink shadow-[inset_0_0_0_1px_rgba(255,255,255,.18)]`}
        >
          {resetPasswordAction(alert.person)}
        </button>
        <button
          type="button"
          disabled={busy}
          onClick={onDismiss}
          className={`${ACTION} text-soft disabled:opacity-50 max-sm:shadow-[inset_0_0_0_1px_rgba(255,255,255,.18)]`}
        >
          {ACTIONS.dismiss}
        </button>
      </div>
    </div>
  );
}

/** Names one alert. Its ID is the person's, so a later alert about them differs only in `last`. */
function alertKey(alert: WrongPasswords): string {
  return `${alert.id}:${alert.last}`;
}

/** The wrong-password alerts, or nothing at all while there are none. */
export function NeedsALook({ refresh }: { refresh: number }) {
  const [reload, setReload] = useState(0);
  const { value, problem } = useAnswer((signal) => alerts(signal), [], reload + refresh);
  const [hidden, setHidden] = useState<ReadonlySet<string>>(() => new Set());
  const [resetting, setResetting] = useState<WrongPasswords | null>(null);
  const { busy, error, run } = useChange();

  const hide = (alert: WrongPasswords) => setHidden((current) => new Set(current).add(alertKey(alert)));
  const dismiss = (alert: WrongPasswords) =>
    run(async () => {
      await dismissAlert(alert.id);
      hide(alert);
    });

  const list = value?.wrong_passwords.filter((alert) => !hidden.has(alertKey(alert))) ?? [];
  const failed = problem !== null && value === null;

  return (
    <>
      {(failed || list.length > 0) && (
        <section id="look" aria-labelledby="look-h">
          <SectionHeading id="look-h" title={TITLES.needsALook} />
          {failed ? (
            <div className="flex flex-wrap items-center gap-4 border-t border-white/[0.08] py-[13px]">
              <Problem problem={problem} what="alerts" />
              <Button onClick={() => setReload((count) => count + 1)}>{ACTIONS.tryAgain}</Button>
            </div>
          ) : (
            <>
              {error !== null && <Problem problem={error} what="dismiss the alert" doing />}
              {list.map((alert) => (
                <AlertRow
                  key={alert.id}
                  alert={alert}
                  busy={busy}
                  onReset={() => setResetting(alert)}
                  onDismiss={() => dismiss(alert)}
                />
              ))}
            </>
          )}
        </section>
      )}
      {/* Outside the section: it still shows the new password once the last alert is gone. */}
      {resetting !== null && (
        <ResetDialog name={resetting.person} onClose={() => setResetting(null)} onDone={() => hide(resetting)} />
      )}
    </>
  );
}
