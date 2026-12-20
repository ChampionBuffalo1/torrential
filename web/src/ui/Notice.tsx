import { ExclamationCircleIcon, ExclamationTriangleIcon, InformationCircleIcon } from "@heroicons/react/24/outline";
import type { ReactNode } from "react";
import { IncognitoIcon } from "./IncognitoButton";

export type NoticeTone = "info" | "incognito" | "warn" | "error";

const TONES: Record<NoticeTone, { box: string; icon: string }> = {
  info: { box: "bg-info/10 inset-ring-info/33", icon: "text-info" },
  incognito: { box: "bg-incognito/10 inset-ring-incognito/33", icon: "text-incognito" },
  warn: { box: "bg-warn/8 inset-ring-warn/33", icon: "text-warn" },
  error: { box: "bg-error/10 inset-ring-error/33", icon: "text-error" },
};

function ToneIcon({ tone, className }: { tone: NoticeTone; className: string }) {
  if (tone === "incognito") return <IncognitoIcon className={className} />;
  const Icon =
    tone === "warn" ? ExclamationTriangleIcon : tone === "error" ? ExclamationCircleIcon : InformationCircleIcon;
  return <Icon aria-hidden="true" className={className} />;
}

/** An inline notice with a tone icon, an optional bold lead sentence, and its body. */
export function Notice({
  tone = "info",
  lead,
  children,
  icon,
  role,
  className = "",
}: {
  tone?: NoticeTone;
  /** Words in ink before the body, such as `Incognito.`. */
  lead?: ReactNode;
  children?: ReactNode;
  /** Replaces the tone's icon. It takes the tone's colour. */
  icon?: ReactNode;
  role?: "status" | "alert";
  className?: string;
}) {
  const look = TONES[tone];
  return (
    <div
      role={role}
      className={`flex items-start gap-3 rounded-xl px-4 py-3.5 text-[0.90625rem] leading-[1.5] text-soft inset-ring ${look.box} ${className}`}
    >
      <span className={`mt-px flex shrink-0 ${look.icon}`}>
        {icon ?? <ToneIcon tone={tone} className="size-[1.125rem] shrink-0" />}
      </span>
      <div className="min-w-0">
        {lead !== undefined && <strong className="font-semibold text-ink">{lead}</strong>}
        {lead !== undefined && children !== undefined && children !== null && " "}
        {children}
      </div>
    </div>
  );
}
