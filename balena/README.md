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
| `docker-compose.yml` | `touch` and `browser` services (both privileged) |
| `touch/` | Debian slim + `kmod` (loads `uinput`) + the static touch binary |
| `browser/` | Debian trixie `cog` + Mesa; entrypoint mounts devtmpfs, runs udevd, waits for the touch device |
| `browser/www/index.html` | Default page: clock and next 153 buses both ways (TfL API), falling back to the next stop while Ellington St is closed. Stops are set in `DIRECTIONS` in `browser/src/index.ts` |
| `data/` | Local data sidecar: polls APIs the page can't call itself (secrets, logins) and serves JSON on `http://127.0.0.1:8081/<provider>`. Providers live in `data/providers/` |
| `browser/www/touch-test.html` | Touch test: round dial and touch-point visualiser |
| `browser/src/tiles/chargers.ts` | EV charger tile: live free/total chargers from OCPI open-data feeds, OEVM and Google Places. Mounts into `hero`, `pair` or `cap` zones |
| `browser/www/chargers.html` | Preview of the charger tile in all three zones, with mock data (`src/chargers-preview.ts`) |
| `browser/src/` | All page and tile code, in strict TypeScript (see below). Compiles to `browser/www/` |
| `build.sh` | Cross-compiles the touch daemon (static aarch64-musl) from the repo root into `touch/` |
| `overlay/` | `vc4-kms-dpi-hyperpixel2r-ordered` overlay source plus compiled `.dtbo`, the upstream source it derives from, and `build.sh` (dtc in a container) |
| `boot/` | `config.txt` and `cmdline.txt` baked into the image |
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

```sh
cd balena/browser
npm ci
npm run build       # typecheck and write www/**/*.js, then open www/*.html locally
npm run watch       # rebuild on save
npm run lint:css    # Stylelint + Prettier check on www/**/*.css
npm run fix:css     # fix property order and formatting
```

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
| `BALENA_HOST_CONFIG_dtoverlay` | `"vc4-kms-v3d","vc4-kms-dpi-hyperpixel2r-ordered"` |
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
defaults to the built-in bus dashboard (`file:///srv/index.html`); the touch test is at
`file:///srv/touch-test.html`. `COG_PLATFORM_PARAMS` passes `--platform-params`
through to Cog.

## Local data sidecar

The `data` service runs each provider listed in `data/providers/__init__.py` on its own
interval and serves its latest state as JSON on `http://127.0.0.1:8081/<provider>`
(`/` lists the running providers). Every state has `status` (`starting`, `ok`, or a
provider-specific problem such as `login_needed`) and `checked_at`; after a failed poll
the last good reading stays, with an `error` field added.

Providers read their settings and secrets from balena **device variables**, never from
the repo or GitHub secrets (CI builds images, so anything from GitHub ends up in them).
A provider with missing settings is skipped. State that must survive restarts, such as
rotated tokens, goes in the `data` volume. See `data/providers/__init__.py` to add one.

### Porsche (Taycan battery)

`data/providers/porsche.py` serves `/porsche`: battery %, range, charging state, power
and finish time, lock state and when the car last reported. It uses an **unofficial**
community client of the My Porsche app API (`pyporscheconnectapi-bartolije`), so Porsche
can break it at any time. Your Porsche ID can't have 2FA turned on. It reads the cached
overview only, so it never wakes the car.

No password goes on the device. Log in once on your own computer:

```sh
uv run balena/data/porsche-login.py   # asks for email, password, and a captcha if Porsche wants one
```

Then set these **device** variables in the balena dashboard:

| Variable | Value |
|---|---|
| `PORSCHE_TOKEN` | the single line the script prints (keep it private) |
| `PORSCHE_VIN` | optional: which car, if the account has more than one EV |
| `PORSCHE_POLL_MINUTES` | optional, default 15 |

The tile `browser/src/tiles/taycan.ts` (`KioskTiles.taycan`, all three zones) shows it,
and `browser/www/taycan.html` previews it; with no dashboard pages yet, set `KIOSK_URL` to
`file:///srv/taycan.html` to see it on the screen. The tile also sends `kiosk:value`
events (`taycan.battery`) for the bezel arc.

The service keeps the rotated token in the `data` volume. If `/porsche` reports
`login_needed`, run the script again and paste the new token.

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
  browser mounts devtmpfs so it sees the uinput touchscreen created later by `touch`. It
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

`src/tiles/chargers.ts` (built to `www/tiles/chargers.js`) shows live free/total counts for chosen charging sites, read from
operators' OCPI 2.2.1 open-data feeds (mandated by the Public Charge Point Regulations
2023). It fetches one Location per site (`{locations_url}/{location_id}`), not whole
networks. Configure it with balena **device variables**, not GitHub secrets, since some
feeds need personal keys:

- `KIOSK_EV_SITES`: JSON array, nearest first, of
  `{"name", "url", "token"?, "evses"?: [uid…], "minKw"?}`. `token` is sent as
  `Authorization: Token <token>`; `evses` limits a site to specific EVSE uids or ids;
  `minKw` skips slower EVSEs (e.g. `50` for rapid DC only).
- `KIOSK_EV_EVERY_S`: OCPI poll interval, default 120.

Without keys, a site can be `{"name", "oevm", "minKw"?}`, read from
[OEVM](https://github.com/MCRDavid/OEVM), which collects about 50 operators' feeds and
republishes statuses hourly on GitHub Pages. `oevm` is the 16-hex-digit key of the
location's detail file (`data/loc/<first two>/<key>.json`, a truncated SHA-256 of OEVM's
location id). The tile reads that file plus the hourly status shard `data/live/<first
two>.json`, combines them the way OEVM's own map does, and shows the time the statuses were
read. `KIOSK_EV_OEVM_EVERY_S` (default 900) sets how often it checks, and
`KIOSK_EV_OEVM_URL` overrides the data folder. Operator data is used under the Open
Government Licence; OEVM lists each operator's attribution. A `working` status (in
service, availability not published) is shown as a hollow light dot and doesn't count as
free.

Source London (TotalEnergies) has no public feed, so a site can instead be
`{"name", "placeId", "minKw"?}`, read from the Google Places API (New) `evChargeOptions`
field with `KIOSK_EV_GOOGLE_KEY`. That field is billed at the Place Details Enterprise +
Atmosphere rate: 1,000 free calls a month, then about $25 per 1,000. The tile spreads
`KIOSK_EV_GOOGLE_BUDGET` calls a month (default 950) over `KIOSK_EV_GOOGLE_HOURS` (default
`7-23`), so one site is polled about every 31 minutes and two about every 63. It also
makes one call per site at each start. Places counts connectors rather than chargers.
Find place IDs with Google's Place ID finder, and restrict the key to the Places API.

Styles are in `www/tiles/chargers.css`. Run `npm run build`, then open `www/chargers.html` in a desktop browser to see all three tile sizes
with made-up data. The page loads from `file://`, so a feed must send CORS headers (and
allow `Authorization` if it needs a token) for WebKit to accept the response.
