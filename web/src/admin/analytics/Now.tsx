import { Skeleton } from "../../ui/Skeleton";

export function Now() {
  return (
    <div aria-hidden="true" className="flex flex-col gap-2.5">
      <Skeleton className="h-8 w-72 max-w-full sm:h-11" />
      <Skeleton className="h-4 w-56 max-w-full" />
    </div>
  );
}
