//! The kiosk's dashboard as a native Slint UI: the design system's swipeable
//! pages, drawn straight to the screen (linuxkms) with the software renderer.
//!
//! A worker thread (poll.rs) polls TfL, Open-Meteo and the data sidecar and
//! hands the formatted view (view/) to the UI thread whenever it changes; the
//! UI thread only lays it out (ui/*.slint). Timers on the UI thread drive the
//! clock and the return to Home after KIOSK_HOME_AFTER_S without a touch or a turn of
//! the ring.
//!
//! ```text
//! kiosk-slint                                # run on the screen (linuxkms on the Pi)
//! kiosk-slint --screenshot home.png          # render demo data to a PNG and exit
//! kiosk-slint --screenshot tube.png --page tube
//! kiosk-slint --screenshot w.png --page warnings --open 0   # with a warning's detail open
//! ```

mod config;
mod demo;
mod health;
mod poll;
mod shot;
mod sources;
mod ui;
mod units;
mod view;

use std::cell::Cell;
use std::rc::Rc;
use std::thread;
use std::time::{Duration, Instant};

use chrono::Local;
use slint::ComponentHandle;

use crate::config::{Config, Page};

/// How often to check whether it's time to go back to Home.
const IDLE_CHECK: Duration = Duration::from_secs(5);

fn main() -> Result<(), slint::PlatformError> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let arg = |name: &str| {
        args.iter()
            .position(|a| a == name)
            .and_then(|i| args.get(i + 1))
            .cloned()
    };
    if args.iter().any(|a| a == "--screenshot") {
        let out = arg("--screenshot").unwrap_or_else(|| "kiosk.png".into());
        let page = arg("--page")
            .and_then(|p| Page::from_name(&p))
            .unwrap_or(Page::Home);
        let open = arg("--open").and_then(|i| i.parse().ok());
        return shot::screenshot(&out, page, open);
    }

    let config = Config::from_env();
    let ui = ui::Kiosk::new()?;
    let pages = config.pages.clone();
    let (slots, count) = ui::slots(&pages, false);
    ui.set_slots(slots);
    ui.set_count(count);
    ui.set_weather_place(config.weather_label().into());

    // Clock: written only when the minute changes.
    let clock_ui = ui.as_weak();
    let tick = move || {
        let now = Local::now().format("%H:%M").to_string();
        if let Some(ui) = clock_ui.upgrade()
            && ui.get_clock() != now.as_str()
        {
            ui.set_clock(now.into());
        }
    };
    tick();
    let clock = slint::Timer::default();
    clock.start(slint::TimerMode::Repeated, Duration::from_secs(1), tick);

    // Back to Home after KIOSK_HOME_AFTER_S without a touch or a turn of the ring.
    let last_touch = Rc::new(Cell::new(Instant::now()));
    let touched = last_touch.clone();
    ui.on_touched(move || touched.set(Instant::now()));
    let idle = slint::Timer::default();
    if let Some(after) = config.home_after {
        let idle_ui = ui.as_weak();
        idle.start(slint::TimerMode::Repeated, IDLE_CHECK, move || {
            if let Some(ui) = idle_ui.upgrade()
                && ui.get_page() != 0
                && last_touch.get().elapsed() > after
            {
                ui.invoke_go(0);
            }
        });
    }

    let weak = ui.as_weak();
    thread::Builder::new()
        .name("poll".into())
        .spawn(move || {
            poll::run(&config, |v| {
                let weak = weak.clone();
                let pages = pages.clone();
                slint::invoke_from_event_loop(move || {
                    if let Some(ui) = weak.upgrade() {
                        ui::apply(&ui, &v, &pages);
                    }
                })
                .is_ok()
            });
        })
        .expect("spawn poller");

    ui.run()
}
