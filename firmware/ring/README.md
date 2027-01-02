# Ring firmware

Firmware for the 3D printed ring that turns round the kiosk's screen. A Seeed XIAO ESP32S3 reads two Hall latches and acts as a USB
keyboard: one click clockwise types **Right**, one click anticlockwise types **Left**.
`no_std` Rust on `esp-hal` and `embassy-usb`.

- `decoder/`: turns the latches' levels into clicks. Plain Rust, tested on the host.
- `xiao/`: reads the pins and runs the USB keyboard.

**Status:** it runs on a XIAO ESP32S3, where grounding D1 and D2 by hand types the right
keys. It hasn't been tried with the sensors and magnets yet. The kiosk turns a page for
each key.

## Wiring

Left and right are seen from the front of the kiosk.

| XIAO | goes to |
|---|---|
| D1 | left sensor's output |
| D2 | right sensor's output |
| 5V, GND | both sensors' supply, with 100 nF across each |
| D+, D- (pads on the back), 5V, GND | the Pi's USB pads |

The sensors pull their outputs down and the XIAO pulls them up to 3.3 V. Don't add
pull-ups to 5V.

## Flash it

Do this over the XIAO's USB-C socket before wiring it to the Pi. Never have the
USB-C cable and the Pi connected at once: they share the same USB lines and 5V.

1. Install [`espflash`](https://github.com/esp-rs/espflash): `cargo install espflash --locked`.
2. Download `ring-xiao` from the "Ring firmware" CI run's artifacts, or build it (below).
3. Hold the XIAO's **BOOT** button while plugging it in, then:

   ```sh
   espflash flash --chip esp32s3 ring-xiao
   ```

4. Unplug it and plug it in again, without BOOT.

The firmware takes over the USB port, so flashing it again always needs BOOT.

## Try it

On a computer, turning the ring (or passing alternate poles of a magnet over the two
sensors) should move a text cursor left and right. The orange LED changes on every
click, even without a computer. If the arrows are the wrong way round, the sensors'
outputs are swapped.

## Build it

The ESP32-S3 needs Espressif's Rust toolchain:

```sh
cargo install espup --locked && espup install --targets esp32s3
. ~/export-esp.sh
cd firmware/ring/xiao && cargo build --release
# -> target/xtensa-esp32s3-none-elf/release/ring-xiao
```

The decoder's tests need only stable Rust: `cd firmware/ring/decoder && cargo test`.
