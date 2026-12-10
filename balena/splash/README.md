# Boot splash

`splash.png` is what the HyperPixel shows from power-on until the browser takes over
the display: the design system's background, a 2x2 tile mark with one tile lit in
`--ok`, and the page dots where the pager draws them. It's 480x480 and everything sits
inside the round screen's safe circle.

## How it reaches the device

balenaOS shows the splash with Plymouth, which loads `splash/balena-logo.png` from the
boot partition. The balena supervisor owns that file: the
`BALENA_HOST_SPLASH_IMAGE` fleet configuration variable sets it, and with no variable
the supervisor puts balena's own logo back and reboots. So a container that overwrote
the file would fight the supervisor. Instead:

- **Existing devices and OS updates:** on every push to `main`, CI runs
  `set-fleet-splash.sh`, which sets `BALENA_HOST_SPLASH_IMAGE` on the fleet to this
  PNG. It does nothing when the variable already matches. When it changes, each
  device writes the new file and reboots once.
- **New SD cards:** `make-image.sh` installs it in the image's boot partition, so the
  first boot shows it too. It keeps balena's logo as `balena-logo-default.png`, which
  the supervisor compares against, so the first boot doesn't trigger a reboot.

## Limits

- **Static only.** balenaOS's Plymouth theme (`balena.script`, read-only in the root
  filesystem) draws one PNG, scaled to fit, on a white background. Animation would
  need a custom balenaOS build.
- **Size.** The variable holds the PNG as base64 and the dashboard caps it at about
  10 kB. The script refuses anything over 10,000 characters; this one is about 3 kB.

## Change it

Edit `render.py`, then:

```sh
uv run balena/splash/render.py   # writes balena/splash/splash.png
```

CI renders it again and fails if the committed PNG doesn't match. To set the variable
by hand: `BALENA_TOKEN=... BALENA_FLEET=<org>/<fleet> balena/splash/set-fleet-splash.sh`.
