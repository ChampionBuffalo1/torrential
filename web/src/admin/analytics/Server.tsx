import { useState } from "react";
import { Skeleton } from "../../ui/Skeleton";
import { SectionHeading } from "./parts";
import { SEE_LESS_SERVER, SEE_MORE_SERVER, TITLES } from "./words";

export function Server() {
  const [open, setOpen] = useState(false);
  return (
    <>
      <SectionHeading
        id="server-h"
        title={TITLES.server}
        more={{
          kind: "toggle",
          expanded: open,
          label: open ? SEE_LESS_SERVER : SEE_MORE_SERVER,
          onToggle: () => setOpen(!open),
        }}
      />
      <div aria-hidden="true" className="mt-1">
        <Skeleton className="h-4 w-72 max-w-full" />
      </div>
    </>
  );
}
