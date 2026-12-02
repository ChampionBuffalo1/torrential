import { useSyncExternalStore } from "react";
import { branding } from "../api";
import { isIncognito, onIncognitoChange } from "./incognito";

const DEFAULT = "torrential";

let brand: { name: string; icon: string | null } = { name: DEFAULT, icon: null };
let page: string | null = null;
let safe = false;
const listeners = new Set<() => void>();

function render(): void {
  const shown = isIncognito() && !safe ? null : page;
  document.title = shown ? `${shown} · ${brand.name}` : brand.name;
}

/**
 * Names the browser tab after `current`, followed by the app's name.
 * In incognito only a `safe` name is shown, so what was watched or searched stays out of the browser's history.
 */
export function setTitle(current: string | null, isSafe = false): void {
  page = current;
  safe = isSafe;
  render();
}

onIncognitoChange(render);

export function useBrand(): typeof brand {
  return useSyncExternalStore(
    (changed) => {
      listeners.add(changed);
      return () => listeners.delete(changed);
    },
    () => brand,
  );
}

export function loadBrand(): void {
  branding().then(
    (loaded) => {
      brand = { name: loaded.name || DEFAULT, icon: loaded.icon };
      if (loaded.favicon) document.querySelector<HTMLLinkElement>('link[rel="icon"]')!.href = loaded.favicon;
      render();
      listeners.forEach((changed) => changed());
    },
    () => {},
  );
}
