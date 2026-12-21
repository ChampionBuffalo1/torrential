import { screensPath } from "../../router";
import { Skeleton } from "../../ui/Skeleton";
import { SectionHeading } from "./parts";
import { SEE_MORE_SCREENS, TITLES } from "./words";

export function SignedIn() {
  return (
    <>
      <SectionHeading
        id="in-h"
        title={TITLES.signedIn}
        more={{ kind: "link", href: screensPath(), label: SEE_MORE_SCREENS }}
      />
      <div aria-hidden="true" className="mt-2 flex flex-col gap-3">
        <Skeleton className="h-4 w-48 max-w-full" />
        {[0, 1, 2, 3].map((row) => (
          <div key={row} className="flex flex-col gap-1.5">
            <Skeleton className="h-4 w-24" />
            <Skeleton className="h-3 w-32" />
          </div>
        ))}
      </div>
    </>
  );
}
