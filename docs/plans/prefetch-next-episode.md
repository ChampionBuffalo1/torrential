# Plan: fetch the next episode early

Status: built on `feat/prefetch-next-episode`, not yet tested on a real swarm. Line numbers are from `main` at 4cfe2b3. `plays.idle_after` ("Bandwidth when people drop off") is in the working tree, not yet committed.

Mockup: [torrential Up next](https://claude.ai/artifact/RK8x26uENjreTagVqEsqeC). It has five frames, each clickable, and its Tweaks switch the screen, the controls and the prefetch state.

## Decisions after review (2026-12-06)

These override the sections below where they differ.

- **No new engine call.** libtorrent's `set_piece_deadline` lifts a skipped piece to top priority, so `want_range` on the head and the last 2 MiB fetches only those pieces of a file that is not selected. `want_only`, `Job.head` and the pause on `Finished` are dropped.
- **Head size.** About 20 s of the episode by its runtime (× 1.5), at least 8 MiB: the least that starts at once. The rest comes as the episode plays. `HEAD_SECONDS` in `titles/prefetch.rs`.
- **A new download** is a normal play of the file in playing order (`Finish::Prefetch`), paused by `Command::Prefetched` once the head and tail are on disk. It overshoots by at most a second of download.
- **A download already here** (a pack, or an episode played for a bit before): its selection does not change. A file not selected gets only its head and tail. A selected file whose head and tail are on disk gets nothing and reads "Ready". One missing them is resumed and paused again once they are in.
- **A pack the screen is playing from** waits until the file on screen is all on disk before asking for the next file's head, so the episode on screen never shares its peers.
- **Slow sources.** The first-bytes clock runs only while the prefetch is not held to a trickle for the episode on screen. A source that sends nothing at full speed fails as usual.
- **A real play of the episode cancels its running prefetch** and finds what it got.
- **A prefetch does not count as played:** no `shelf.join`, no `watched_at`.
- **The server decides when the card shows.** The `POST /api/watched` reply carries `next: { video, state, rate } | null`, non-null from the share on (90% when prefetch is off). The browser needs no config.
- **The setting** lives on `titles::Timing.prefetch_at` as a percent.
- **Episodes panel** (new) for shows; torrent plays keep the file list.

## Goal

- One `config.yaml` setting, off by default, makes the engine start the next episode's download once the person has watched a set share of the current one (90% by default).
- When the episode ends and Up next plays it, the play finds the download already here and starts at once, with no search and no wait for peers.
- It works the same for the web player and for a TV, and it never takes bandwidth from the episode on screen.
- A prefetch fetches only the first minute of the next episode (and the few MiB at its end a player reads first), then stops. A person who never watches on costs tens of MB, not a whole episode.
- The player shows an Up next card from the same share on, with the episode's still and a Play next button that does what `N` does. See "The player".

## Non-goals

- No prefetch in incognito (those plays send `/api/played`, not `/api/watched`, and keep no place).
- No prefetch for films, for plays from a link or magnet, or for `torrential get` downloads to keep.
- No more than one episode ahead. No per-user setting, no web UI toggle.
- No prefetch past the head. The rest of the episode downloads only once someone plays it.
- No setting for the head's length: it is a constant (`HEAD = 60 s`).

## Feasible? Yes, and most of it exists

The pieces a prefetch needs are already there:

| Need | What exists |
|---|---|
| Know how far a person is into an episode | Every screen saves its place through `Watching::save` (`titles/watching.rs:66`): the web app via `POST /api/watched` every 5 s (`web/titles.rs:348-362`), a TV via `cast/mod.rs:782-795`, and a followed TV via `titles/follow.rs:177`. Each `Watched` carries `position` and `duration`. |
| Start a download for one episode, pick the best source, fall back | `attempt::run` (`titles/attempt.rs:113`) does the whole title play with no browser involved. `server.rs:195-210` already calls it with no web client. |
| A later play finds the prefetched download | `Titles::line` puts a download here whose `TitleLink` covers the episode first (`titles/mod.rs:128-160`, `holding` at `:212`), and `run` tries it before any search (`attempt.rs:147-155`). |
| Season packs | The same path: the held download covers the next episode, and `Owner::play` adds the new file to its selection (`owner.rs:1046-1056`). No second torrent. |
| Not starving the episode on screen | `Owner::prioritize` (`owner/streams.rs:300-335`) trickles every download no one streams while a film is under 60 s ahead of its player. A prefetch is such a download, so it yields with no new code. |
| Disk | A prefetch is a play in the plays folder, so `plays.max` and the eviction in `owner/plays.rs:76-92` apply as they do now. |

What is missing: a way to stop a download at a byte range (see "Only the first minute"), the trigger, the next-episode lookup on the engine side, a record of how the current episode was played (so the next one is ranked for the same screen), and the config key.

## Design

### Trigger on the engine, not in the browser

Recommended: the engine decides, at the point every screen already reports its place.

- It covers the web player, a TV, and a followed TV with one hook.
- The config stays on the engine. The trigger needs nothing new on the wire. Only the card's status line does (see "The player").
- The browser could do it instead (call a new route when `currentTime / duration` crosses the line), but then the share has to reach the web app, which has no route for config today, and casts would need a second copy.

### Flow

1. **A title play records how it played.** When `attempt::run` ends in `Outcome::Played` for an episode into `Destination::Plays` with a user and no incognito, it records a `Seed { player, plays, hidden }` keyed by `(user, video)` in a new in-memory `Prefetch` on `Titles`. Hook: next to `Command::Played` in `Walk::try_source` (`attempt.rs:347-360`).
2. **A save crosses the line.** After each successful `Watching::save` of an episode, the caller asks `ctx.titles.prefetch.crossed(ctx, user, &watched)`. It acts only when:
   - the setting is on, `duration` is known and `position / duration >= at`;
   - there is a seed for `(user, watched.video)`;
   - it has not already fired for `(user, watched.video)` (a seek back and forth fires once).
3. **Find the next episode.** A new pure function in `crates/core/src/watching.rs`, `following(details, episode, now) -> Option<Episode>`: the next aired episode in playing order, staying among specials for a special and among regular seasons otherwise. This mirrors `playingOrder` (`web/src/titles/words.ts:35-40`) and `neighbors` (`web/src/player/TitlePlayer.tsx:48-61`), so the prefetch fetches exactly what Up next plays. None at the end of what has aired: nothing to do.
4. **Run a quiet title play.** `tokio::spawn` a task that runs `attempt::run` with `PlayTitle { video: next, pin: None, replace: None, player, plays, to: Destination::Plays, hidden, user, head: Some(HEAD) }` from the seed and a reporter that drops every step. `head` is new and carries down to `PlayCommand`, so the owner fetches only the head (next section). It logs one line when it starts and one when it ends (`"prefetched S01E03 of …"` or why not).
   - It does not take `ctx.playing.open()`, so it never holds off an update's switch. It does nothing while the engine is updating or stopping.
   - At most one prefetch runs per user; a newer one aborts the older (`JoinHandle::abort`; dropping the future gives the source under test up, `attempt.rs:520-526`).
5. **Up next plays it.** The play itself needs no client change. The web app's Up next makes a normal title play for the next episode, which finds the linked download first and starts from the bytes already on disk.

### Only the first minute

Today a play no one streams downloads the whole file at normal priority. `want_range` and `fetch_ahead` (`engine/cpp/shim.cpp:609`, `:676`) put a range *first* but leave every other piece of the file wanted, so neither can stop at a range. A prefetch needs pieces outside its range not wanted at all.

**How many bytes is a minute.** The bitrate is not known before ffprobe has read the file, so the head is a share of the file by the episode's runtime:

```
head_bytes = clamp(size * HEAD * 1.5 / runtime, 16 MiB, size)
```

- `runtime` is `EpisodeInfo.runtime` (`core/src/title.rs:320`, from TMDB). None: 45 min.
- `× 1.5` covers a bitrate that runs higher at the start than on average, and the container's header at the front (an MP4 `moov` before `mdat`).
- The floor of 16 MiB covers a short or low-bitrate file where a share would be a handful of pieces.
- The file's end, `RUNTIME_BYTES` (2 MiB, `playback/media.rs:7`), comes too, as `downloads::fetch_end` already asks for every play.

**Why the tail.** A player reads a file's index before it plays a frame, and in many files the index is at the end. Most episode releases are Matroska (`.mkv`), whose seek index (Cues) is near the end, and an MP4 not built for streaming has its `moov` there too. Without the tail, the first minute would be on disk but Up next would still wait on peers for the index, which is most of the wait the prefetch is meant to remove. Every play already fetches the tail first for this reason, so the prefetch matches what a real play asks for, at a cost of 2 MiB.

| Source | Size / runtime | Head |
|---|---|---|
| 720p WEB | 700 MB / 44 min | 24 MB |
| 1080p WEB | 2.5 GB / 44 min | 85 MB |
| 2160p remux | 18 GB / 58 min | 465 MB |

**The engine op.** One new `EnginePort` call, beside `select`:

```rust
/// Wants only the pieces under these byte ranges of `file`: every other piece of the
/// download is not fetched. A later `select` wants whole files again.
fn want_only(&mut self, id: TorrentId, file: u32, ranges: &[(u64, u64)]) -> Result<(), Error>;
```

In the shim it builds a piece-priority vector of `dont_download`, sets `default_priority` for the pieces under each range, and calls `prioritize_pieces`. `set_file_priorities`, which `select` sends, overwrites piece priorities in libtorrent, so a real play's `select` lifts the cap with no new code. The fake engine (`fake/engine.rs`) records the ranges so tests can read them.

**The owner.** `PlayCommand` gains `head: Option<u64>` (bytes, worked out by the title play once it knows the file and size). In `Owner::play`, a new download with a head:

1. gets `want_only(file, [(0, head), (size - RUNTIME_BYTES, RUNTIME_BYTES)])` in place of a whole-file `select` once metadata is in;
2. keeps `head` on the `Job` in memory only, not in the record;
3. for a season pack already held, adds the same two ranges of the new file and does not select the whole file.

A play of the same download *without* a head (the person presses Up next) sends `select` as today, which wants the whole file, clears `job.head`, and resumes it if paused (`owner.rs:1095-1097` already resumes a paused play).

**When the head is in.** With only the head wanted, libtorrent reports the torrent finished. `EngineEvent::Finished` (`owner.rs:1515`) today moves a play to `Finishing`, which would mark it done. For a job with `head: Some(_)` it instead pauses the download (`Intent::Paused`), as the idle rule does. It keeps its peers' good marks and its place in the plays folder, and logs `"prefetched the first minute of S01E03 of …"`.

**After a restart** `head` is gone, but the download was paused when its head came in, so it stays paused and fetches nothing more. One that was still fetching its head comes back as a normal play and pauses after `plays.idle_after`. Rare, and it costs at most what the old plan cost.

### The player

The [mockup](https://claude.ai/artifact/RK8x26uENjreTagVqEsqeC) has five frames:

| Frame | Shows |
|---|---|
| [Main](https://claude.ai/artifact/RK8x26uENjreTagVqEsqeC#artboard-Main) | The card over the controls at 92% |
| [Quiet](https://claude.ai/artifact/RK8x26uENjreTagVqEsqeC#artboard-Quiet) | The card with the controls hidden, dropped to the corner |
| [Episodes](https://claude.ai/artifact/RK8x26uENjreTagVqEsqeC#artboard-Episodes) | The Episodes panel, with Play next on the next row |
| [Ended](https://claude.ai/artifact/RK8x26uENjreTagVqEsqeC#artboard-Ended) | The end screen: still, countdown and overview |
| [Fetching](https://claude.ai/artifact/RK8x26uENjreTagVqEsqeC#artboard-Fetching) | The card while the head is still coming |

It uses the app's own tokens (`paper`, `raised`, `ink`, `soft`, `pencil`, `action` from `web/src/index.css`), Inter, and the control bar's 40 px round buttons.

- **Up next card** (new, in `player/Chrome.tsx` beside `Ended`). It appears from the same share as the prefetch (`plays.prefetch_next`, or 90% when prefetch is off) until the end screen takes over. It shows the next episode's still (`artUrl(id, episode)`, as `titles/Episodes.tsx` does), `Up next · S1 E4`, its name, and one status line. **Play next**, a click on the still, the ⏭ button and `N` all call the same `next.go` from `neighbors` (`TitlePlayer.tsx:48`). × hides the card for this episode only.
- **Status line.** "Ready to play" (green dot) once the head is on disk; "Getting ready · 2.1 MB/s" while it comes; the aired date when prefetch is off or found no source. The web app needs to know this, so this part does touch the wire: the reply to `POST /api/watched` gains `next: { video, state: "fetching" | "ready" | "none", rate }` for the episode the engine prefetches. No new route and no polling: the app already posts every 5 s.
- **Episodes button.** A labelled **Episodes** button with a stacked-episodes icon and an `E` key chip, at the start of the right-hand group of the controls. It opens and closes the panel; its label and tooltip read "Episodes (E)". `E` is free in `keys.ts`. For a play that is not a show it keeps today's "Videos in this torrent" and list icon.
- **Episodes panel.** The row after the one playing gets the same Play next button with its `N` key. The header's season name is a `<select>` of the show's seasons (regular seasons, then Specials), opening on the season playing.
- **Across seasons.** After a season's last aired episode, Up next is the next season's first (`S2 E1`), as `following()` and `neighbors` agree. The card, the panel's Play next row (top of Season 2) and the prefetch all follow it. A new season usually means a new torrent: the prefetch then runs a normal title search for it and fetches its head. Nothing is prefetched across a season that has not aired. Out of scope: a list of every season in one scroll.
- **Long names.** The card is 340 px wide with a 128 × 72 still. Episode names clamp to 2 lines on the card and in the panel (`line-clamp-2`), 3 on the end screen, 1 in the "Starting …" overlay, all with `wrap-anywhere`. The full name stays in `title` and for screen readers; `S1 E4` sits on its own line so it is never cut.
- **End screen: an overhaul of `Ended`, not a new screen.** The end screen exists: `Ended` in `player/Chrome.tsx:269`, rendered from `Playback.tsx:612` for every play, title or torrent. The mockup's Ended frame is a restyle of that component, so do not add a second end screen beside it.
  - Keep what it does today: the `UP_NEXT_SECONDS` (10 s) countdown and its `animate-countdown` bar, Cancel stopping it, Play now / Cancel / Watch again / the way back, `autoFocus` on a TV, `aria-live` on the countdown, and "The end" when there is no next.
  - Widen its props instead of forking it: `next` goes from a name (`string | null`) to an optional `{ code, name, still, overview, status }`. `Playback.tsx` fills what it knows; a torrent play passes only a name, and the screen falls back to today's text layout with no still.
  - New in it: the still at 480 px with the countdown bar along its bottom edge (replacing the separate 48-unit bar), the code and name (3 lines at most), the overview, the shared status line, `N` on Play now, and "Still watching?" (no countdown) after 3 episodes in a row that played by themselves.
  - The Up next card and the end screen share the still, the status line and the Play next button, as small components in `Chrome.tsx`, so the two cannot drift.
- **Keys.** `keys.ts:43` says "Previous or next video in the torrent". For a title play it becomes "Previous or next episode". A new row under Window: `E` · "Episodes".

### Existing flows stay as they are

The feature must not change any play, download or cast that is not a prefetch. Each change is behind something only a prefetch sets:

| Change | Who reaches it |
|---|---|
| `want_only` (engine, port, fake) | New call. Nothing existing calls it; `select`, `want_range`, `fetch_ahead` are untouched. |
| Head selection in `Owner::play` | Only when `PlayCommand.head` is `Some`, which only `prefetch.rs` sets. Every other caller passes `None` and takes today's path. |
| Pause on `Finished` | Only for a job whose `head` is `Some`. A normal play still goes to `Finishing`. |
| Lifting the cap | No new code: a normal play's `select` wants whole files, as it does today. |
| `PlayTitle.head`, the seed hook in `attempt.rs`, `crossed()` after `save` | Do nothing unless `plays.prefetch_next` is set, which is off by default. |
| The Up next card and Episodes button | Web only. The card appears for a title play of an episode with a next aired one. Films and torrent plays keep today's player. |

The tests guard this: a normal play never calls `want_only`, a finished normal play still reaches `Finishing`, and the existing `tests/plays.rs`, `tests/cast.rs` and `tests/titles.rs` pass unchanged. A test in those files that needs an edit means the new path has leaked into normal plays.

### Why a full title play and not a bare `Command::Play`

`attempt::run` already ranks for the screen, tries sources in turn, waits for a file list, rejects files the screen cannot play, links the download to the title, and joins the user to it. Reusing it keeps the prefetch's choice identical to what the real play would pick. A bare owner command would duplicate all of that.

## Bandwidth when people drop off

The prefetch is bounded by design: only the head and the tail are wanted, the download pauses once they are in, and only a real play asks for the rest. Someone who stops at 90% costs one head (24–465 MB, see the table above). Two other paths can still fetch a whole episode for someone who has left. Neither is the prefetch, but the prefetch makes the first one faster.

1. **Up next plays by itself.** `Ended` counts down 10 s and plays. Someone asleep chains episodes, each a full play. Fix in this plan: after 3 episodes in a row that started by themselves with no key, click or seek, the end screen asks "Still watching?" with Play next and does not count down. Web only (`Chrome.tsx`, a counter in `TitlePlayer.tsx` reset by any input).
2. **A play keeps downloading after its viewer leaves.** `tend_plays` (`owner/plays.rs:361`) pauses a play only once no one has streamed it for `idle_after`. Until then it downloads in order at full speed, so on a fast line someone who closes the tab after 2 minutes still gets most of the episode.
   - **Done:** `idle_after` is now `plays.idle_after` in config.yaml (default `10m`, any nonzero wait such as `2m`), parsed in `config.rs` beside `plays.max`, passed through `plays_idle` in `daemon/mod.rs`, with a README row and a config test. The test hook still wins over it.
   - **Later, its own plan:** hold a play to a trickle once it is a set lead (say 10 min) ahead of its viewer, as `prioritize` does for downloads no one streams. It saves the most but changes every play, so it does not belong here.
   - **To check:** whether a browser tab paused on the video keeps its stream open. If it does, the play counts as streamed and `idle_after` never starts.

## Config

One key in the existing `plays` block, shaped like `plays.max` (a value, or a word that turns it off):

```yaml
plays:
  prefetch_next: 90%    # or off; default off
```

| Piece | Change |
|---|---|
| File struct `Plays` (`config.rs:303-308`, `deny_unknown_fields`) | add `prefetch_next: Option<Spanned<String>>` |
| `Config` (`config.rs:24-56`) | add `prefetch_next: Option<Share>`, a new newtype holding a fraction in `(0, 1)` |
| Parse next to `plays_max` (`config.rs:939-945`) | accept `off`, `50%`–`99%` (and `0.5`–`0.99`?), refuse others with the line number, as the other keys do |
| Engine setup (`daemon/mod.rs:398`) | pass it into `Titles` (beside `Timing`) |
| README "Every key" table (`README.md:198`) | one row: `plays.prefetch_next` · `90%` · "Starts downloading a show's next episode once this much of the current one has played. `off` waits until the next episode is played. Default: `off`." |
| `torrential doctor` | optional line saying it is on |

If the setting should rather be two keys (`plays.prefetch: true` and `plays.prefetch_at: 90%`), only the parse changes; the rest of the plan is the same. One key is recommended: it cannot be half set.

## Files touched

| File | Change |
|---|---|
| `crates/core/src/watching.rs` | `following()` and its unit tests |
| `crates/engine/cpp/shim.{h,cpp}`, `src/bridge.rs`, `src/session.rs` | `want_only`, and an engine test that pieces outside the ranges are never requested |
| `crates/daemon/src/daemon/engine_port.rs`, `libtorrent.rs`, `fake/engine.rs` | `want_only` on the port |
| `crates/daemon/src/daemon/owner.rs` | `PlayCommand.head`, `Job.head`, the head selection in `play`, the pause on `Finished` |
| `web/src/player/Chrome.tsx`, `Controls.tsx`, `TitlePlayer.tsx`, `keys.ts`, `wire.ts` | the Up next card, the end screen with "Still watching?", the Episodes button and `E`, the Episodes row, the `next` field |
| `crates/daemon/src/config.rs` | the key, parse, tests; `plays.idle_after` (done) |
| `crates/daemon/src/daemon/titles/prefetch.rs` (new) | `Prefetch`: seeds, fired set, the running task, `crossed()` |
| `crates/daemon/src/daemon/titles/mod.rs` | `pub mod prefetch`, field on `Titles`, constructor |
| `crates/daemon/src/daemon/titles/attempt.rs` | record the seed on `Played` |
| `crates/daemon/src/daemon/web/titles.rs`, `cast/mod.rs`, `titles/follow.rs` | call `crossed()` after `save` |
| `crates/daemon/src/daemon/mod.rs` | thread the setting through |
| `README.md` | the row; `plays.idle_after` (done) |
| `crates/daemon/src/daemon/tests/titles.rs` | the end-to-end tests below |

Rough size: 450–600 lines with tests, about half of it the head cap and the card. No schema migration. One wire change: `next` on the `POST /api/watched` reply.

## Tests (left to CI)

With the fake engine and search already in `tests/titles.rs`:

- A save of S01E02 at 89% starts nothing; at 90% the fake search sees a query for S01E03 and a download linked to S01E03 appears.
- A second save past 90% does not start a second prefetch.
- Setting off: nothing starts at any share.
- A season pack: the prefetch adds E03's file to the same download and makes no new one.
- The last aired episode of S01 prefetches S02E01, with a search of its own when the S01 pack does not cover it.
- The last aired episode: nothing starts.
- A play of S01E03 after the prefetch tries the held download first and runs no search.
- The prefetch asks the fake engine for `want_only` with the head and the last 2 MiB of E03's file, and never for `select` of the whole file.
- When the fake engine reports E03's prefetch finished, the play is paused, not done.
- A play of E03 after the head is in sends `select` of the whole file and resumes the download.
- `head_bytes`: the floor for a 300 MB file, the share for a 2.5 GB one, 45 min when the runtime is unknown.
- Engine: on a real swarm, a download with `want_only` of its first 4 MiB finishes with no piece past them written.
- An incognito play, or one with no user, records no seed.
- Config: `off`, `90%`, and a refused `150%` with its line number.
- A normal play (no head) never calls `want_only`, and when the fake engine reports it finished it reaches `Finishing` as today.
- Web: `N`, Play next, a click on the still and the ⏭ button all go to the next episode; × hides the card until the next episode; `E` opens and closes the Episodes panel.
- Web: after 3 episodes in a row that played by themselves, the end screen shows "Still watching?" and does not count down; any key or click resets the count.

## Costs and risks

- **Disk.** Each prefetch is a play in the plays folder but holds only its head, tens to a few hundred MB. On a small `plays.max` it can still push out an older play sooner. The eviction never removes the play being streamed or the one watched last, so the episode on screen is safe.
- **Idle pause.** The head usually comes in well inside the 4.5 min that remain at 90%, and the download pauses itself then. `plays.idle_after` (config.yaml, default `10m`) only matters for a head that cannot finish, which it pauses as before.
- **The minute after the head.** Up next starts from the head on disk, and the rest of the file starts downloading only then. On a slow swarm, playback can reach the end of the head before the next pieces arrive. 60 s at stream priority is a long lead (the trickle rule frees other downloads at `FREE_OVER`), so this should be rare. Raise `HEAD` if it is not.
- **Bandwidth.** It runs a search and asks peers while the current episode plays. The trickle rule keeps it behind the episode on screen whenever that one is under 60 s ahead; near the end it is usually wholly on disk, so the prefetch gets the line.
- **Failed sources.** A prefetch that passes over dead sources marks them failed for 6 h (`FAILED_FOR`, `titles/mod.rs:31`), so the real play skips them too. This helps more than it hurts.
- **Wasted work.** A person who stops at 90% and never watches on leaves one paused head, tens of MB, that the plays folder evicts in its turn.
- **Seeding.** A paused head uploads nothing. Peers that wanted those pieces from us lose a source, which is no worse than not having had them.
- **Seeds are in memory.** After an engine restart, an episode resumed from Continue gets a fresh seed from its own title play, so nothing is lost in practice.

## To check while building

- That libtorrent never requests a `dont_download` piece that `set_piece_deadline` touched before. `want_range` sets deadlines on the head and the tail. If a deadline lifts a skipped piece, the prefetch must not call `fetch_end` / `want_range`, and should rely on `want_only` alone.
- That `Owner::play` for a download in `Finishing` or done does not skip the `select`. A prefetch's head never reaches `Finishing` under this plan, but a head that covers the whole file (a short special) does, and a normal play must still find it whole.
- That the file-progress numbers the Downloads page shows for a head-only play read as "paused", not "done". `file_progress` counts only wanted pieces, so a finished head might show 100%.
- That a streamed season pack with a new file selected fetches that file's start and end (`downloads::fetch_end`) promptly while the reader is still on the previous file.
- That `Owner::pressed_play` on the prefetch (which sets `watched_at`) does not change which play the eviction protects in a way that matters. If it does, add a `Finish::Prefetch` that skips `watched_now` until a real play presses it.
