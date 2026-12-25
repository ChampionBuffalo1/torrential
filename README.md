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
```

### Every key

[OPTIONS.md](OPTIONS.md) lists every key with an example, what it does and its default.

## It never seeds

torrential never uploads a piece, and a download stops as soon as it finishes. It puts lawful sources such as archive.org first among equal matches. Download only what you have the right to.

## License

MIT. See [LICENSE](LICENSE).
