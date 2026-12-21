import { useSyncExternalStore } from "react";
import { type ApiError, asApiError, EngineError, me, type Features, type User } from "../api";
import { keepHistoryFor } from "./storage";

export type Account =
  { state: "loading" } | { state: "failed"; error: ApiError } | { state: "signed"; user: User; features: Features };

let account: Account = { state: "loading" };
const listeners = new Set<() => void>();

function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

/** Reads who is signed in, at start and after their password changes. A browser that is not signed in leaves for the sign-in page. */
export async function loadAccount(): Promise<void> {
  try {
    const { user, features } = await me();
    keepHistoryFor(user.id);
    account = { state: "signed", user, features };
  } catch (thrown) {
    if (thrown instanceof EngineError && thrown.status === 401) return;
    account = { state: "failed", error: asApiError(thrown) };
  }
  listeners.forEach((listener) => listener());
}

export function useAccount(): Account {
  return useSyncExternalStore(subscribe, () => account);
}

/** The person signed in, for what shows only once the account has loaded. */
export function useUser(): User {
  const current = useAccount();
  if (current.state !== "signed") throw new Error("read before the account loaded");
  return current.user;
}

export function useFeatures(): Features {
  const current = useAccount();
  if (current.state !== "signed") throw new Error("read before the account loaded");
  return current.features;
}
