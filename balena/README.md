# balena kiosk

balenaOS browser kiosk for a Raspberry Pi Zero 2 W with a Pimoroni HyperPixel 2.1 Round
(480x480 DPI display plus FT5x06 capacitive touch).

- **Fleet:** any balena fleet of device type `raspberrypi0-2w-64` (tested on balenaOS 9.3.3+rev1)
- **Display:** stock `vc4-kms-v3d` + a fixed HyperPixel overlay (see below)
- **Touch:** the userspace driver in the repo root ([`../src`](../src)), which publishes a uinput
  touchscreen
- **Browser:** [Cog](https://github.com/Igalia/cog) (WPE WebKit) on its DRM backend: no
  compositor or X, and libinput for touch

## Layout

| Path | What |
|---|---|
| `docker-compose.yml` | One privileged `browser` service, built from `browser/Dockerfile` with `balena/` as the context. It is one container on purpose: each extra container costs a containerd shim (~16 MB) on the 512 MB Pi |
| `touch/` | Where `build.sh` (or CI) stages the static touch binary for the image |
| `browser/` | Debian trixie `cog` + Mesa + `kmod`, plus the data server built in a Rust stage; the entrypoint mounts devtmpfs, loads `uinput`, starts the touch daemon and the data server (restarting either if it dies), runs udevd, waits for the touch device, then runs cog |
| `browser/www/index.html` | Default page: the swipeable dashboard (`browser/src/index.ts`). Pages Home, Travel, Garage, Weather and House, plus Warnings while any source has an issue. Each page mounts tiles from `browser/src/tiles/`. The 153 bus tile (`tiles/bus.ts`) falls back to the next stop while Ellington St is closed; its stops are set in `DIRECTIONS` |
| `browser/src/tiles/tube.ts` | Tube status tile: line status for nearby lines and optional next departures (TfL API). Mounts into `hero`, `pair` or `cap` zones |
| `browser/www/tube.html` | Preview of the tube tile in all three zones (`src/tube-preview.ts`) |
| `browser/src/tiles/weather.ts` | Weather tile (Open-Meteo, no key): `cap` strip on the bus page, `hero` on `weather.html` |
| `browser/www/weather.html` | Weather page: the tile's tall `hero` (now, 5 hourly cells, rain note) (`src/weather.ts`) |
| `data/` | Local data server (Rust, `kiosk-data`): polls APIs the page can't call itself (secrets, logins, the LAN) and serves JSON on `http://127.0.0.1:8081/<provider>`. One module per provider in `data/src/` |
| `browser/www/touch-test.html` | Touch test: round dial and touch-point visualiser |
| `browser/src/tiles/chargers.ts` | EV charger tile: free/total chargers at chosen sites, from OEVM's published open data. Mounts into `hero`, `pair` or `cap` zones |
| `browser/www/chargers.html` | Preview of the charger tile in all three zones, with mock data (`src/chargers-preview.ts`) |
| `browser/src/` | All page and tile code, in strict TypeScript (see below). Compiles to `browser/www/` |
| `build.sh` | Cross-compiles the touch daemon (static aarch64-musl) from the repo root into `touch/` |
| `overlay/` | `vc4-kms-dpi-hyperpixel2r-ordered` overlay source plus compiled `.dtbo`, the upstream source it derives from, and `build.sh` (dtc in a container) |
| `boot/` | `config.txt` and `cmdline.txt` baked into the image |
| `splash/` | Boot splash PNG, its generator, and the script CI uses to set it on the fleet (see [`splash/README.md`](splash/README.md)) |
| `make-image.sh` | Builds a complete flashable image |

## Page code: strict TypeScript

Every script the kiosk runs is TypeScript in `browser/src/`, checked with `strict`
plus `noUncheckedIndexedAccess`, `exactOptionalPropertyTypes` and friends
(`browser/tsconfig.json`). The browser image compiles it in a Node build stage and
ships only plain `.js`, so the Pi Zero never runs a compiler or bundler. Generated
`.js` is git-ignored, and CI (`browser/check-sources.sh`) fails on committed `.js`
or inline `<script>` blocks.

- Pages load as `file://` in Cog with classic `<script src>` tags, so each `.ts` file
  is a script, not a module: no `import`/`export`. Wrap the body in an IIFE so names
  stay local. `src/x.ts` becomes `www/x.js`; `src/tiles/x.ts` becomes `www/tiles/x.js`.
- Shared types are global, in `src/types/`: the tile contract (`KioskTile`,
  `KioskTileContext`, `KioskZone`), `KioskConfig` (`window.KIOSK_CONFIG`), the
  `kiosk:value` event (`KioskValueMap`), and the TfL response shapes.
- Config values are `string | undefined`; read them as `config["KIOSK_FOO"]`.
- Format measurements with `window.KioskUnits.of(ctx.config)` (src/units.ts), never by hand: data sources give °C and km, and `KIOSK_UNITS` picks what the screen shows.

```sh
cd balena/browser
npm ci
npm run build       # typecheck and write www/**/*.js, then open www/*.html locally
npm run watch       # rebuild on save
npm run lint:css    # Stylelint + Prettier check on www/**/*.css
npm run fix:css     # fix property order and formatting
```

## Source health (warnings)

`src/health.ts` sets `window.KioskHealth`, which merges the data sidecar's `/health`
(see the sidecar section) with sources the page fetches itself, and fires a window
`kiosk:health` event whenever the merged report changes (types in `src/types/health.d.ts`).
Load `health.js` after `config.js` and before any tile.

A tile that calls an API itself reports through a source:

```ts
const health = window.KioskHealth?.source({ source: "tfl", label: "TfL", staleAfterMs: 5 * 60_000 });
health?.ok();                       // after each successful update
health?.failed("HTTP 503");         // after each failed one; no secrets in the reason
health?.issues([{ code: "budget_low", severity: "soon", title: "82% of monthly API budget" }]);
```

Every source gets the common checks: two failed updates in a row, data older than
`staleAfterMs`, nothing since the page loaded. `issues()` adds the source's own (pass `[]`
to clear). Severities: `soon` (degraded) and `needs_you` (broken until someone acts). A
`fix` of `{ kind: "cli", service }` shows as `kiosk-creds login <service>`.

`www/warnings.html` lists every issue, worst first; tap a row for when it started, the last
good data, the next retry, and the fix. The `warnings` tile (`src/tiles/warnings.ts`) is the
small summary that links there: a chip in the `caption` zone (hidden while all is well) or a
cell in the `pair` zone.

## Page styles: linted CSS files

All styling is plain `.css` under `browser/www/`, linked from each page with
`<link rel="stylesheet">`. No `<style>` blocks, `style=""` attributes or stylesheets
built in TypeScript (`check-sources.sh` rejects them); setting one computed value
such as `el.style.left` from code is fine.

- `www/css/tokens.css`: design tokens (colours, type sizes, cell style, zone sizes).
  It is the only file allowed hex colours; everything else uses `var(--name)`.
- `www/css/screen.css`: the 480x480 round-screen base and `#face`.
- `www/tiles/<name>.css`: a tile's styles, next to its compiled `tiles/<name>.js`,
  scoped under `.<name>-tile` with `.z-hero`, `.z-pair` and `.z-cap` per zone.
- `www/<page>.css`: page-only styles, next to `<page>.html`.

Pages link, in order: `css/tokens.css`, `css/screen.css`, each mounted tile's CSS,
then the page's own. Stylelint (`stylelint-config-standard` plus recess property
order) also bans what the Pi Zero 2 can't draw cheaply: transitions, animations,
shadows, blur, gradients, `@keyframes`, `@import` and web fonts. Prettier formats.
Both run in CI.

## Set up a fleet

Create a `raspberrypi0-2w-64` fleet and set these fleet configuration variables. The
`.dtbo` itself is installed by `make-image.sh` (see below).

| Variable | Value |
|---|---|
| `BALENA_HOST_CONFIG_dtoverlay` | `"vc4-kms-v3d,cma-96","vc4-kms-dpi-hyperpixel2r-ordered"` |
| `BALENA_HOST_CONFIG_dtparam` | `"i2c_arm=off","spi=off","audio=on"` |
| `BALENA_HOST_CONFIG_disable_fw_kms_setup` | `1` |
| `BALENA_HOST_CONFIG_gpu_mem` | `16` |

## Deploy a release

```sh
cd balena
./build.sh                          # refresh touch/hyperpixel2r-touch
balena push <org>/<fleet> --source .
```

Set `KIOSK_URL` (a fleet or device environment variable) to show a different page. It
defaults to the dashboard (`file:///srv/index.html`); the touch test is at
`file:///srv/touch-test.html`. `COG_PLATFORM_PARAMS` passes `--platform-params`
through to Cog.

The dashboard's pages swipe left and right; the dots at the bottom also take a tap.
Only the current page and its neighbours are displayed, and tiles on other pages
pause their drawing. `KIOSK_PAGES` picks which pages to show, as a comma-separated
list from `home,travel,tube,garage,weather,house` (default all). After
`KIOSK_HOME_AFTER_S` seconds without a touch the dashboard returns to Home
(default 120; `0` turns this off). Travel's two tube cells show the first two lines
of `KIOSK_TUBE_LINES`; the Tube page shows the next trains from each
`KIOSK_TUBE_STOP` station, four rows at most. Add `#garage` (or any page name) to the URL to open on that page.

### Native UI (Slint, opt-in)

`KIOSK_UI=slint` (device variable) runs `kiosk-slint` from [`slint/`](slint) instead of Cog:
a Rust binary drawing straight to the display with Slint's software renderer, at about a
tenth of WebKit's memory. It has Home, Travel, Tube, Garage, Weather, Heating, Energy and
Warnings, and reads the same variables as the pages below (`KIOSK_PAGES`, `KIOSK_HOME_AFTER_S`,
`KIOSK_UNITS`, `KIOSK_TUBE_*`, `KIOSK_WEATHER_PLACE`, `KIOSK_EV_*`) plus the local data
server. Warnings and Home's chip follow the same health rules as the browser (sidecar
`/health` plus the sources it polls itself; see "Source health" above). Heating is the Home
Assistant zones page only; the old House and Mill pages aren't ported.

`kiosk-slint --screenshot out.png --page garage` renders a page with demo data, without a
display (`--page warnings --open 0` opens the first warning's detail); CI uploads every page as the `slint-screenshots` artifact.

### Page and tile settings

At startup the browser entrypoint writes every `KIOSK_*` variable into
`/srv/config.js` as `window.KIOSK_CONFIG`, so pages and tiles can read them. Set them as
fleet or device variables in balena, not GitHub secrets, since they're read at runtime.

| Variable | Used by | Value |
|---|---|---|
| `KIOSK_UNITS` | all tiles | Units for every tile: `uk` (default: °C, miles, mph), `metric` (°C, km, km/h) or `us` (°F, miles, mph). Power stays in kW/W. An unknown value falls back to `uk` and shows a warning |
| `KIOSK_TUBE_LINES` | tube tile | Comma-separated TfL line ids, in display order. Default `victoria,mildmay,windrush` (Highbury & Islington) |
| `KIOSK_TUBE_STOP` | tube tile | Comma-separated StopPoint ids for the Tube page's departures, in display order, e.g. `940GZZLUHAI,940GZZLUAGL` (Highbury & Islington, Angel). Default `940GZZLUHAI`. One row per station, line and direction, four rows at most. Find ids with `https://api.tfl.gov.uk/StopPoint/Search/<name>?modes=tube` |
| `KIOSK_WEATHER_PLACE` | weather tile | Town or district for the weather, e.g. `Islington`. Add a country or region when the name is common: `Richmond, England`, `Islington, GB`. Looked up once (Open-Meteo geocoding) and cached; an unknown or ambiguous name shows as a warning. Default London |
| `KIOSK_TFL_APP_KEY` | tube tile | Optional [TfL API](https://api-portal.tfl.gov.uk/) key; anonymous access works at a lower rate limit |

Line ids are the lower-case names: `victoria`, `northern`, `piccadilly`, `elizabeth`,
`dlr`, and the Overground lines `mildmay`, `windrush`, `weaver`, `suffragette`,
`lioness`, `liberty`.

## Local data server

The data server (`kiosk-data`, Rust, started by `browser/entrypoint.sh`) runs each provider
listed in `configured_providers` in `data/src/main.rs` on its own thread and
interval and serves its latest state as JSON on `http://127.0.0.1:8081/<provider>`
(`/` lists the running providers). Every state has `status` (`starting`, `ok`, or a
provider-specific problem such as `login_needed`) and `checked_at`; after a failed poll
the last good reading stays, with an `error` field added.

Providers read their settings and secrets from balena variables on the `browser` service, never from
the repo or GitHub secrets (CI builds images, so anything from GitHub ends up in them).
A provider with missing settings is skipped. State that must survive restarts, such as
rotated tokens, goes in the `data` volume. See the top of `data/src/main.rs` to add one.

To log in to a provider's service and store its credentials in balena, run the
credential CLI on your own computer, for example
`uv run --project tools/creds kiosk-creds login porsche`, and
`kiosk-creds status` to see what's set. See [`tools/creds/README.md`](../tools/creds/README.md).

### Tailscale

Some sources, such as Home Assistant, are only reachable on your tailnet. `entrypoint.sh`
runs `tailscaled` inside the kiosk container (not a container of its own, to save memory),
in kernel mode with `GOMEMLIMIT=24MiB` (`TAILSCALE_GOMEMLIMIT` overrides it). It stays off
until you run `kiosk-creds login tailscale`, which stores a one-off auth key in
`TAILSCALE_AUTHKEY`. After the first login the node key lives in the `data` volume, so the
auth key can expire. The node is called `TAILSCALE_HOSTNAME` (default: the balena device name).

It runs with `--shields-up` (nothing on the tailnet can connect in) and `--accept-dns=false`
(MagicDNS would otherwise answer every lookup the kiosk makes), so point providers at tailnet
IPs (`tailscale ip -4 <host>` on your computer), not MagicDNS names.

### Health (`/health`)

`/health` reports every provider's health for the kiosk's warnings page:

```json
{"checked_at": "…", "sources": [{"source": "porsche", "label": "Porsche Taycan",
  "state": "needs_you", "last_ok_at": "…", "last_attempt_at": "…", "next_poll_at": "…",
  "stale_after_s": 2700, "auth": {"issued_at": "…"},
  "issues": [{"code": "login_needed", "severity": "needs_you", "title": "Porsche login expired",
              "since": "…", "fix": {"kind": "cli", "service": "porsche"}}]}]}
```

`state` is `ok`, `starting`, `soon` (degraded) or `needs_you` (broken until someone acts).
Every provider gets the common checks in `data/src/health.rs`: the latest `ProviderError`
(`login_needed` becomes needs-you with a `kiosk-creds login <creds_service>` fix), two or
more failed polls in a row, and data older than `stale_after` (three intervals by default).
A provider adds its own checks, such as a budget running low, by implementing
`Provider::health`. Only observed facts are reported: no service says when its refresh
token expires, so a dead token appears as `login_needed` on the first refresh that fails.
`auth.issued_at` comes from the `*_ISSUED_AT` variable that the credentials CLI sets when it logs in (the provider's `issued_at_var`).
The response is built from the structs in `data/src/health.rs` (fields that are null are
left out); `browser/src/types/health.d.ts` mirrors them, so change both together.

Each provider polls on its own thread and the HTTP server answers on another; the
states and bookkeeping sit behind one mutex. It replaced a Python (asyncio) version to
save about 30 MB on the 512 MB Pi.

The image builds it in a Rust stage on balena's native aarch64 builders, linked to Debian's
OpenSSL: wirelesstag.net accepts no TLS suite rustls has (its only ECDHE suite is CBC, and
rustls does no CBC or DHE).
Format, lint and test (CI runs the same):

```sh
cd balena/data
cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test
DATA_DIR=/tmp/kiosk-data DATA_PORT=8082 cargo run   # with the providers' variables set
```

### Porsche (Taycan battery)

`data/src/porsche.rs` serves `/porsche`: battery %, range, charging state, power
and finish time, lock state and when the car last reported. It calls the My Porsche app's
**unofficial** API the way the community client `pyporscheconnectapi` does (same client ids,
endpoints and measurements), so Porsche can break it at any time. Your Porsche ID can't have 2FA turned on. It reads the cached
overview only, so it never wakes the car.

No password goes on the device. Log in once on your own computer with
`uv run --project tools/creds kiosk-creds login porsche`, which asks for your email,
password, and a captcha if Porsche wants one, then sets these `browser` service variables:

| Variable | Value |
|---|---|
| `PORSCHE_TOKEN` | set by `kiosk-creds login porsche` (never printed) |
| `PORSCHE_VIN` | set by the same login if the account has more than one EV |
| `PORSCHE_POLL_MINUTES` | optional, default 15; set it yourself in the dashboard |

The tile `browser/src/tiles/taycan.ts` (`KioskTiles.taycan`, all three zones) shows it,
and `browser/www/taycan.html` previews it. The dashboard shows it on Home (pair) and
Garage (hero). The tile also sends `kiosk:value` events (`taycan.battery`), which
drive Garage's bezel ring.

The Garage hero also shows the car's front-view picture: the transparent studio render
in your car's colour that the My Porsche app uses (`/connect/v1/vehicles/<VIN>/pictures`,
`frontView.whiteRoomAlphaUrl`). The data server fetches it once, keeps it in the `data`
volume (`porsche/picture.*`), refetches it monthly or when the VIN changes, and serves
it at `http://127.0.0.1:8081/porsche/picture`. `/porsche`'s `picture` field is that path
with a version, or null until there's a copy.

The service keeps the rotated token in the `data` volume. If `/porsche` reports
`login_needed`, run `kiosk-creds login porsche` again.

### Wireless Tag temperatures (`wirelesstag`)

Reads every tag's temperature, humidity and battery from the wirelesstag.net cloud API
every 5 minutes. To set it up:

1. Sign in at <https://www.wirelesstag.net/eth/oauth2_apps.html> and register an OAuth2 app.
   If it asks for a redirect URI, use `http://localhost:8765/`.
2. On your computer, run `uv run --project tools/creds kiosk-creds login wirelesstag`, enter
   the client ID and secret, and sign in to Wireless Tag in the browser window it opens. It
   sets `WIRELESSTAG_TOKEN` on the `browser` service.
3. Optional: `WIRELESSTAG_TAGS=Living room,Bedroom,Loft` picks tags and their order.

Only the selected Tag Manager's tags are returned. If the token stops working, the state
becomes `login_needed`; run `kiosk-creds login wirelesstag` again.

### Mill heaters (`mill`)

Reads Mill Gen 3/4 panel heaters over their local HTTP API (`GET /control-status`, no login)
every minute: each heater's room temperature, its target, the power it draws right now and its
mode. It only reads; it never changes a heater's settings. Heaters keep no energy totals or
history, so none are shown.

1. Find each heater's address: it advertises `mill_device_<MAC>.local` (`_mill._tcp`) over
   mDNS, e.g. `avahi-browse -rt _mill._tcp`. Give each a DHCP reservation on the router.
2. Set `MILL_HOST` on the `browser` service to the heaters in display order, each `Name=address`
   or just `address`, for example `MILL_HOST=Living room=192.168.86.37,Bedroom=192.168.86.40`.
   mDNS names may not resolve inside the container, so use IP addresses.

The Heating page lists up to four heaters, each with its temperature, target and the watts it's
drawing (green), or Idle / Off / Window when open-window detection has paused it. The House page
stays Wireless Tag only. A heater that misses a poll keeps its last reading
in the warning colour; after three misses in a row the warnings page names it
(`heater_offline:<name>`). If none answers, the state becomes `unreachable`.

### Home Assistant energy (`homeassistant`)

Reads three Home Assistant entities every 30 seconds over its REST API with a long-lived
access token: power right now, energy used today and cost today. It's built for the Octopus
Energy integration with a Home Mini (`…_current_demand`, `…_current_accumulative_consumption`,
`…_current_accumulative_cost`, which update about once a minute), but any power, energy and
monetary sensors work. Without a Home Mini, Octopus has no live demand or today's totals.

1. Set up [Tailscale](#tailscale) if Home Assistant is only on your tailnet.
2. On a computer on the tailnet, run `kiosk-creds login homeassistant`. It sets `HA_URL`
   (the tailnet IP, since the kiosk has no MagicDNS), `HA_TOKEN`, `HA_POWER_ENTITY`,
   `HA_ENERGY_ENTITY` and `HA_COST_ENTITY`.

The Energy page (`energy` in `KIOSK_PAGES`) shows power now as the one big number, with
today's kWh and cost below. Power turns amber when the meter hasn't reported for five minutes.

`/homeassistant` is `{"power_w", "power_at", "energy_kwh", "cost", "currency"}`; a value is
null while its entity is unavailable. A rejected token is `login_needed`; a deleted entity
is `entity_missing`. Both say to run `kiosk-creds login homeassistant` again.

### Home Assistant heating zones

`HA_ZONES` lists Home Assistant climate entities (`Name=climate.x`, in display order) for the
same `homeassistant` provider, which adds `zones` to `/homeassistant`: each zone's room
temperature, target and whether it is heating. `kiosk-creds login homeassistant` lists your
climate entities, writes `HA_ZONES`, and sets `KIOSK_HEATING_SOURCE=ha`. Each zone is named after
its Home Assistant area (room). If a zone has no area, or two chosen zones share one, it uses the
entity's name. To rename a zone, edit its `Name=` in `HA_ZONES`. That swaps the House
and Mill Heating pages for one Heating page with a row per zone (up to five): a green dot while
it heats, the temperature in amber once a zone stops answering, and muted when its heating is
off. Without `KIOSK_HEATING_SOURCE=ha`, the old pages stay. Zones that miss three polls in a
row show on the warnings page (`zone_offline:<name>`).

## Build a flashable image

```sh
FLEET=<org>/<fleet> WIFI_SSID=... WIFI_KEY=... ./make-image.sh hyperpi-kiosk.img
sudo dd if=hyperpi-kiosk.img of=/dev/sdX bs=4M conv=fsync status=progress
```

The script needs no root. It:
1. downloads balenaOS (cached in `~/.cache/hyperpi-kiosk`);
2. configures the fleet and wifi;
3. copies the overlay, `config.txt` and `cmdline.txt` onto the boot partition with mtools;
4. adds the SSH key and hostname to `config.json`;
5. preloads the fleet's latest release.

Optional environment variables: `OS_VERSION`, `RELEASE`, `SSH_PUBKEY`,
`HOSTNAME_OVERRIDE`, `CACHE`. The resulting image contains the wifi password, so don't
commit or share it (`*.img` is git-ignored).

## Things that were non-obvious

### Boot hang with the stock overlay

On balenaOS, vc4 is **built in**, so it binds at about 1 s. The panel driver
(`panel-sitronix-st7701`, over `spi-gpio`) is a module from the rootfs. The upstream
`vc4-kms-dpi-hyperpixel2r` overlay links DPI and the panel in both directions, so
fw_devlink sees a cycle and drops the ordering. vc4 then binds DPI with no panel, and the
Zero 2 W hangs hard with no logs.

`overlay/vc4-kms-dpi-hyperpixel2r-ordered` keeps only the DPI→panel link. DPI then waits
for the panel, and vc4 binds at about 12 s once `st7701` has probed. It also drops the
(disabled) kernel touch fragment.

### Other notes

- **`config.txt`:** balenaOS defaults turn on `dtparam=i2c_arm` and `spi`, which claim DPI
  pins (GPIO 2/3, 7–11). Both are set off in the fleet config and `boot/config.txt`.
- **HDMI:** Cog's DRM backend takes the first connected connector, so `cmdline.txt` disables
  HDMI with `video=HDMI-A-1:d`.
- **`/dev` in containers:** privileged balena containers get a snapshot of `/dev`. The
  browser mounts devtmpfs so it sees the uinput touchscreen the touch daemon creates after the container starts. It
  also runs its own udevd (with host networking) so libinput can classify the device.
- **Libraries:** `cog` doesn't pull in `libgles2`; without it, the WebKit renderer crashes
  in a loop.
- **`balena preload`:** its Docker daemon refuses balenaOS's legacy BuildKit cache
  metadata, so `make-image.sh` deletes `docker/buildkit/{metadata,snapshots}.db` from the
  data partition first.
- **Blanking:** the touch daemon shares GPIO 10/11 with the panel's SPI, so keep display
  blanking backlight-only. The kiosk never DPMS-blanks.
- **OS updates:** the custom `.dtbo` lives on the boot partition. After a balenaOS host OS
  update, check it's still in `/mnt/boot/overlays`.

## EV charger tile

`src/tiles/chargers.ts` (built to `www/tiles/chargers.js`, styled by
`www/tiles/chargers.css`) shows free/total chargers at chosen sites, read from
[OEVM](https://github.com/MCRDavid/OEVM). OEVM collects about 50 UK operators' open-data
feeds (required by the Public Charge Point Regulations 2023) and republishes them as
static files on GitHub Pages, so the kiosk needs no keys. For each site the tile reads the
daily detail file `data/loc/<xx>/<key>.json` and the hourly status shard
`data/live/<xx>.json`, and combines them the way OEVM's own map does. Statuses are up to
about an hour old. The hero row shows when they were read, and the tile flags them as
stale after three hours. Operator data is used under the Open Government Licence; OEVM
lists each operator's attribution. Source London (TotalEnergies) publishes no feed, so
it isn't covered.

Set these as balena device variables:

- `KIOSK_EV_SITES`: JSON array, nearest first, of `{"name", "oevm", "evses"?, "minKw"?}`.
  `oevm` is the 16-hex-digit location key (the detail file's name). `evses` limits a site
  to particular EVSE uids, and `minKw` skips slower EVSEs (e.g. `50` for rapid only).
  `oevm` can also be a list of keys, summed into one row, which suits a street's
  lamp-post chargers.
- `KIOSK_EV_EVERY_S`: how often to check, default 900. GitHub Pages caches the files for
  10 minutes, so checking more often gains little.
- `KIOSK_EV_OEVM_URL`: overrides the data folder (default
  `https://mcrdavid.github.io/OEVM/data`).

For example, the chargers nearest the 153's Ellington Street stops (picked 2026-12-10
from `locations.geojson`): the lamp posts within about 200 m, bp pulse's 50 kW pair on
Sheringham Rd (160 m), Shell's 50 kW pair at Little Waitrose, Holloway Rd (540 m), and
ESB's 50 kW chargers on Brewery Rd (870 m):

```json
[
  {"name": "Ellington & Bride St", "oevm": ["b3d6cb38a5913672", "b615f97c4e39bc4e",
    "eb9fe9eacf69d993", "5d9f472afdd65b0e", "4c663e7d6071b2c5", "cc98bc9e08096a7f",
    "ac9e8dde71d595c1"]},
  {"name": "Sheringham Rd bp", "oevm": "962d0f8aad653fde"},
  {"name": "Holloway Rd Shell", "oevm": "0c1dc13e25542ea9"},
  {"name": "Brewery Rd ESB", "oevm": "052fb8fab9941063", "minKw": 50}
]
```

On pages that load `health.js`, the tile reports to `window.KioskHealth` as `chargers`:
failed fetches, a missing or invalid `KIOSK_EV_SITES` (needs you), and OEVM statuses more
than three hours old even when fetches succeed.

OEVM's `working` status (in service, availability not published) shows as a hollow
light dot and doesn't count as free. Run `npm run build`, then open `www/chargers.html` in
a desktop browser to see all three tile sizes with made-up data.
