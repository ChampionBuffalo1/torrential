# Options

Every key `config.yaml` takes. All are optional. The [README](README.md#settings) says where the file is and shows a sample. Restart the engine after you edit it.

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
| `torrent.freeze_wait` | `90s` | How long a video may freeze before the web player looks for another source. Freezes less than three minutes apart add up. A download that fails is replaced at once. Default: `1m`. |
| `torrent.tries` | `8` | How many sources a play tries, best first, before it gives up: 1 to 12. Default: `6`. |
| `seeding.enabled` | `true` | Uploads pieces to peers, while downloading and after a download finishes. Off by default, and then no piece is ever uploaded. |
| `seeding.ratio` | `2` | Stops seeding once uploaded bytes reach this many times the downloaded bytes over the download's life, never counting less than the files you selected. With `seeding.time`, stops at the first. With neither, seeds until paused or removed. Default: none. |
| `seeding.time` | `90m` | Stops seeding after this long. Counts only while really seeding, also with no peers, and not while paused, waiting or with the engine off. A bare number is seconds, so write `90m`. Default: none. |
| `seeding.upload_limit` | `500KB/s` | One total for all uploads, while downloading and seeding. `KB/s` is bytes and `Mbps` is bits, so `500kb/s` is kilobits, or `62.5 KB/s`. At least `50KB/s`, or `none`. Default: `500KB/s`. |
| `seeding.upload_limit_watching` | `250KB/s` | One total for all seeds while someone is watching, split equally between them. `seeding.upload_limit` still caps the total. At least `50KB/s`, or `none` for no slowdown. Leave room for streams to people outside the home. Default: half of `seeding.upload_limit`, but at least `50KB/s`; `250KB/s` when `seeding.upload_limit` is `none`. |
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

## Seeding

Seeding is off unless you turn it on:

```yaml
seeding:
  enabled: true
  ratio: 2
  time: 90m
  upload_limit: 500KB/s
  upload_limit_watching: 250KB/s
```

With `seeding.enabled` off, torrential never uploads a piece, and a download stops as soon as it finishes. With it on, it uploads while downloading too, and keeps seeding after a download finishes.

At most 5 downloads seed at once; the others wait. While someone is watching, seeds together get `seeding.upload_limit_watching`, split equally between them. Leave room for streams to people outside the home, because they share your uplink with the seeds.

Keep `seeding.upload_limit` under about 70% of your uplink; on a 3 Mbps uplink that is `2Mbps`. Under `150KB/s`, downloads may slow. A low limit makes a ratio slow to reach: uploading 16 GB at 500 KB/s takes about 9 hours, so set `seeding.time` as well.

Peers can see your address and that you share the file. With a VPN, set `torrent.interface`. An open `torrent.port` helps others reach you.

A change needs an engine restart. Downloads that finished before seeding was turned on don't seed. The files must stay where they are: a moved file ends seeding for that download, and so does unplugging its drive while it seeds. If its folder is missing when the engine starts, it waits for the folder. On Windows, pause first to move or delete the files. `torrential pause <id>` and `torrential resume <id>` work on a seeding download, which still reads as done.
