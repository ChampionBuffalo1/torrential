import { useState } from "react";
import { alerts, dismissAlert } from "../../api";
import { useAnswer } from "../../lib/useLatest";
import type { WrongPasswords } from "../../wire";
import { ResetDialog } from "../ResetPassword";
import { useChange } from "../../ui/Actions";
import { Button } from "../../ui/Button";
import { Skeleton } from "../../ui/Skeleton";
import { Problem, SectionHeading } from "./parts";
import { ACTIONS, alertDetail, alertTitle, NOTHING_UNUSUAL, resetPasswordAction, TITLES } from "./words";

function CheckMark() {
  return (
    <svg
      aria-hidden="true"
      width="18"
      height="18"
      viewBox="0 0 16 16"
      fill="none"
      stroke="currentColor"
      strokeWidth={1.8}
      strokeLinecap="round"
      strokeLinejoin="round"
      className="size-[18px] flex-none text-action"
    >
      <path d="M3 8.5 6.3 11.7 13 4.8" />
    </svg>
  );
}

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

export function NeedsALook() {
  const [reload, setReload] = useState(0);
  const { value, problem } = useAnswer((signal) => alerts(signal), [], reload);
  const [hidden, setHidden] = useState<ReadonlySet<string>>(() => new Set());
  const [resetting, setResetting] = useState<WrongPasswords | null>(null);
  const { busy, error, run } = useChange();

  const hide = (id: string) => setHidden((current) => new Set(current).add(id));
  const dismiss = (id: string) =>
    run(async () => {
      await dismissAlert(id);
      hide(id);
    });

  const list = value?.wrong_passwords.filter((alert) => !hidden.has(alert.id)) ?? null;

  return (
    <>
      <SectionHeading id="look-h" title={TITLES.needsALook} />
      {problem !== null && value === null ? (
        <div className="flex flex-wrap items-center gap-4 border-t border-white/[0.08] py-[13px]">
          <Problem problem={problem} what="alerts" />
          <Button onClick={() => setReload((count) => count + 1)}>{ACTIONS.tryAgain}</Button>
        </div>
      ) : list === null ? (
        <div aria-hidden="true">
          <div className="flex flex-wrap items-center gap-x-5 gap-y-2 border-t border-white/[0.08] py-[13px]">
            <div className="flex min-w-0 flex-[1_1_300px] gap-3">
              <Skeleton className="mt-px size-[18px] flex-none rounded-full" />
              <div className="min-w-0 flex-1">
                <Skeleton className="h-5 w-72 max-w-full" />
                <Skeleton className="hidden h-5 w-56 max-w-full max-sm:block" />
              </div>
            </div>
            <div className="ml-[30px] flex gap-1.5 max-sm:ml-0 max-sm:w-full">
              <Skeleton className="h-[34px] w-44 rounded-lg max-sm:h-11 max-sm:flex-1" />
              <Skeleton className="h-[34px] w-28 rounded-lg max-sm:h-11 max-sm:flex-1" />
            </div>
          </div>
        </div>
      ) : list.length === 0 ? (
        <p className="m-0 flex items-center gap-3 border-t border-white/[0.08] py-[13px] text-sm leading-[1.45]">
          <CheckMark />
          <span className="text-ink">{NOTHING_UNUSUAL}</span>
        </p>
      ) : (
        <>
          {error !== null && <Problem problem={error} what="dismiss the alert" doing />}
          {list.map((alert) => (
            <AlertRow
              key={alert.id}
              alert={alert}
              busy={busy}
              onReset={() => setResetting(alert)}
              onDismiss={() => dismiss(alert.id)}
            />
          ))}
        </>
      )}
      {resetting !== null && (
        <ResetDialog name={resetting.person} onClose={() => setResetting(null)} onDone={() => hide(resetting.id)} />
      )}
    </>
  );
}
