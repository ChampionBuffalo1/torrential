<h1 align="center">torrential</h1>

<p align="center">Find films and shows, and watch them on your computer, phone, or TV while they download.</p>

<p align="center">
  <img src="docs/home.webp" alt="The web app's home page on a Mac, with two titles to continue watching and four saved titles" width="560">
  <img src="docs/home-phone.webp" alt="The same home page on a phone" width="226">
</p>

## Install

On macOS and Linux:

```sh
curl -fsSL https://raw.githubusercontent.com/nexxeln/torrential/main/install.sh | sh
```

On Windows, in PowerShell:

```powershell
irm https://raw.githubusercontent.com/nexxeln/torrential/main/install.ps1 | iex
```

The script puts one file at `~/.local/bin/torrential`, or `%LOCALAPPDATA%\Programs\torrential` on Windows. torrential runs on macOS 14 or later on Apple silicon, on 64-bit Linux, and on 64-bit Windows 10 or later.

The engine starts at login and keeps running, so your phone and TV can always reach it. It resumes downloads after a restart and installs updates when nothing is playing. To stop it starting at login, run `torrential engine uninstall`.

<details>
<summary>Build from source</summary>

You need Rust, and Nix with flakes turned on.

```sh
git clone --recursive https://github.com/nexxeln/torrential
cd torrential
nix develop -c cargo install --path crates/torrential
```

</details>

## Run it on a server

On a Linux server, NAS, or seedbox, install with `--server`:

```sh
curl -fsSL https://raw.githubusercontent.com/nexxeln/torrential/main/install.sh | sh -s -- --server
```

The engine then starts when the machine boots, with no one logged in, and listens on the network. Make your own account, the admin, with `torrential users add <name> --admin`, then sign in from any browser. Anyone without an account gets only the sign-in page. `torrential server uninstall` turns this off.

Or run it in Docker, for amd64 and arm64. It needs the host's network to find TVs, and it keeps settings, state and downloads in `/data`. Make the admin account once it runs:

```sh
mkdir -p ~/torrential
docker run -d --name torrential --network host --restart unless-stopped \
  --user "$(id -u):$(id -g)" -v ~/torrential:/data ghcr.io/nexxeln/torrential
docker exec -it torrential torrential users add <name> --admin
```

Templates for [Unraid](docker/unraid/torrential.xml) and [TrueNAS](docker/truenas/torrential.yaml) set the same up. Its config file is `/data/config/config.yaml`.

To upgrade, pull the new image and recreate the container on the same `/data`. As it starts, the engine copies its database to `/data/state/state.v<N>.bak`, then migrates it in one step, which leaves the database as it was if it fails. To roll back, stop the container, replace `/data/state/state.db` with that copy, delete `state.db-wal` and `state.db-shm` if they are there, and run the older image.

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

Search by name. Each film or show is one card, not a list of torrents. Press Play. torrential picks the torrent that suits your language and the screen you watch on, and moves to the next one if it does not start. While you watch, the film gets the bandwidth before other downloads.

What you play goes to a folder that only torrential uses, capped at 20 GiB. When it fills, torrential deletes the plays you watched longest ago, but never the film you watched last or a title you saved. Removing a download in the web app deletes its files. `torrential rm --delete` moves them to the Trash instead, or the Recycle Bin on Windows.

torrential converts MKV files and surround sound for the browser with [ffmpeg](https://ffmpeg.org), and fetches ffmpeg the first time a file needs it.

## Sign in on a phone or a TV

Everyone signs in with an account of their own. The first time you open the web app on the computer that runs torrential, it shows **Set up torrential** and asks you to make the admin account. On a server with no browser, or in Docker, make it with `torrential users add <name> --admin` instead.

The admin adds everyone else with **Add person** on the admin page, `/admin`, and gives each of them a username and a temporary password. They sign in with those, then choose their own password.

On a phone or a TV, open your computer's address in the browser, such as `http://mac-mini.local:47919`, and sign in. **Keep me signed in on this device** is ticked, so a TV asks only once. The web app works with a touch screen and with a TV remote. Anyone without an account sees the sign-in page and nothing else.

## Admins and viewers

Each account is an admin or a viewer. A viewer can search, play, play on a TV, play a magnet link without keeping it, and use incognito. An admin can also download to keep, pause and remove downloads, see the storage, and manage people. Each person's Continue watching and saved titles are their own, and not even the admin sees them.

The admin page also shows how many hours each person watched. The engine counts this watch time itself, and it never leaves the machine. The `telemetry` settings turn it off or change how long it is kept.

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

```sh
torrential tv                    # list the TVs on the home network
torrential tv play tt0063350     # play a film on the TV
torrential tv seek 1:02:30       # or pause, resume, volume, and stop
```

## In your terminal

Run `torrential` to open the terminal UI on what you were watching and the titles you saved. Press `/` to find a film or a show, and `d` to see your downloads.

Playback is in the web app only, and `torrential play` says so and stops. Watch with `torrential web`, or on a TV with `torrential tv play`.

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

Search, titles and Play then use those trackers too, also when the engine runs on a server. Jackett's address works the same way, and so does any Torznab feed. The key is kept in `config.yaml`, which only you can read.

## With your agent

```sh
torrential skill install
```

The skill teaches Claude Code, Codex, Gemini CLI, Cursor, and other agents to use torrential. Then ask in plain words, such as "play Night of the Living Dead on the TV" or "download Big Buck Bunny".

## Settings

`torrential setup` shows the screen and language torrential found on your computer and lets you change them. Set everything else in one YAML file:

| System | Where the file is |
|---|---|
| Linux and macOS | `~/.config/torrential/config.yaml` (or `config.yml`, but not both) |
| Windows | `%LOCALAPPDATA%\torrential\config\config.yaml` |

Every key is optional, so leave out what you don't want to change. An unknown key or a bad value stops the engine with the line number and what it expected. Restart the engine after you edit the file.

### What the file looks like

This example sets every key. Most files need only a few of them.

```yaml
downloads:
  dir: ~/Downloads/torrents

plays:
  max: 50GiB

preferences:
  screen: tv-4k
  playback: hevc-hdr
  max_size: 8GB

player: mpv

updates: notify

sources:
  disabled: [nyaa, apibay]
  live_checks: 5
  archive_org: last
  torznab:
    - name: prowlarr
      url: http://localhost:9696/1/api
      api_key_env: PROWLARR_KEY

catalog:
  online: true
  endpoint: https://v3-cinemeta.strem.io/

subtitles:
  online: true

ffmpeg:
  fetch: true

torrent:
  interface: wg0
  port: 25418
  file_list_wait: 20s
  first_bytes_wait: 30s
  play_wait: 3m
  tries: 6

server: true
public_address: https://tv.example.com
trusted_proxies: [172.17.0.1, 10.0.0.0/8]

prowlarr:
  api_key_env: PROWLARR_SYNC_KEY

branding:
  name: Cinema
  favicon: ~/icon.png
  icon: ~/logo.svg
  background: ~/wall.jpg

turnstile:
  appearance: interaction-only

telemetry:
  watch_time: true
  keep: 90 days
  incognito: hours
```

### Every key

#### Downloads and storage

| Name | Example | Description |
|---|---|---|
| `downloads.dir` | `~/Downloads/torrents` | Where `torrential download` saves finished files. Default: a `torrential` folder in Downloads. |
| `plays.max` | `50GiB` | How much space plays may take up. When it's full, the plays watched longest ago are removed first. `none` keeps every play. Default: `20GiB`. |

#### What gets picked and played

| Name | Example | Description |
|---|---|---|
| `preferences.screen` | `tv-4k` | The resolution search aims for: `phone` (720p), `laptop` (1080p), `tv` (1080p) or `tv-4k` (2160p). Default: this machine's largest display. |
| `preferences.playback` | `hevc-hdr` | The video formats your player handles: `hevc-hdr`, `hevc` or `h264`. Use `h264` for a player that can't play HEVC. Default: HEVC, plus HDR if the display supports it. |
| `preferences.max_size` | `8GB` | Leaves out sources larger than this. Default: `none`, no limit. |
| `player` | `mpv` | The player `torrential play` opens: `iina`, `mpv`, `vlc`, or an absolute path to a program, which gets the video's URL as its last argument. Default: the first one installed. |
| `ffmpeg.fetch` | `false` | `false` stops the engine from downloading ffmpeg when none is installed and a file needs converting. Default: `true`. |

#### Where results come from

| Name | Example | Description |
|---|---|---|
| `sources.disabled` | `[nyaa, apibay]` | Sources that are never searched. Built-in names: `archive.org`, `knaben`, `apibay`, `nyaa`. A Torznab indexer's or a Prowlarr tracker's name works too. Default: none. |
| `sources.live_checks` | `5` | How many top results get their seed count checked live, with their trackers and the DHT. `0` ranks by the indexers' counts alone. Default: `5`. |
| `sources.archive_org` | `last` | Where archive.org's uploads of a film that isn't in the public domain rank: `on` (alongside the torrents), `last` (after every other source) or `off`. Default: `last`. |
| `sources.torznab[].name` | `prowlarr` | The indexer's name in results, in `torrential indexers`, and in `sources.disabled`. An indexer named like a built-in source, such as `knaben`, replaces that source. |
| `sources.torznab[].url` | `http://localhost:9696/1/api` | The indexer's Torznab address, from Prowlarr, Jackett or any Torznab feed. `torrential indexers add` fills this in. |
| `sources.torznab[].api_key` | `0123abcd…` | The indexer's API key, stored in this file. |
| `sources.torznab[].api_key_env` | `PROWLARR_KEY` | The name of an environment variable that holds the API key, to keep the key out of this file. Use either this or `api_key`, not both. |

#### Film and show details

| Name | Example | Description |
|---|---|---|
| `catalog.online` | `false` | `false` keeps title lookups and their pictures off the network. Titles already looked up are still shown. Default: `true`. |
| `catalog.endpoint` | `https://v3-cinemeta.strem.io/` | Where film and series details are fetched from: Cinemeta, or a mirror that answers the same way. Default: `https://v3-cinemeta.strem.io/`. |
| `subtitles.online` | `false` | `false` stops the web player from looking for subtitles online. Default: `true`. |

Search results come from Cinemeta and IMDb. A title's details, such as its seasons and episodes, come from `catalog.endpoint`. The engine keeps them for 30 days for a film and 1 day for a series, then fetches them again.

#### Network and torrents

| Name | Example | Description |
|---|---|---|
| `torrent.interface` | `wg0` | Linux and macOS only. Peers, trackers and the DHT use only this network interface, such as a VPN's, and wait while it's down. The web app and casting still use every network. Default: every interface. |
| `torrent.port` | `25418` | The port peers connect to, from 1 to 65535, such as one your VPN forwards. If it's taken, the engine doesn't fall back to another one. Default: picked automatically. |
| `torrent.file_list_wait` | `45s` | How long a play waits for a source's file list. Default: `20s`. |
| `torrent.first_bytes_wait` | `1m` | How long a play waits for a source's first video bytes once it starts downloading. Default: `30s`. |
| `torrent.play_wait` | `5m` | How long a play goes on trying sources before it gives up. Default: `3m`. |
| `torrent.tries` | `8` | How many sources a play tries, best first, before it gives up: 1 to 12. Default: `6`. |

#### Server and remote access

| Name | Example | Description |
|---|---|---|
| `server` | `true` | `true` makes the engine listen on the network even before any account exists. `install.sh --server` sets this. Default: `false`. |
| `public_address` | `https://tv.example.com` | The `http://` or `https://` address, with no path, that people use to reach the server, such as a domain behind Caddy or a tailnet name with a port. |
| `trusted_proxies` | `[172.17.0.1, 10.0.0.0/8]` | IP addresses or CIDR ranges of reverse proxies whose `X-Forwarded-For` header is trusted. Loopback is always trusted. Default: none. |
| `prowlarr.api_key_env` | `PROWLARR_SYNC_KEY` | Turns on Prowlarr's sync: Prowlarr adds torrential as a Radarr app at `/prowlarr/radarr` and a Sonarr app at `/prowlarr/sonarr`, and pushes its trackers to it. Names an environment variable that holds the key Prowlarr sends, at least 16 characters (make one with `openssl rand -hex 16`). The key itself can't be written in this file. Default: off. |
| `turnstile.appearance` | `interaction-only` | When the sign-in page shows the Turnstile box: `always`, `execute` (only while it checks) or `interaction-only` (only when Cloudflare asks for a click). Default: `always`. |
| `updates` | `notify` | `auto` installs new versions and switches to them when nothing is playing. `notify` only tells you a new version is out. `off` never checks. Default: `auto`. |

#### Look of the web app

| Name | Example | Description |
|---|---|---|
| `branding.name` | `Cinema` | The name in the header and the browser tab. Default: `torrential`. |
| `branding.favicon` | `~/icon.png` | The browser tab's icon: a URL, an absolute path, or a path starting with `~/`. A path is a file on the engine's machine. Default: the torrential icon. |
| `branding.icon` | `~/logo.svg` | The icon beside the name in the header, given the same way as `branding.favicon`. Default: the torrential icon. |
| `branding.background` | `~/wall.jpg` | A darkened picture behind the sign-in page, with the form on a card over it, given the same way as `branding.favicon`. Default: none. |

#### Watch time

| Name | Example | Description |
|---|---|---|
| `telemetry.watch_time` | `false` | Records hourly watch time for the admin page. It never leaves this machine. `false` records nothing. Default: `true`. |
| `telemetry.keep` | `90 days` | How long hourly watch time is kept, or `forever`. Default: `400 days`. |
| `telemetry.incognito` | `none` | `hours` counts incognito watching without the title. `none` doesn't count it at all. Default: `hours`. |

### Fixing common problems

| Problem | What to change |
|---|---|
| Torrents should go only through the VPN | Set `torrent.interface` to the VPN's interface, and `torrent.port` to the port it forwards. |
| A source is slow or gives bad results | Add it to `sources.disabled`. |
| A tracker you need isn't built in | Add it in Prowlarr or Jackett, then run `torrential indexers add`, which writes a `sources.torznab` entry. Or set `prowlarr.api_key_env` and let Prowlarr push its trackers. |
| Plays give up too early, or take too long to give up | Change `torrent.tries`, `torrent.play_wait` and `torrent.first_bytes_wait`. |
| Picks are too large for your connection or disk | Set `preferences.max_size`, or lower `preferences.screen`. |
| A TV or player can't play the video | Set `preferences.playback: h264`. |
| Plays fill the disk | Lower `plays.max`. |
| Plays give up on slow sources too soon | Raise `torrent.file_list_wait`. |
| A series is missing new episodes | Point `catalog.endpoint` at a Cinemeta mirror you trust and restart. The public Cinemeta addresses are behind Cloudflare, which can keep a copy for up to 14 days. Changing one public address for another, such as `https://cinemeta-live.strem.io/`, can still return the same old copy. |
| The machine has no internet, or you don't want lookups | Set `catalog.online: false` and `subtitles.online: false`. |

## It never seeds

torrential never uploads a piece, and a download stops as soon as it finishes. It puts lawful sources such as archive.org first among equal matches. Download only what you have the right to.

## License

MIT. See [LICENSE](LICENSE).
