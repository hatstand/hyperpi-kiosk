# hyperpi-kiosk

A **Pimoroni HyperPixel 2.1 Round** on a Raspberry Pi Zero 2 W, working as a
touchscreen on current kernels. The repo has two parts:

- **`hyperpixel2r-touch`** (this crate, repo root): a userspace touchscreen driver for
  the HyperPixel 2.1 Round, written in Rust. It works on Raspberry Pi OS (KMS/Wayland)
  and in containers.
- **[`balena/`](balena/)**: a balenaOS dashboard kiosk (a native Slint UI plus the touch
  driver), with a fixed display overlay that stops the Zero 2 W hanging at boot on
  balenaOS. It includes a script that builds a fully preloaded, flashable image.

See [NOTES.md](NOTES.md) for the investigation behind both.

---

## Touch driver

The display itself works out of the box with the kernel's `vc4-kms-dpi-hyperpixel2r`
overlay, but **touch does not**: the overlay ships with its touch I2C bus disabled
(see [pimoroni/hyperpixel2r#1](https://github.com/pimoroni/hyperpixel2r/issues/1)).
This daemon fills that gap without any kernel changes.

The driver was tested on a Raspberry Pi Zero 2 W, Raspberry Pi OS Trixie (2026-12-09, arm64, kernel
6.18), labwc desktop.

## Why touch is broken upstream

The panel's ST7701S controller is initialised over SPI, and the FT5x06 touch controller
sits on I2C, and **both share GPIO 10/11**. The kernel's `spi-gpio` driver (used by the
`panel-sitronix-st7701` driver) claims those pins permanently, so a kernel `i2c-gpio`
bus can't also claim them. The overlay therefore leaves touch disabled.

Electrically, sharing works fine: the panel ignores bus traffic unless its chip-select
(GPIO 18) is low, and the kernel only talks to the panel at prepare/unprepare (boot and
DPMS off/on).

## How this works

- Waits for the touch controller's interrupt on **GPIO 27** (falling edge), so it is
  idle with no touches.
- Reads the FT5x06 at **I2C address 0x15** with a bit-banged I2C master on GPIO 10 (SDA) /
  11 (SCL). The pins are driven through `/dev/gpiomem` via [`rppal`](https://crates.io/crates/rppal),
  which bypasses the kernel's GPIO ownership. Between transactions the lines are released
  (input + pull-up); on exit they're restored to how `spi-gpio` left them.
- Publishes a `uinput` touchscreen via [`evdev`](https://crates.io/crates/evdev): multitouch
  protocol B (2 slots) plus single-touch `ABS_X/ABS_Y/BTN_TOUCH`, `INPUT_PROP_DIRECT`.
  udev tags it `ID_INPUT_TOUCHSCREEN`, and libinput/labwc pick it up like a normal touchscreen.
- While a finger is down it also re-reads every 25 ms, so a missed final interrupt can't
  leave a touch stuck.

### Important: keep screen blanking off

DPMS off/on makes the kernel re-send panel commands over the shared pins, which could
collide with a touch read. Disable blanking (`sudo raspi-config nonint do_blanking 1`)
and, if you want the screen dark when idle, turn off the backlight
(`/sys/class/backlight/backlight/brightness`) instead.

## Build (cross-compile)

Produces a static `aarch64-unknown-linux-musl` binary linked with Rust's bundled
`rust-lld`, so no C cross toolchain is needed:

```sh
rustup target add aarch64-unknown-linux-musl
cargo build --release
# -> target/aarch64-unknown-linux-musl/release/hyperpixel2r-touch
```

(`.cargo/config.toml` sets the target and linker.)

## Install on the Pi

`/boot/firmware/config.txt`:

```ini
dtoverlay=vc4-kms-v3d
dtoverlay=vc4-kms-dpi-hyperpixel2r
```

Then:

```sh
scp target/aarch64-unknown-linux-musl/release/hyperpixel2r-touch deploy/hyperpixel2r-touch.service pi:/tmp/
ssh pi '
  sudo install -m755 /tmp/hyperpixel2r-touch /usr/local/bin/
  sudo install -m644 /tmp/hyperpixel2r-touch.service /etc/systemd/system/
  sudo systemctl daemon-reload && sudo systemctl enable --now hyperpixel2r-touch
  sudo raspi-config nonint do_blanking 1
'
```

Needs root, or access to `/dev/gpiomem`, `/dev/gpiochip0` and `/dev/uinput`. In a container
(for example balena), pass those devices through. See [`balena/`](balena/) for a working setup.

## Usage

```
hyperpixel2r-touch [--raw] [--probe] [--poll] [--swap-xy] [--invert-x] [--invert-y] [--raw-max N]
```

| Flag | Purpose |
|---|---|
| `--probe` | Read the controller's ID registers (0xA0–0xAF) and the INT level, then exit. A quick I2C sanity check. |
| `--raw` | Print raw touch points instead of creating the uinput device. |
| `--poll` | Read every 20 ms regardless of the interrupt, and log INT edges. Useful with `--raw`. |
| `--swap-xy`, `--invert-x`, `--invert-y` | Orientation fixes if you rotate the display. |
| `--raw-max N` | Raw coordinate range (default 480). |

With the default (unrotated) display, raw coordinates are 0–479 and map directly: x runs
left→right and y top→bottom, with the Pi's USB ports at the bottom right.

## Repository layout

- `src/main.rs`: FT5x06 reading, coordinate transform, uinput device.
- `src/i2c.rs`: bit-banged open-drain I2C on rppal `IoPin`s.
- `deploy/hyperpixel2r-touch.service`: systemd unit.
- `firmware/ring/`: firmware for the ring round the screen (see [its README](firmware/ring/README.md)).
- `tools/`: reference tools from the investigation (see [NOTES.md](NOTES.md)).
- `balena/`: the balenaOS kiosk (see [its README](balena/README.md)).

## License

MIT
