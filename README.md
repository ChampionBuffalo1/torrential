<h1 align="center">torrential</h1>

<p align="center">Find films and shows, and watch them on your computer, phone, or TV while they download.</p>

<p align="center">
  <img src="docs/home.webp" alt="The web app's home page on a computer, with Continue watching, Saved, and the Discover section" width="560">
  <img src="docs/home-phone.webp" alt="The same home page on a phone" width="226">
</p>

## Install

On macOS and Linux:

```sh
curl -fsSL https://raw.githubusercontent.com/ChampionBuffalo1/torrential/main/install.sh | sh
```

On Windows, in PowerShell:

```powershell
irm https://raw.githubusercontent.com/ChampionBuffalo1/torrential/main/install.ps1 | iex
```

The script puts one file at `~/.local/bin/torrential`, or `%LOCALAPPDATA%\Programs\torrential` on Windows. torrential runs on macOS 14 or later on Apple silicon, on 64-bit Linux, and on 64-bit Windows 10 or later.

The engine starts at login and keeps running, so your phone and TV can always reach it. It resumes downloads after a restart and installs updates when nothing is playing. Run `torrential update` to install one by hand. To stop it starting at login, run `torrential engine uninstall`.

<details>
<summary>Build from source</summary>

You need Rust, and Nix with flakes turned on.

```sh
git clone --recursive https://github.com/ChampionBuffalo1/torrential
cd torrential
nix develop -c cargo install --path crates/torrential
```

</details>

## Run it on a server

On a Linux server, NAS, or seedbox, install with `--server`:

```sh
curl -fsSL https://raw.githubusercontent.com/ChampionBuffalo1/torrential/main/install.sh | sh -s -- --server
```

The engine then starts when the machine boots, with no one logged in, and listens on the network. Make your own account, the admin, with `torrential users add <name> --admin`, then sign in from any browser. Anyone without an account gets only the sign-in page. `torrential server uninstall` turns this off.

Or run it in Docker, for amd64 and arm64. Host networking lets torrential find TVs; if this server has no TVs on its LAN, set `cast.enabled: false` instead and Docker can use another network mode. Settings, state and downloads stay in `/data`. Make the admin account once it runs:

```sh
mkdir -p ~/torrential
docker run -d --name torrential --network host --restart unless-stopped \
  --user "$(id -u):$(id -g)" -v ~/torrential:/data ghcr.io/championbuffalo1/torrential
docker exec -it torrential torrential users add <name> --admin
```

Templates for [Unraid](docker/unraid/torrential.xml) and [TrueNAS](docker/truenas/torrential.yaml) set the same up. Its config file is `/data/config/config.yaml`.

To upgrade, pull the new image and recreate the container on the same `/data`. As it starts, the engine copies its database to `/data/state/state.v<N>.bak`, then migrates it in one step, which leaves the database as it was if it fails. To roll back, run the older image. If it says the database is from a newer torrential, stop the container, replace `/data/state/state.db` with that copy, delete `state.db-wal` and `state.db-shm` if they are there, and start it again.

To watch away from home, install [Tailscale](https://tailscale.com) on the server and on your devices. They then reach it at the server's tailnet name, which works from any network with no port opened. With a domain of your own, put [Caddy](https://caddyserver.com) in front, which gets the HTTPS certificate, and set `public_address` in the config file to that address:

```
tv.example.com {
	reverse_proxy 127.0.0.1:47919
}
```

Open to the internet, the sign-in page can also have [Cloudflare Turnstile](https://developers.cloudflare.com/turnstile/) check that each sign-in comes from a person. Add a widget for your domain in Cloudflare, then set both of its keys, `TORRENTIAL_TURNSTILE_SITE_KEY` and `TORRENTIAL_TURNSTILE_SECRET_KEY`, where you run `torrential server install`, which passes them to the service, or add them to `docker run` with `-e TORRENTIAL_TURNSTILE_SITE_KEY=… -e TORRENTIAL_TURNSTILE_SECRET_KEY=…`. Sign-ins on the server itself skip the check. The page shows the Turnstile box above Sign in; `turnstile.appearance` in [Settings](#settings) changes that. `torrential doctor` says whether it is on. The service file then holds the secret key.

## Watch on your computer

```sh
torrential web
```

Search for a film or show and press Play. A title page has its synopsis, cast, episodes by season, Sources, Save and Play on TV. torrential picks a source for your screen in the language the title was made in, moves to the next if it does not start, and gives the playing title bandwidth first. To change the source while you watch, on this screen or on a TV, choose Switch source: the new one goes on from the same place. Plays go in a folder capped at 20 GiB, with the oldest removed first; removing a download deletes its files (`torrential rm --delete` moves them to the Trash instead).

When an episode nears its end, Up next plays the next one; `E` lists the episodes and `S` skips recaps, intros and credits. Set `plays.prefetch_next` to fetch the next episode's start early. Subtitles come from the torrent, the video, or OpenSubtitles, and Audio in the settings switches tracks while keeping your place. `?` lists every player shortcut. torrential converts MKV and surround sound with ffmpeg when needed.

The magnet button (`L`) turns on link mode for magnet links, infohashes and `.torrent` URLs. The glasses button turns on incognito: Continue watching and history are hidden, no titles are remembered, and its downloads are deleted when you turn it off. Title and episode links show preview cards in chat apps when `public_address` is set.

## Explore and discover

<p align="center">
  <img src="docs/explore.webp" alt="The Explore page on a computer, with genre tiles, filters, and a grid of popular films and shows" width="560">
</p>

The compass icon in the header opens Explore. Filter and sort films and shows, and more titles load as you scroll. Explore works with a touch screen and a TV remote.

Home's Discover section rotates its rails between Trending, Top rated, New and genres every 12 hours. See more opens Explore with the same filters. `catalog.online: false` hides Explore and the discovery rails, while torrent search still works.

## Sign in on a phone or a TV

Everyone signs in with an account of their own. The first time you open the web app on the computer that runs torrential, it shows **Set up torrential** and asks you to make the admin account. On a server with no browser, or in Docker, make the admin from the terminal as shown under [Run it on a server](#run-it-on-a-server).

The admin adds everyone else with **Add person** on the People page, `/admin/people`, and gives each of them a username and a temporary password. They sign in with those, then choose their own password. Anyone can change their own password, clear their watch history, or sign out from the account menu.

On a phone or a TV, open the computer's address in the browser and sign in. **Keep me signed in on this device** is ticked, so a TV asks only once. The web app works with a touch screen and with a TV remote. Anyone without an account sees the sign-in page and nothing else.

## Admins and viewers

Each account is an admin or a viewer. A viewer can search, play, play on a TV, play a magnet link without keeping it, and use incognito. An admin can also download to keep, pause and remove downloads, see the storage, and manage people. Each person's Continue watching and saved titles are their own, and no one else's Home shows them. The admin's Analytics page does list which titles each person played recently, how far they got, and how each play ended.

The admin page, `/admin`, is Analytics. It shows who is watching now, what needs a look such as wrong passwords, hours watched over the last 24 hours, 7, 30 or 90 days, what was played, who is signed in, and the server's storage and downloads. Playing now, What was played and Signed in each open in full, with search and filters; the admin can dismiss an alert, reset a password, and sign out one session. People is in the account menu.

The engine counts watch time itself, and it never leaves the machine. The `telemetry` settings turn it off, change how long it is kept, or set whether incognito hours count.

The same accounts are in the terminal, on the machine that runs torrential:

```sh
torrential users                  # list the accounts, when each was last seen, and their open sessions
torrential users add bo           # add a viewer, or an admin with --admin
torrential users passwd bo        # set a temporary password and sign bo out everywhere
torrential users remove bo        # remove an account, but never the last admin
```

## Play on TV

<p align="center">
  <img src="docs/play-on-tv.webp" alt="Night of the Living Dead on a phone, with the Play on TV list showing an LG TV and a Samsung TV" width="280">
</p>

LG, Samsung, Sony, and most other smart TVs play over DLNA. On a title page, on your computer or a phone, choose **Play on TV** and pick the TV. The phone then works as the remote. torrential sends the TV only copies in a format it plays.

To turn off TV discovery, casting, and AirPlay controls, set `cast.enabled: false` in `config.yaml`. This does not change the TV-browser layout or `preferences.screen: tv`; see [Settings](#settings).

```sh
torrential tv                    # list the TVs on the home network
torrential tv play tt0063350     # play a film on the TV
torrential tv seek 1:02:30       # or pause, resume, volume, and stop
```

## In your terminal

Run `torrential` to open the terminal UI on what you were watching and the titles you saved. Press `/` to find a film or a show, `d` to see your downloads, and `P` to play in the player set by `player` in the config file.

The `torrential play` command itself does not open a player; it points to the web app and stops. Watch with `torrential web`, in the terminal UI, or on a TV with `torrential tv play`.

Or run the commands yourself:

```sh
torrential titles night of the living dead   # find a film or a show
torrential get tt0063350                     # download it to keep
torrential get tt1748166 s01e02              # or one episode

torrential search big buck bunny            # or search every torrent
torrential get 9b5212 --files '*.mp4'        # and download only the files you want
torrential status                            # list your downloads
```

`torrential --help` lists the rest. Every command takes `--json`.

## Private and local trackers

To search a tracker torrential lacks, such as a private one or one in your language, run [Prowlarr](https://prowlarr.com) or [Jackett](https://github.com/Jackett/Jackett), add the tracker there, then give torrential its address and API key:

```sh
torrential indexers add http://localhost:9696 --key <api key>   # adds every tracker you set up in Prowlarr
torrential indexers                                             # whether each answers, and what it carries
```

Search, titles and Play then use those trackers too, also when the engine runs on a server. Jackett's address works the same way, and so does any Torznab feed. The indexer's API key is kept in `config.yaml`, which only you can read. Prowlarr can also push its trackers: set `prowlarr.api_key_env` to a variable holding a key of at least 16 characters, then add torrential in Prowlarr's Apps as a Radarr app at `http://<host>:47919/prowlarr/radarr` and a Sonarr app at `http://<host>:47919/prowlarr/sonarr` with that key.

## With your agent

```sh
torrential skill install
```

The skill teaches Claude Code, Codex, Gemini CLI, Cursor, and other agents to use torrential. Then ask in plain words, such as "play Night of the Living Dead on the TV" or "download Big Buck Bunny".

## Metrics

The engine serves Prometheus metrics on an internal listener at `http://127.0.0.1:47920/metrics`, apart from the web app and with no sign-in. Set `metrics.listen` to another loopback or private address, `0.0.0.0` or `::` for all interfaces, or `off` to turn it off.

## Settings

`torrential setup` shows the screen torrential found on your computer and lets you change the screen, size limit, playback formats, language and updates. Films and shows play in the language they were made in, which Wikidata is asked for by the title's IMDb ID. To always get another one when a source has it, run `torrential setup --language hindi`. Set everything else in one YAML file:

| System | Where the file is |
|---|---|
| Linux and macOS | `~/.config/torrential/config.yaml` (or `config.yml`, but not both) |
| Windows | `%LOCALAPPDATA%\torrential\config\config.yaml` |

Every key is optional, so leave out what you don't want to change. An unknown key or a bad value stops the engine with the line number and what it expected. Restart the engine after you edit the file.

### What the file looks like

A file sets only the keys it changes. This sample shows several optional settings; omit any you don't need:

```yaml
downloads:
  dir: ~/Downloads/torrents
plays:
  max: 50GiB
preferences:
  screen: tv-4k
torrent:
  interface: wg0
updates: notify
cast:
  enabled: false
# seeding:
#   enabled: true
#   ratio: 2
#   time: 90m
#   upload_limit: 500KB/s
```

### Every key

| Name | Example | Description |
|---|---|---|
| `downloads.dir` | `~/Downloads/torrents` | Where `torrential get` saves finished files. Default: a `torrential` folder in Downloads. |
| `plays.max` | `50GiB` | How much space plays may take up. When it's full, the plays watched longest ago are removed first. `none` keeps every play. Default: `20GiB`. |
| `plays.prefetch_next` | `90%` | Starts downloading a show's next episode once this much of the current one has played, from `1%` to `99%`. Only its first seconds and its end come, so the next episode starts at once; the rest downloads as it plays. `off` waits until the next episode is played, apart from a season pack you already hold. Default: `off`. |
| `plays.up_next_before` | `90s` | How long before an episode ends the Up next card shows, or from the credits when they start earlier. Default: `60s`. |
| `plays.idle_after` | `2m` | How long a play keeps downloading after no one is streaming it. It pauses then, and resumes when someone plays it again. Default: `10m`. |
| `preferences.screen` | `tv-4k` | The highest quality that plays by default: `phone` (720p), `laptop` (1080p), `tv` (1080p) or `tv-4k` (2160p). A smaller screen gets less, and picking a source in More sources overrides it. Default: this machine's largest display. |
| `preferences.playback` | `hevc-hdr` | The video formats your player handles: `hevc-hdr`, `hevc` or `h264`. Use `h264` for a player that can't play HEVC. Default: HEVC, plus HDR if the display supports it. |
| `preferences.max_size` | `8GB` | Leaves out sources larger than this. Default: `none`, no limit. |
| `player` | `mpv` | The player the terminal UI plays in: `iina`, `mpv`, `vlc`, or an absolute path to a program, which gets the video's URL as its last argument. Default: the first one installed. |
| `ffmpeg.fetch` | `false` | `false` stops the engine from downloading ffmpeg when none is installed and a file needs converting. Default: `true`. |
| `sources.disabled` | `[nyaa, apibay]` | Sources that are never searched. Built-in names: `archive.org`, `knaben`, `apibay`, `nyaa`. A Torznab indexer's or a Prowlarr tracker's name works too. Default: none. |
| `sources.live_checks` | `5` | How many top results get their seed count checked live, with their trackers and the DHT. `0` ranks by the indexers' counts alone. Default: `5`. |
| `sources.archive_org` | `last` | Where archive.org's uploads of a film that isn't in the public domain rank: `on` (alongside the torrents), `last` (after every other source) or `off`. A public-domain licence is only believed for films up to 1989. Default: `last`. |
| `sources.torznab[].name` | `prowlarr` | The indexer's name in results, in `torrential indexers`, and in `sources.disabled`. An indexer named like a built-in source, such as `knaben`, replaces that source. |
| `sources.torznab[].url` | `http://localhost:9696/1/api` | The indexer's Torznab address, from Prowlarr, Jackett or any Torznab feed. `torrential indexers add` fills this in. |
| `sources.torznab[].api_key` | `0123abcd…` | The indexer's API key, stored in this file. |
| `sources.torznab[].api_key_env` | `PROWLARR_KEY` | The name of an environment variable that holds the API key, to keep the key out of this file. Use either this or `api_key`, not both. |
| `sources.torznab[].privacy` | `private` | Whether the indexer is a `public` or `private` tracker, or `unknown`. Prowlarr sync fills this in from Prowlarr. Default: `unknown`. |
| `catalog.online` | `false` | `false` keeps title lookups and their pictures off the network, and hides Explore and the discovery rails. Titles already looked up are still shown. Default: `true`. |
| `catalog.endpoint` | `https://v3-cinemeta.strem.io/` | Where film and series details are fetched from: Cinemeta, or a mirror that answers the same way. Default: `https://v3-cinemeta.strem.io/`. |
| `subtitles.online` | `false` | `false` stops the web player from looking for subtitles online. Default: `true`. |
| `segments` | `none` | Where the web player gets the times of recaps, intros and credits: `introdb`, or `none` to ask nothing, which turns skipping off. Default: `introdb`. |
| `torrent.interface` | `wg0` | Linux and macOS only. Peers, trackers and the DHT use only this network interface, such as a VPN's, and wait while it's down. The web app and casting still use every network. Default: every interface. |
| `torrent.port` | `25418` | The port peers connect to, from 1 to 65535, such as one your VPN forwards. If it's taken, the engine doesn't fall back to another one. Default: picked automatically. |
| `torrent.file_list_wait` | `45s` | How long a play waits for a source's file list. Default: `20s`. |
| `torrent.first_bytes_wait` | `1m` | How long a play waits for a source's first video bytes once it starts downloading. Default: `30s`. |
| `torrent.play_wait` | `5m` | How long a play goes on trying sources before it gives up. Default: `1m`. |
| `torrent.second_source_wait` | `20s` | How long a play waits for a source before it starts a second one beside it. It is halved when the season's last episode had to play in another quality, and it is also how long such an episode looks for the picked quality. Default: `15s`. |
| `torrent.picked_quality_wait` | `45s` | How long a play looks for the quality someone picked before it plays another. Default: `30s`. |
| `torrent.tries` | `8` | How many sources a play tries, best first, before it gives up: 1 to 12. Default: `6`. |
| `seeding.enabled` | `true` | Uploads pieces to peers, while downloading and after a download finishes. Off by default, and then no piece is ever uploaded. |
| `seeding.ratio` | `2` | Stops seeding once uploaded bytes reach this many times the downloaded bytes over the download's life, never counting less than the files you selected. With `seeding.time`, stops at the first. With neither, seeds until paused or removed. Default: none. |
| `seeding.time` | `90m` | Stops seeding after this long. Counts only while really seeding, also with no peers, and not while paused, waiting or with the engine off. A bare number is seconds, so write `90m`. Default: none. |
| `seeding.upload_limit` | `500KB/s` | One total for all uploads, while downloading and seeding. `KB/s` is bytes and `Mbps` is bits, so `500kb/s` is kilobits, or `62.5 KB/s`. At least `50KB/s`, or `none`. Default: `500KB/s`. |
| `server` | `true` | `true` makes the engine listen on the network even before any account exists. `install.sh --server` sets this. Default: `false`. |
| `cast.enabled` | `false` | Turns off TV discovery and every TV-casting flow, including `torrential tv`. Local playback and ffmpeg still work. It does not change `preferences.screen` or the TV-browser layout. Default: `true`. |
| `public_address` | `https://tv.example.com` | The `http://` or `https://` address, with no path, that people use to reach the server, such as a domain behind Caddy or a tailnet name with a port. Takes a list, such as `[https://tv.example.com, https://watch.example.org]`, for more than one; links name the first. |
| `trusted_proxies` | `[172.17.0.1, 10.0.0.0/8]` | IP addresses or CIDR ranges of reverse proxies whose `X-Forwarded-For` header is trusted. Loopback is always trusted. Default: none. |
| `prowlarr.api_key_env` | `PROWLARR_SYNC_KEY` | Turns on Prowlarr's sync: Prowlarr adds torrential as a Radarr app at `/prowlarr/radarr` and a Sonarr app at `/prowlarr/sonarr`, and pushes its trackers to it. Names an environment variable that holds the key Prowlarr sends, at least 16 characters (make one with `openssl rand -hex 16`). The key itself can't be written in this file. Default: off. |
| `turnstile.appearance` | `interaction-only` | When the sign-in page shows the Turnstile box: `always`, `execute` (only while it checks) or `interaction-only` (only when Cloudflare asks for a click). Default: `always`. |
| `metrics.listen` | `127.0.0.1:47920` | Where the internal Prometheus endpoint listens for `GET /metrics`: a local or private address, `0.0.0.0`/`::`, or `off`. Literal public IP addresses are refused. Default: `127.0.0.1:47920`. |
| `updates` | `notify` | `auto` installs new versions and switches to them when nothing is playing. `notify` only tells you a new version is out. `off` never checks. Default: `auto`. |
| `branding.name` | `Cinema` | The name in the header and the browser tab. Default: `torrential`. |
| `branding.favicon` | `~/icon.png` | The browser tab's icon: a URL, an absolute path, or a path starting with `~/`. A path is a file on the engine's machine. Default: the torrential icon. |
| `branding.icon` | `~/logo.svg` | The icon beside the name in the header, given the same way as `branding.favicon`. Default: the torrential icon. |
| `branding.background` | `~/wall.jpg` | A darkened picture behind the sign-in page, with the form on a card over it, given the same way as `branding.favicon`. Default: none. |
| `telemetry.watch_time` | `false` | Records hourly watch time for the admin page. It never leaves this machine. `false` records nothing. Default: `true`. |
| `telemetry.keep` | `90 days` | How long hourly watch time is kept, or `forever`. Default: `400 days`. |
| `telemetry.incognito` | `none` | `hours` counts incognito watching without the title. `none` doesn't count it at all. Default: `hours`. |

## It doesn't seed unless you ask

With `seeding.enabled` off, torrential never uploads a piece, and a download stops as soon as it finishes. With it on, it uploads while downloading too, and keeps seeding after a download finishes.

At most 5 downloads seed at once; the others wait. While someone is watching, seeds together drop to 64 KiB/s.

Keep `seeding.upload_limit` under about 70% of your uplink; on a 3 Mbps uplink that is `2Mbps`. Under `150KB/s`, downloads may slow. A low limit makes a ratio slow to reach: uploading 16 GB at 500 KB/s takes about 9 hours, so set `seeding.time` as well.

Peers can see your address and that you share the file. With a VPN, set `torrent.interface`. An open `torrent.port` helps others reach you.

A change needs an engine restart. Downloads that finished before seeding was turned on don't seed. The files must stay where they are: a moved file ends seeding for that download, and so does unplugging its drive while it seeds. If its folder is missing when the engine starts, it waits for the folder. On Windows, pause first to move or delete the files. `torrential pause <id>` and `torrential resume <id>` work on a seeding download, which still reads as done.

torrential puts lawful sources such as archive.org first among equal matches. Download only what you have the right to.

## License

MIT. See [LICENSE](LICENSE).
