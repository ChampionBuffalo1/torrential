import { playedPath } from "../../router";
import { Button } from "../../ui/Button";
import { PLAYED_COLUMNS, GhostRows, PlayRow } from "./PlayRow";
import { Problem, RangeControl, RowTable, SectionHeading } from "./parts";
import { RANGE_OPTIONS, type AnalyticsRange } from "./ranges";
import { useDeletePlay } from "./useDeletePlay";
import { useNear } from "./useNear";
import { OVERVIEW_PLAYS, usePlays } from "./usePlays";
import { ACTIONS, NOTHING_PLAYED, PLAYS_RANGE_LABEL, SEE_MORE_PLAYED, TABLES, TITLES } from "./words";

export function WhatWasPlayed({
  range,
  onRange,
  refresh,
}: {
  range: AnalyticsRange;
  onRange: (range: AnalyticsRange) => void;
  refresh: number;
}) {
  const [nearRef, near] = useNear(400);
  const { state, retry, deleted } = usePlays({ range, limit: OVERVIEW_PLAYS, enabled: near, refresh });
  const { ask, dialog } = useDeletePlay((id) => {
    deleted(id);
    // Brings in the play that takes the freed row.
    retry();
  });
  return (
    <div ref={nearRef} className="text-sm leading-[1.45]">
      <SectionHeading
        id="played-h"
        title={TITLES.whatWasPlayed}
        more={{ kind: "link", href: playedPath({ range }), label: SEE_MORE_PLAYED }}
      >
        <RangeControl
          label={PLAYS_RANGE_LABEL}
          value={range}
          options={RANGE_OPTIONS}
          onChange={onRange}
          className="max-sm:mt-[2px] max-sm:mb-1"
        />
      </SectionHeading>
      {state.status === "failed" ? (
        <div className="mt-2 flex flex-wrap items-center gap-3">
          {state.error && <Problem problem={state.error} what="plays" />}
          <Button size="small" variant="quiet" onClick={retry}>
            {ACTIONS.tryAgain}
          </Button>
        </div>
      ) : (
        <>
          <RowTable label={TABLES.whatWasPlayed} variant="played" columns={PLAYED_COLUMNS}>
            {state.status === "ready" ? (
              state.plays
                .slice(0, OVERVIEW_PLAYS)
                .map((play) => <PlayRow key={play.id} play={play} started="when" onDelete={ask} />)
            ) : (
              <GhostRows count={OVERVIEW_PLAYS} />
            )}
          </RowTable>
          {state.status === "ready" && state.plays.length === 0 && (
            <p className="m-0 border-t border-white/[0.07] py-3.5 text-pencil">{NOTHING_PLAYED}</p>
          )}
        </>
      )}
      {dialog}
    </div>
  );
}
