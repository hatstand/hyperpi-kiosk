//! The kiosk ring's firmware: reads its two Hall latches and types an arrow key
//! for each click, as a plain USB keyboard.
//!
//! Wiring, on a Seeed XIAO ESP32S3 (left and right are seen from the front):
//!
//! ```text
//! D1 (GPIO2)      left latch's output    (internal pull-up, to 3.3 V)
//! D2 (GPIO3)      right latch's output   (internal pull-up, to 3.3 V)
//! 5V, GND         both latches' supply (a US1881 needs at least 3.5 V)
//! D+, D-, 5V, GND the Pi's USB pads
//! ```
//!
//! The orange LED changes on every click, so the sensors can be checked with
//! nothing but power connected.
#![no_std]
#![no_main]

use core::panic::PanicInfo;

use embassy_executor::Spawner;
use embassy_futures::join::join3;
use embassy_sync::blocking_mutex::raw::NoopRawMutex;
use embassy_sync::channel::Channel;
use embassy_time::{Duration, Ticker};
use embassy_usb::Builder;
use embassy_usb::class::hid::device::{Config as HidConfig, HidWriter, State};
use embassy_usb::class::hid::{HidBootProtocol, HidSubclass, KeyboardReport};
use embassy_usb::driver::EndpointError;
use esp_hal::gpio::{Input, InputConfig, Level, Output, OutputConfig, Pull};
use esp_hal::timer::timg::TimerGroup;
use esp_hal::usb::otg::Usb;
use esp_hal::usb::otg::embassy_usb_device::{Config as UsbConfig, Driver};
use ring_decoder::{Decoder, Levels, Turn};

esp_bootloader_esp_idf::esp_app_desc!();

// HID key codes (usage page 0x07).
const KEY_RIGHT: u8 = 0x4f;
const KEY_LEFT: u8 = 0x50;

/// How often to read the latches. Even spun at 5 turns a second, the two switch
/// about 3 ms apart.
const POLL: Duration = Duration::from_millis(1);

/// Clicks waiting for the host. When it's full, new ones are dropped: a kiosk
/// that has fallen this far behind shouldn't keep turning pages afterwards.
const QUEUE: usize = 8;

/// The size of a [`KeyboardReport`].
const REPORT: usize = 8;

#[esp_rtos::main]
async fn main(_spawner: Spawner) {
    let peripherals = esp_hal::init(esp_hal::Config::default());
    let timers = TimerGroup::new(peripherals.TIMG0);
    esp_rtos::start(timers.timer0);

    let pull_up = InputConfig::default().with_pull(Pull::Up);
    let left = Input::new(peripherals.GPIO2, pull_up);
    let right = Input::new(peripherals.GPIO3, pull_up);
    // The XIAO's user LED, lit when low.
    let mut led = Output::new(peripherals.GPIO21, Level::High, OutputConfig::default());

    let mut ep_out_buffer = [0; 256];
    let driver = Driver::new(
        Usb::new_fs(peripherals.USB_FS, peripherals.GPIO20, peripherals.GPIO19),
        &mut ep_out_buffer,
        UsbConfig::default(),
    );

    // pid.codes' shared ID for testing: fine for a one-off, not for anything sold.
    let mut config = embassy_usb::Config::new(0x1209, 0x0001);
    config.manufacturer = Some("hatstand");
    config.product = Some("Kiosk ring");
    config.max_power = 100;

    let mut config_descriptor = [0; 128];
    let mut bos_descriptor = [0; 32];
    let mut control_buf = [0; 64];
    let mut state = State::new();
    let mut builder = Builder::new(
        driver,
        config,
        &mut config_descriptor,
        &mut bos_descriptor,
        &mut [],
        &mut control_buf,
    );
    let mut keyboard = HidWriter::<_, REPORT>::new(
        &mut builder,
        &mut state,
        HidConfig {
            report_descriptor: KeyboardReport::DESCRIPTOR,
            request_handler: None,
            poll_ms: 5,
            max_packet_size: REPORT as u16,
            hid_subclass: HidSubclass::No,
            hid_boot_protocol: HidBootProtocol::None,
            interface_name: None,
        },
    );
    let mut usb = builder.build();

    let clicks = Channel::<NoopRawMutex, Turn, QUEUE>::new();

    let read_ring = async {
        let levels = || Levels {
            left: left.is_high(),
            right: right.is_high(),
        };
        let mut decoder = Decoder::new(levels());
        let mut ticker = Ticker::every(POLL);
        loop {
            ticker.next().await;
            if let Some(turn) = decoder.update(levels()) {
                led.toggle();
                let _ = clicks.try_send(turn);
            }
        }
    };

    let type_keys = async {
        loop {
            keyboard.ready().await;
            // Forget clicks from before the host was listening.
            clicks.clear();
            while press(&mut keyboard, clicks.receive().await).await.is_ok() {}
        }
    };

    join3(usb.run(), read_ring, type_keys).await;
}

/// Presses and releases the arrow key for `turn`.
async fn press<'d>(
    keyboard: &mut HidWriter<'d, Driver<'d>, REPORT>,
    turn: Turn,
) -> Result<(), EndpointError> {
    let key = match turn {
        Turn::Clockwise => KEY_RIGHT,
        Turn::Anticlockwise => KEY_LEFT,
    };
    let pressed = KeyboardReport {
        modifiers: 0,
        keycodes: [key, 0, 0, 0, 0, 0],
    };
    keyboard.write(&pressed.to_bytes()).await?;
    keyboard.write(&KeyboardReport::default().to_bytes()).await
}

/// Nobody is watching a console inside the kiosk, so start again.
#[panic_handler]
fn panic(_: &PanicInfo) -> ! {
    esp_hal::system::software_reset()
}
