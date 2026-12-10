//! Userspace touch driver for the Pimoroni HyperPixel 2.1 Round.
//!
//! The kernel's `vc4-kms-dpi-hyperpixel2r` overlay drives the display but leaves
//! touch disabled, because the panel's SPI and the FT5x06 touch controller's I2C
//! share GPIO 10/11. This daemon waits for the touch interrupt (GPIO 27), reads
//! the controller over bit-banged I2C on the shared pins, and republishes the
//! touches as a uinput touchscreen.
//!
//! The panel ignores the I2C traffic because its chip-select (GPIO 18) stays
//! high. The kernel only talks SPI to the panel on prepare/unprepare (boot and
//! DPMS off/on), so screen blanking must be backlight-only.

mod i2c;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use anyhow::{Context, Result};
use evdev::uinput::VirtualDevice;
use evdev::{
    AbsInfo, AbsoluteAxisCode, AttributeSet, BusType, EventType, InputEvent, InputId, KeyCode,
    PropType, UinputAbsSetup,
};
use rppal::gpio::{Gpio, Trigger};

use crate::i2c::BitBangI2c;

const SDA: u8 = 10;
const SCL: u8 = 11;
const INT: u8 = 27;
const ADDR: u8 = 0x15;
const MAX_POINTS: usize = 2;
const SCREEN: i32 = 480;
/// While a finger is down, re-read at this interval even without an interrupt,
/// so a missed final interrupt can't leave a touch stuck down.
const TOUCH_POLL: Duration = Duration::from_millis(25);
const IDLE_POLL: Duration = Duration::from_millis(500);

#[derive(Debug, Default, Clone)]
struct Config {
    raw: bool,
    probe: bool,
    poll: bool,
    swap_xy: bool,
    invert_x: bool,
    invert_y: bool,
    /// Raw coordinate range reported by the controller (exclusive max).
    raw_max: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Point {
    id: u8,
    x: i32,
    y: i32,
}

fn parse_args() -> Result<Config> {
    let mut cfg = Config {
        raw_max: SCREEN,
        ..Default::default()
    };
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--raw" => cfg.raw = true,
            "--probe" => cfg.probe = true,
            "--poll" => cfg.poll = true,
            "--swap-xy" => cfg.swap_xy = true,
            "--invert-x" => cfg.invert_x = true,
            "--invert-y" => cfg.invert_y = true,
            "--raw-max" => {
                cfg.raw_max = args.next().context("--raw-max needs a value")?.parse()?;
            }
            "-h" | "--help" => {
                println!(
                    "usage: hyperpixel2r-touch [--raw] [--probe] [--poll] [--swap-xy] [--invert-x] [--invert-y] [--raw-max N]"
                );
                std::process::exit(0);
            }
            other => anyhow::bail!("unknown argument: {other}"),
        }
    }
    Ok(cfg)
}

/// Read up to MAX_POINTS active touches from the FT5x06.
fn read_points(bus: &mut BitBangI2c) -> Result<Vec<Point>> {
    // 0x02 TD_STATUS, then 6 bytes per point starting at 0x03.
    let mut buf = [0u8; 1 + 6 * MAX_POINTS];
    bus.read_regs(ADDR, 0x02, &mut buf)?;
    let count = usize::from(buf[0] & 0x0f).min(MAX_POINTS);
    let mut points = Vec::with_capacity(count);
    for p in buf[1..].as_chunks::<6>().0.iter().take(count) {
        let event = p[0] >> 6; // 0 down, 1 up, 2 contact, 3 reserved
        if event == 1 || event == 3 {
            continue;
        }
        points.push(Point {
            id: p[2] >> 4,
            x: (i32::from(p[0] & 0x0f) << 8) | i32::from(p[1]),
            y: (i32::from(p[2] & 0x0f) << 8) | i32::from(p[3]),
        });
    }
    Ok(points)
}

fn transform(cfg: &Config, p: Point) -> Point {
    let scale = |v: i32| (v * SCREEN / cfg.raw_max).clamp(0, SCREEN - 1);
    let (mut x, mut y) = (scale(p.x), scale(p.y));
    if cfg.swap_xy {
        std::mem::swap(&mut x, &mut y);
    }
    if cfg.invert_x {
        x = SCREEN - 1 - x;
    }
    if cfg.invert_y {
        y = SCREEN - 1 - y;
    }
    Point { x, y, ..p }
}

fn build_device() -> Result<VirtualDevice> {
    let axis = |code, max| UinputAbsSetup::new(code, AbsInfo::new(0, 0, max, 0, 0, 0));
    let keys = AttributeSet::from_iter([KeyCode::BTN_TOUCH]);
    let props = AttributeSet::from_iter([PropType::DIRECT]);
    let dev = VirtualDevice::builder()?
        .name("HyperPixel 2.1 Round Touch")
        .input_id(InputId::new(BusType::BUS_VIRTUAL, 0x2e8a, 0x2121, 1))
        .with_properties(&props)?
        .with_keys(&keys)?
        .with_absolute_axis(&axis(AbsoluteAxisCode::ABS_X, SCREEN - 1))?
        .with_absolute_axis(&axis(AbsoluteAxisCode::ABS_Y, SCREEN - 1))?
        .with_absolute_axis(&axis(AbsoluteAxisCode::ABS_MT_SLOT, MAX_POINTS as i32 - 1))?
        .with_absolute_axis(&axis(AbsoluteAxisCode::ABS_MT_TRACKING_ID, 0xffff))?
        .with_absolute_axis(&axis(AbsoluteAxisCode::ABS_MT_POSITION_X, SCREEN - 1))?
        .with_absolute_axis(&axis(AbsoluteAxisCode::ABS_MT_POSITION_Y, SCREEN - 1))?
        .build()?;
    Ok(dev)
}

fn abs(code: AbsoluteAxisCode, value: i32) -> InputEvent {
    InputEvent::new(EventType::ABSOLUTE.0, code.0, value)
}

/// Multitouch protocol B state: one slot per controller touch ID.
struct Touchscreen {
    dev: VirtualDevice,
    slots: [Option<Point>; MAX_POINTS],
    next_tracking_id: i32,
}

impl Touchscreen {
    fn update(&mut self, points: &[Point]) -> Result<()> {
        let mut events = Vec::new();
        for slot in 0..MAX_POINTS {
            let new = points.iter().find(|p| usize::from(p.id) == slot).copied();
            let old = self.slots[slot];
            if new == old {
                continue;
            }
            events.push(abs(AbsoluteAxisCode::ABS_MT_SLOT, slot as i32));
            match new {
                Some(p) => {
                    if old.is_none() {
                        events.push(abs(
                            AbsoluteAxisCode::ABS_MT_TRACKING_ID,
                            self.next_tracking_id,
                        ));
                        self.next_tracking_id = (self.next_tracking_id + 1) & 0xffff;
                    }
                    events.push(abs(AbsoluteAxisCode::ABS_MT_POSITION_X, p.x));
                    events.push(abs(AbsoluteAxisCode::ABS_MT_POSITION_Y, p.y));
                }
                None => events.push(abs(AbsoluteAxisCode::ABS_MT_TRACKING_ID, -1)),
            }
            self.slots[slot] = new;
        }
        if events.is_empty() {
            return Ok(());
        }
        // Single-touch emulation follows the first active slot.
        let primary = self.slots.iter().flatten().next();
        events.push(InputEvent::new(
            EventType::KEY.0,
            KeyCode::BTN_TOUCH.0,
            i32::from(primary.is_some()),
        ));
        if let Some(p) = primary {
            events.push(abs(AbsoluteAxisCode::ABS_X, p.x));
            events.push(abs(AbsoluteAxisCode::ABS_Y, p.y));
        }
        self.dev.emit(&events)?; // emit() appends SYN_REPORT
        Ok(())
    }
}

fn main() -> Result<()> {
    let cfg = parse_args()?;

    let stop = Arc::new(AtomicBool::new(false));
    for sig in [signal_hook::consts::SIGTERM, signal_hook::consts::SIGINT] {
        signal_hook::flag::register(sig, Arc::clone(&stop))?;
    }

    let gpio = Gpio::new().context("opening /dev/gpiomem")?;
    let mut bus = BitBangI2c::new(&gpio, SDA, SCL)?;
    let mut int = gpio.get(INT)?.into_input_pullup();
    int.set_interrupt(Trigger::FallingEdge, None)?;

    if cfg.probe {
        // FocalTech ID registers: 0xA1-0xA2 lib version, 0xA3 chip ID, 0xA6 firmware, 0xA8 vendor.
        let mut id = [0u8; 16];
        bus.read_regs(ADDR, 0xA0, &mut id)?;
        println!("regs 0xA0..0xAF: {id:02x?}");
        println!("INT (GPIO {INT}) level: {:?}", int.read());
        return Ok(());
    }

    let mut ts = if cfg.raw {
        None
    } else {
        Some(Touchscreen {
            dev: build_device()?,
            slots: [None; MAX_POINTS],
            next_tracking_id: 0,
        })
    };
    eprintln!("hyperpixel2r-touch: running ({cfg:?})");

    let mut touching = false;
    while !stop.load(Ordering::Relaxed) {
        let timeout = if cfg.poll {
            Duration::from_millis(20)
        } else if touching {
            TOUCH_POLL
        } else {
            IDLE_POLL
        };
        // Never pass reset=true: rppal implements it by closing and re-requesting
        // the GPIO line, and every request makes the kernel kmalloc a fresh
        // 1024-event fifo (an order-4, 64 KiB contiguous allocation). Doing that
        // twice a second fragments a 512 MB Pi Zero 2 W until the ioctl fails
        // with ENOMEM and the daemon exits. Instead keep the one line request
        // and drain queued edges ourselves; each wake re-reads the controller's
        // current state, so stale edges carry no information.
        let fired = match int.poll_interrupt(false, Some(timeout)) {
            Ok(event) => event.is_some(),
            // A stop signal interrupts the poll; the loop condition handles it.
            Err(_) if stop.load(Ordering::Relaxed) => break,
            Err(e) => return Err(e.into()),
        };
        if fired {
            while let Ok(Some(_)) = int.poll_interrupt(false, Some(Duration::ZERO)) {}
        }
        if cfg.poll && fired {
            println!("INT edge");
        }
        if !fired && !touching && !cfg.poll {
            continue; // idle wake-up just to check the stop flag
        }
        let points = match read_points(&mut bus) {
            Ok(points) => points,
            Err(e) => {
                eprintln!("touch read failed: {e:#}");
                continue;
            }
        };
        touching = !points.is_empty();
        match &mut ts {
            None => {
                if touching {
                    println!("{points:?}");
                }
            }
            Some(ts) => {
                let points: Vec<Point> = points.into_iter().map(|p| transform(&cfg, p)).collect();
                ts.update(&points)?;
            }
        }
    }
    eprintln!("hyperpixel2r-touch: stopping");
    Ok(())
}
