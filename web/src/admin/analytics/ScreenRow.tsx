import type { OpenSession } from "../../wire";
import { CELL } from "./parts";
import { ACTIONS, lastSeen, signOutLabel, THIS_BROWSER, UNKNOWN_BROWSER } from "./words";

/** One signed-in screen: who, where, when they were last seen, their address and a sign-out button. */
export function ScreenRow({ session, onSignOut }: { session: OpenSession; onSignOut: (session: OpenSession) => void }) {
  return (
    <tr className="text-[14px] leading-[1.45] max-sm:border-t max-sm:border-white/[0.07]">
      <th
        scope="row"
        className={`${CELL.screens} wrap-anywhere font-medium text-ink max-sm:col-start-1 max-sm:row-start-1 max-sm:text-[15px]`}
      >
        {session.person}
      </th>
      <td className={`${CELL.screens} wrap-anywhere max-sm:col-start-1 max-sm:row-start-2 max-sm:text-[13px]`}>
        {session.browser ?? UNKNOWN_BROWSER}
      </td>
      <td
        className={`${CELL.screens} max-sm:col-start-1 max-sm:row-start-3 max-sm:text-[13px] max-sm:text-pencil max-sm:before:content-['Seen_']`}
      >
        {lastSeen(session.seen_at)}
      </td>
      <td
        className={`${CELL.screens} wrap-anywhere [font-family:ui-monospace,Menlo,monospace] text-[12px] text-pencil max-sm:col-start-2 max-sm:row-start-3 max-sm:text-right`}
      >
        {session.ip ?? "—"}
      </td>
      <td
        className={`${CELL.screens} text-right max-sm:col-start-2 max-sm:row-start-1 max-sm:row-span-2 max-sm:self-center`}
      >
        {session.this_browser ? (
          <span className="inline-block text-[13px] leading-8 whitespace-nowrap text-pencil">{THIS_BROWSER}</span>
        ) : (
          <button
            type="button"
            aria-label={signOutLabel(session.person, session.browser)}
            onClick={() => onSignOut(session)}
            className="min-h-8 text-[13px] font-medium whitespace-nowrap text-error hover:bg-transparent hover:text-action pointer-coarse:min-h-11"
          >
            {ACTIONS.signOut}
          </button>
        )}
      </td>
    </tr>
  );
}
