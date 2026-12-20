import { useEffect } from "react";
import { setLinkMode, useLinkMode } from "../lib/linkMode";
import { homePath, navigate, useRoute } from "../router";
import { MagnetIcon } from "./MagnetIcon";

/** Turns link mode on or off, with L from anywhere on the page. Turning it on goes to home, where the link field is. */
export function LinkModeButton() {
  const on = useLinkMode();
  const home = useRoute().page === "home";
  useEffect(() => {
    const pressed = (event: KeyboardEvent) => {
      if (event.key.toLowerCase() !== "l" || event.metaKey || event.ctrlKey || event.altKey) return;
      if ((event.target as Element).closest("input, textarea, select")) return;
      event.preventDefault();
      toggle(!on, home);
    };
    addEventListener("keydown", pressed);
    return () => removeEventListener("keydown", pressed);
  }, [on, home]);

  return (
    <button
      type="button"
      aria-pressed={on}
      aria-label="Play a link"
      title="Play a link (L)"
      onClick={() => toggle(!on, home)}
      className={`grid size-9 cursor-pointer place-items-center rounded-lg max-sm:size-11 max-sm:rounded-[0.625rem] pointer-coarse:size-11 pointer-coarse:rounded-[0.625rem] ${on ? "bg-action/16 text-action" : "text-soft hover:bg-white/5 hover:text-ink"}`}
    >
      <MagnetIcon className="size-[1.125rem]" />
    </button>
  );
}

function toggle(on: boolean, home: boolean): void {
  setLinkMode(on);
  if (on && !home) navigate(homePath());
}
