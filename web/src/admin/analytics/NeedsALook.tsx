import { Skeleton } from "../../ui/Skeleton";
import { SectionHeading } from "./parts";
import { TITLES } from "./words";

export function NeedsALook() {
  return (
    <>
      <SectionHeading id="look-h" title={TITLES.needsALook} />
      <div aria-hidden="true" className="mt-1">
        <Skeleton className="h-12 w-full" />
      </div>
    </>
  );
}
