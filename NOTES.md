# Investigation notes

Notes from getting a HyperPixel 2.1 Round working on a Pi Zero 2 W with Raspberry Pi OS
Trixie (arm64, kernel 6.18.65, December 2026).

## Display

- `dtoverlay=vc4-kms-dpi-hyperpixel2r` works: DPI-1 at 480x480 / 60 Hz, labwc and
  Wayland, `/dev/fb0` emulation.
- The overlay creates a `spi-gpio` bus (SCK 11, MOSI 10, CS 18 active-low) with
  `pimoroni,hyperpixel2round` → `panel-sitronix-st7701`, a `gpio-backlight` on GPIO 19,
  and DPI pinctrl `dpi_18bit_cpadhi_gpio0` (RGB666 padded-high, GPIOs 0–9, 12–17, 20–25).
- Panel mode (from `txw210001b0_mode` in the driver): 19.2 MHz pixel clock;
  h 480 + fp 10 + sync 16 + bp 56; v 480 + fp 15 + sync 60 + bp 15; negative h/v sync;
  `DRM_BUS_FLAG_PIXDATA_DRIVE_NEGEDGE`; bus format `MEDIA_BUS_FMT_RGB666_1X24_CPADHI`.
- Troubleshooting: if the backlight never lights and doesn't respond to
  `/sys/class/backlight/backlight/brightness` while the software looks healthy, check
  that the board is seated on all 40 pins and not shifted by a row.

## Touch: why the overlay has it disabled

- Fragment 3 of the overlay defines `i2c-gpio` on GPIO 10/11 with `edt,edt-ft5406` at
  0x15, IRQ GPIO 27, but sets `status = "disabled"` even though the overlay README says
  touch is enabled by default (`disable-touch` parameter).
- The reason is that `spi-gpio` holds GPIO 10/11 permanently, so `i2c-gpio` can't claim
  them. Pimoroni's own Python touch library predates KMS and assumed an `i2c-gpio` bus.

## Options considered

1. **Userspace panel init + `vc4-kms-dpi-generic` + stock `i2c-gpio`/`edt-ft5406`
   overlays.** Send the ST7701 init sequence once from userspace, so the kernel never owns
   the SPI pins. **Result: hung the Pi Zero 2 W early in boot**, even with only the
   `vc4-kms-dpi-generic` line (my init service masked, touch overlays commented out). No
   logs reached disk. A `systemd.run=` dump to the boot partition never ran, so it stalls
   before systemd gets far. Serial isn't available because GPIO 14/15 are DPI lines.
   Parameters used:
   ```
   dtoverlay=vc4-kms-dpi-generic,clock-frequency=19200000,hactive=480,hfp=10,hsync=16,hbp=56,vactive=480,vfp=15,vsync=60,vbp=15,hsync-invert,vsync-invert,pixclk-invert,rgb666-padhi,width-mm=53,height-mm=53,backlight-gpio=19
   ```
   Root cause not found. A mini-HDMI console during boot would be the next step.
2. **Kernel patch** so the panel driver releases the SPI pins after init, or a shared
   (`GPIOD_FLAGS_BIT_NONEXCLUSIVE`) I2C bus with locking against `spi-gpio`. This would be
   the proper fix, but it needs changes in two drivers. Not attempted.
3. **Userspace touch daemon** (this repo). Keeps the stock display stack untouched.
   Works, and costs nothing while idle.

## Capturing the panel init sequence

Rather than transcribing the driver's `CFIELD_PREP` gamma tables by hand, the exact
bytes were captured from the running kernel driver with the SPI tracepoints, while
toggling the output off and on (which re-runs `st7701_prepare`). See
`tools/decode-spi-trace.py`. The decoded sequence is embedded in
`tools/hyperpixel2r-init.py`: about 57 DCS commands from soft reset (`0x01`) to display on
(`0x29`), using 3-wire 9-bit SPI (bit 8 = D/C).

## FT5x06 details

- Address 0x15. ID registers read 0xA6 = 0x11 (firmware) and 0xAA = 0x12 on this unit.
- Read `0x02` (TD_STATUS, low nibble = touch count), then 6 bytes per point from `0x03`:
  `XH` (event flag in bits 7:6: 0 down, 1 up, 2 contact), `XL`, `YH` (touch ID in bits
  7:4), `YL`, weight, misc.
- INT is active-low and pulses on each new sample while touched. It needs a pull-up.
- Raw coordinates are 0–479 and match the display orientation directly. (The kernel overlay
  declares `touchscreen-size` 240, which appears to be wrong for this unit.)
