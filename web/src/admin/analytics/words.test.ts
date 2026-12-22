import { expect, test } from "bun:test";
import {
  ACTIONS,
  actionFailed,
  alertDetail,
  alertTitle,
  allPlaysShown,
  bufferingMark,
  changeWord,
  chartAria,
  COLUMNS,
  dayHeading,
  downloadLeft,
  downloadingDetail,
  downloadingNow,
  FAILED_WHY,
  hoursTime,
  INCOGNITO,
  lastSeen,
  liveLine,
  loadFailed,
  liveSummary,
  mostSpaceUser,
  NOTHING_UNUSUAL,
  notPlayedDetail,
  PAUSED_MARK,
  playTime,
  playsFolder,
  playsSummary,
  playWords,
  rangeLast,
  resetPasswordAction,
  resetPasswordTitle,
  RESET_PASSWORD_BODY,
  screensSignedIn,
  screensSummary,
  SEE_LESS_SERVER,
  SEE_MORE_LIVE,
  SEE_MORE_PLAYED,
  SEE_MORE_SCREENS,
  SEE_MORE_SERVER,
  SERVER_LABELS,
  signOutLabel,
  signOutTitle,
  signOutWords,
  startedWhen,
  stateMark,
  stateTab,
  storageSize,
  storageUsed,
  streams,
  streamText,
  TABLES,
  THIS_BROWSER,
  timeOfDay,
  TITLES,
  watchedLine,
  watchedToday,
  watchingHeading,
  WATCH_TIME_OFF,
  waitingDetail,
  waitingJob,
  waitingNow,
  wrongPasswords,
  handoverNote,
  LOADING_PLAYS,
  NOTHING_PLAYED,
  NOTHING_WATCHED,
  NO_ONE_SIGNED_IN,
  NO_PLAYS_MATCH,
  NO_SCREENS_MATCH,
  NO_STREAMS_MATCH,
} from "./words";

const at = (hour: number, minute: number, day = 21): number => {
  return Math.floor(new Date(2026, 11, day, hour, minute, 0).getTime() / 1000);
};
const NOW = at(21, 20);
const GIB = 2 ** 30;

test("headings and totals match the design's wording", () => {
  expect(watchingHeading(0)).toBe("No one is watching");
  expect(watchingHeading(1)).toBe("1 person is watching");
  expect(watchingHeading(23)).toBe("23 people are watching");
  expect(liveLine(0, 0)).toBe("All playing smoothly");
  expect(liveLine(1, 1)).toBe("1 buffering · 1 more paused");
  expect(liveLine(0, 1)).toBe("1 paused");
  expect(liveLine(2, 0)).toBe("2 buffering");
  expect(screensSignedIn(27)).toBe("27 screens signed in");
  expect(screensSignedIn(1)).toBe("1 screen signed in");
  expect(hoursTime(9.4)).toBe("9 h 24 m");
  expect(hoursTime(143.6)).toBe("143 h 36 m");
  expect(hoursTime(38)).toBe("38 h");
  expect(hoursTime(0.55)).toBe("33 m");
  expect(watchedToday(9.4)).toBe("9 h 24 m watched today");
  expect(screensSummary(27, 26, 28)).toBe("27 screens, 26 of 28 people");
  expect(screensSummary(1, 1, 2)).toBe("1 screen, 1 of 2 people");
  expect(liveSummary(24, 1, 1)).toBe("24 streams · 1 buffering · 1 more paused");
  expect(streams(1)).toBe("1 stream");
  expect(wrongPasswords(11)).toBe("11 wrong passwords");
  expect(wrongPasswords(1)).toBe("1 wrong password");
});

test("a stream's watched line, buffering mark and pause mark", () => {
  expect(playTime(46 * 60)).toBe("46 min");
  expect(playTime(1 * 3600 + 42 * 60)).toBe("1 h 42 m");
  expect(playTime(3 * 3600)).toBe("3 h");
  expect(watchedLine(19 * 60, 46 * 60)).toBe("19 min of 46 min");
  expect(watchedLine(12 * 60, 1 * 3600 + 42 * 60)).toBe("12 min of 1 h 42 m");
  expect(watchedLine(24 * 60, null)).toBe("24 min in");
  expect(bufferingMark(NOW - 40, NOW)).toBe("Buffering 40 s");
  expect(bufferingMark(NOW - 100, NOW)).toBe("Buffering 1 min 40 s");
  expect(stateMark("buffering", NOW - 40, NOW)).toBe("Buffering 40 s");
  expect(stateMark("paused", NOW - 1440, NOW)).toBe(PAUSED_MARK);
  expect(stateMark("playing", NOW - 10, NOW)).toBeNull();
});

test("a wrong-password row says when, where and whether they got in", () => {
  const alert = { first: at(3, 2), last: at(3, 47), from: "198.51.100.23", several: false, got_in: false };
  expect(alertTitle(11, "Theo")).toBe("11 wrong passwords for Theo");
  expect(`${alertTitle(11, "Theo")} ${alertDetail(alert)}`).toBe(
    "11 wrong passwords for Theo 3:02 to 3:47 am from 198.51.100.23, none worked",
  );
  expect(alertDetail({ ...alert, got_in: true })).toBe("3:02 to 3:47 am from 198.51.100.23, then signed in from there");
  expect(alertDetail({ ...alert, several: true })).toBe("3:02 to 3:47 am from several addresses, none worked");
  expect(alertDetail({ ...alert, from: null })).toBe("3:02 to 3:47 am, none worked");
  expect(resetPasswordAction("Theo")).toBe("Reset Theo’s password");
  expect(resetPasswordTitle("Theo")).toBe("Reset Theo’s password?");
  expect(NOTHING_UNUSUAL).toBe("Nothing unusual about who is signed in");
});

test("a play's row says how it ended, with the reason or its buffering", () => {
  expect(FAILED_WHY).toEqual({
    no_source: "No source was found",
    no_peers: "No source had enough peers",
    disk_full: "The disk was full",
    network: "The server was offline",
    other: "It could not be played",
  });
  const failed = {
    watched: 0,
    position: 0,
    duration: null,
    stalls: 0,
    end: { how: "failed", why: "no_peers" },
  } as const;
  expect(playWords(failed)).toEqual({
    title: "Never started",
    detail: "No source had enough peers",
    tone: "error",
  });
  const film = 2 * 3600 + 46 * 60;
  expect(playWords({ watched: 3 * 60, position: 3 * 60, duration: film, stalls: 4, end: { how: "stopped" } })).toEqual({
    title: "Stopped at 3 min",
    detail: "of 2 h 46 m, buffered 4 times",
    tone: "warn",
  });
  expect(
    playWords({ watched: 4 * 60, position: 4 * 60, duration: 49 * 60, stalls: 0, end: { how: "stopped" } }),
  ).toEqual({
    title: "Stopped at 4 min",
    detail: "of 49 min, played smoothly",
    tone: "warn",
  });
  expect(
    playWords({ watched: 51 * 60, position: 51 * 60, duration: 58 * 60, stalls: 0, end: { how: "stopped" } }),
  ).toEqual({
    title: "51 min",
    detail: "of 58 min",
    tone: "ink",
  });
  expect(
    playWords({ watched: 21 * 60, position: 21 * 60, duration: 21 * 60, stalls: 0, end: { how: "finished" } }),
  ).toEqual({
    title: "21 min",
    detail: "Finished",
    tone: "ink",
  });
  expect(
    playWords({ watched: 24 * 60, position: 24 * 60, duration: null, stalls: 0, end: { how: "stopped" } }),
  ).toEqual({
    title: "Stopped at 24 min",
    detail: "played smoothly",
    tone: "warn",
  });
});

test("a resumed play is judged by where it stopped, not by how long it was watched", () => {
  const resumed = {
    watched: 10 * 60,
    position: 100 * 60,
    duration: 2 * 3600,
    stalls: 0,
    end: { how: "stopped" },
  } as const;
  expect(playWords(resumed)).toEqual({ title: "10 min", detail: "of 2 h", tone: "ink" });
  expect(playWords({ ...resumed, position: 40 * 60 })).toEqual({
    title: "Stopped at 40 min",
    detail: "of 2 h, played smoothly",
    tone: "warn",
  });
});

test("started times and day headings are relative to now", () => {
  expect(timeOfDay(at(14, 14))).toBe("2:14 pm");
  expect(startedWhen(at(14, 14), NOW)).toBe("2:14 pm");
  expect(startedWhen(at(22, 14, 20), NOW)).toBe("Yesterday, 10:14 pm");
  expect(startedWhen(at(19, 5, 19), NOW)).toBe("Sat, 7:05 pm");
  const november = Math.floor(new Date(2026, 10, 23, 22, 14, 0).getTime() / 1000);
  expect(startedWhen(november, NOW)).toBe("Nov 23, 10:14 pm");
  expect(dayHeading(at(14, 14), NOW)).toBe("Today");
  expect(dayHeading(at(22, 14, 20), NOW)).toBe("Yesterday");
  expect(dayHeading(at(19, 5, 19), NOW)).toBe("Saturday, Dec 19");
  expect(playsSummary(148, 12)).toBe("148 plays · 12 people");
  expect(playsSummary(1, 1)).toBe("1 play · 1 person");
  expect(allPlaysShown(148)).toBe("All 148 plays shown");
  expect(allPlaysShown(1)).toBe("All 1 play shown");
  expect(LOADING_PLAYS).toBe("Loading plays");
  expect(NOTHING_PLAYED).toBe("Nothing was played");
  expect(NO_PLAYS_MATCH).toBe("No plays match");
  expect(NO_STREAMS_MATCH).toBe("No streams match");
  expect(NO_SCREENS_MATCH).toBe("No screens match");
});

test("a signed-in screen's button and dialog say its person and browser", () => {
  expect(THIS_BROWSER).toBe("This one");
  expect(signOutLabel("Noor", "Safari on iPad")).toBe("Sign out Noor on Safari on iPad");
  expect(signOutLabel("Noor", null)).toBe("Sign out Noor on an unknown browser");
  expect(signOutTitle("Noor", "Safari on iPad")).toBe("Sign out Noor on Safari on iPad?");
  expect(signOutWords("Noor", "Safari on iPad", true)).toBe(
    "This is the browser you are using, so you sign in again after.",
  );
  expect(signOutWords("Noor", "Safari on iPad", false)).toBe(
    "Noor signs in again to use Safari on iPad. Their other sessions stay open.",
  );
  expect(NO_ONE_SIGNED_IN).toBe("No one is signed in");
});

test("a live stream's words use placeholders for an incognito stream", () => {
  const watching = {
    id: "live-1",
    person: "Ava",
    what: { title: "tt32140872", name: "Star City", detail: "S1E2 · A Bear on a Chain" },
    state: "playing" as const,
    since: NOW,
    position: 19 * 60,
    duration: 46 * 60,
    screen: "Chrome on macOS",
  };
  expect(streamText(watching)).toEqual({
    person: "Ava",
    title: "Star City",
    detail: "S1E2 · A Bear on a Chain",
    screen: "Chrome on macOS",
  });
  expect(streamText({ ...watching, person: null, what: null, screen: null })).toEqual({
    person: INCOGNITO.someone,
    title: INCOGNITO.title,
    detail: INCOGNITO.detail,
    screen: INCOGNITO.screen,
  });
  expect(INCOGNITO).toEqual({
    someone: "Someone",
    title: "Private session",
    detail: "title hidden",
    screen: "Incognito",
  });
});

test("last seen reads as now, minutes ago, then the time of day", () => {
  expect(lastSeen(NOW - 30, NOW)).toBe("now");
  expect(lastSeen(NOW - 12 * 60, NOW)).toBe("12 min ago");
  expect(lastSeen(NOW - 2 * 3600, NOW)).toBe("7:20 pm");
  expect(lastSeen(at(14, 14, 20), NOW)).toBe("Yesterday, 2:14 pm");
});

test("a failed section names what failed before the engine's own words", () => {
  expect(loadFailed("alerts", "the engine was offline")).toBe("Could not load alerts: the engine was offline");
  expect(actionFailed("sign out", "that session already ended")).toBe("Could not sign out: that session already ended");
});

test("state tabs carry their counts", () => {
  expect(stateTab("all", 24)).toBe("All 24");
  expect(stateTab("buffering", 1)).toBe("Buffering 1");
  expect(stateTab("paused", 1)).toBe("Paused 1");
});

test("watching's change sentence and chart label", () => {
  expect(rangeLast("24h")).toBe("In the last 24 hours");
  expect(rangeLast("7d")).toBe("In the last 7 days");
  expect(rangeLast("30d")).toBe("In the last 30 days");
  expect(rangeLast("90d")).toBe("In the last 90 days");
  expect(changeWord(12, "30d")).toBe("up 12% on the 30 days before");
  expect(changeWord(7, "7d")).toBe("up 7% on the 7 days before");
  expect(changeWord(8, "24h")).toBe("up 8% on the 24 hours before");
  expect(changeWord(-4, "90d")).toBe("down 4% on the 90 days before");
  expect(changeWord(0, "30d")).toBe("no change on the 30 days before");
  expect(changeWord(null, "30d")).toBe("nothing to compare with");
  expect(chartAria(143.6, 12, "30d")).toBe("Hours watched. 143 h 36 m in all, up 12% on the 30 days before.");
  expect(WATCH_TIME_OFF).toBe("Watch time is off");
  expect(NOTHING_WATCHED).toBe("Nothing was watched in this range");
});

test("server summary and detail phrases carry their sizes and rates", () => {
  const used = Math.round(412.6 * GIB);
  const max = 1024 * GIB;
  const MIB = 2 ** 20;
  expect(storageSize(used)).toBe("412.6 GiB");
  expect(storageSize(max)).toBe("1 TiB");
  expect(storageSize(Math.round(86.4 * GIB))).toBe("86.4 GiB");
  expect(
    storageUsed(used, max)
      .map((part) => part.text)
      .join(""),
  ).toBe("412.6 GiB of 1 TiB used");
  expect(
    downloadingNow(2, 7 * MIB)
      .map((part) => part.text)
      .join(""),
  ).toBe("2 downloading at 7.0 MiB/s");
  expect(
    waitingNow(2)
      .map((part) => part.text)
      .join(""),
  ).toBe("2 waiting");
  expect(playsFolder(used, max)).toBe("412.6 GiB of 1 TiB");
  expect(mostSpaceUser("Ava", Math.round(146.2 * GIB))).toBe("Ava uses the most, 146.2 GiB");
  expect(downloadingDetail(2, 7 * MIB)).toBe("2 at 7.0 MiB/s");
  expect(downloadLeft("Pressure", 6 * 60)).toBe("Pressure, 6 min left");
  expect(waitingDetail(2)).toBe("2 downloads");
  expect(waitingJob("Severance S2", "finding peers")).toBe("Severance S2, finding peers");
  expect(notPlayedDetail(Math.round(86.4 * GIB), 7)).toBe("86.4 GiB in 7 downloads");
});

test("fixed labels and reset dialog wording", () => {
  expect(TITLES.analytics).toBe("Analytics");
  expect(TITLES.needsALook).toBe("Needs a look");
  expect(TITLES.playingNow).toBe("Playing now");
  expect(TITLES.watching).toBe("Watching");
  expect(TITLES.mostWatched).toBe("Most watched");
  expect(TITLES.whatWasPlayed).toBe("What was played");
  expect(TITLES.signedIn).toBe("Signed in");
  expect(TITLES.server).toBe("Server");
  expect(COLUMNS.person).toBe("Person");
  expect(COLUMNS.title).toBe("Title");
  expect(COLUMNS.progress).toBe("Progress");
  expect(COLUMNS.watched).toBe("Watched");
  expect(COLUMNS.screen).toBe("Screen");
  expect(COLUMNS.started).toBe("Started");
  expect(TABLES.allStreams).toBe("All streams playing now");
  expect(ACTIONS.tryAgain).toBe("Try again");
  expect(SEE_MORE_LIVE).toBe("See more, everyone playing now");
  expect(SEE_MORE_PLAYED).toBe("See more, everything that was played");
  expect(SEE_MORE_SCREENS).toBe("See more, every signed in screen");
  expect(SEE_MORE_SERVER).toBe("See more, server");
  expect(SEE_LESS_SERVER).toBe("See less, server");
  expect(SERVER_LABELS.seeDownloads).toBe("See downloads");
  expect(RESET_PASSWORD_BODY).toBe(
    "They are signed out everywhere, and sign in again with a temporary password you hand them.",
  );
  expect(handoverNote("Theo")).toBe(
    "Give Theo this password. It is shown only now, and they choose their own when they sign in.",
  );
});
