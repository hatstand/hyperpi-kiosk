//! Copies a view into the Slint window, and works out where each page sits in
//! the strip. Runs on the UI thread; Slint redraws only what changed.

use slint::{Color, Image, ModelRc, SharedString, VecModel};

use crate::config::Page;
use crate::view::{self, View, taycan, tube};

slint::include_modules!();

fn s(text: &str) -> SharedString {
    text.into()
}

fn list<T: Clone + 'static>(items: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(items))
}

fn rgb(c: u32) -> Color {
    let [_, r, g, b] = c.to_be_bytes();
    Color::from_rgb_u8(r, g, b)
}

fn cell(c: &view::Cell) -> Cell {
    Cell {
        label: s(&c.label),
        label_tone: c.label_tone,
        value: s(&c.value),
        unit: s(&c.unit),
        tone: c.tone,
    }
}

fn bus_sign(d: &view::bus::Sign) -> BusSign {
    BusSign {
        to: s(&d.to),
        sub: s(&d.sub),
        sub_warn: d.sub_warn,
        first: s(&d.first),
        stop: s(&d.stop),
    }
}

fn line_status(l: &tube::Status) -> LineStatus {
    LineStatus {
        name: s(&l.name),
        status: s(&l.text),
        tone: l.tone,
        line: rgb(l.colour),
        on_line: rgb(tube::text_on(l.colour)),
    }
}

/// Each shown page's position in the strip, and how many there are.
pub fn slots(pages: &[Page], has_issues: bool) -> (Slots, i32) {
    let shown: Vec<Page> = pages
        .iter()
        .copied()
        .filter(|p| *p != Page::Warnings || has_issues)
        .collect();
    let at = |page: Page| {
        shown
            .iter()
            .position(|p| *p == page)
            .map_or(-1, |i| i as i32)
    };
    let slots = Slots {
        home: at(Page::Home),
        travel: at(Page::Travel),
        tube: at(Page::Tube),
        garage: at(Page::Garage),
        weather: at(Page::Weather),
        heating: at(Page::Heating),
        energy: at(Page::Energy),
        bindicator: at(Page::Bindicator),
        warnings: at(Page::Warnings),
    };
    (slots, shown.len() as i32)
}

/// Copies the view in. `pages` is KIOSK_PAGES, for placing the Warnings page
/// while there are issues.
pub fn apply(ui: &Kiosk, v: &View, pages: &[Page]) {
    apply_warnings(ui, &v.warnings, pages);
    ui.set_home_weather(WeatherCap {
        icon: s(v.home.weather.icon),
        temp: s(&v.home.weather.temp),
        stale: v.home.weather.stale,
    });
    ui.set_home_bus(bus_sign(&v.home.bus));
    ui.set_home_tube(list(v.home.tube.iter().map(line_status).collect()));
    ui.set_home_taycan(cell(&v.home.taycan));
    let bin_row = |r: &view::bindicator::Row| BinRow {
        when: s(&r.when),
        lit: r.lit,
    };
    ui.set_home_bins(BinSign {
        rubbish: bin_row(&v.home.bins.rubbish),
        recycling: bin_row(&v.home.bins.recycling),
    });

    ui.set_travel_bus_a(bus_sign(&v.travel.bus[0]));
    ui.set_travel_bus_b(bus_sign(&v.travel.bus[1]));
    ui.set_travel_tube(list(v.travel.tube.iter().map(line_status).collect()));

    ui.set_tube_title(s(&v.tube.title));
    ui.set_tube_rows(list(
        v.tube
            .rows
            .iter()
            .map(|d| Departure {
                line: rgb(d.colour),
                on_line: rgb(tube::text_on(d.colour)),
                to: s(&d.to),
                sub: s(&d.sub),
                next: s(&d.next),
            })
            .collect(),
    ));
    ui.set_tube_msg(s(&v.tube.msg));
    ui.set_tube_stale(s(&v.tube.stale));

    let w = &v.weather;
    ui.set_weather(WeatherHero {
        msg: s(&w.msg),
        icon: s(w.icon),
        temp: s(&w.temp),
        line: s(&w.line),
        hours: list(
            w.hours
                .iter()
                .map(|h| HourCell {
                    time: s(&h.time),
                    temp: s(&h.temp),
                    pop: h.pop,
                })
                .collect(),
        ),
        note: s(&w.note),
        dim: w.dim,
    });

    let g = &v.garage;
    ui.set_garage_ring_track(s(&taycan::arc(
        taycan::RING_FROM,
        taycan::RING_FROM + taycan::RING_SWEEP,
    )));
    // A zero-length arc still draws its round cap, so no fill below half a percent.
    ui.set_garage_ring_fill(s(&g.ring.level.filter(|l| *l >= 0.5).map_or_else(
        String::new,
        |l| {
            taycan::arc(
                taycan::RING_FROM,
                taycan::RING_FROM + taycan::RING_SWEEP * l / 100.0,
            )
        },
    )));
    ui.set_garage_ring_low(g.ring.low);
    ui.set_garage_taycan(TaycanHero {
        msg: s(&g.taycan.msg),
        pct: s(&g.taycan.pct),
        low: g.taycan.low,
        has_picture: g.taycan.picture.is_some(),
        picture: g
            .taycan
            .picture
            .as_ref()
            .map_or_else(Image::default, |p| Image::from_rgba8(p.pixels.clone())),
        lines: list(
            g.taycan
                .lines
                .iter()
                .map(|l| TaycanLine {
                    text: s(&l.text),
                    tone: l.tone,
                    small: l.small,
                })
                .collect(),
        ),
    });
    ui.set_garage_chargers(cell(&g.chargers));

    ui.set_heating_zones(list(
        v.heating
            .rows
            .iter()
            .map(|z| ZoneRow {
                name: s(&z.name),
                heating: z.heating,
                value: s(&z.value),
                tone: z.tone,
            })
            .collect(),
    ));
    ui.set_heating_msg(s(&v.heating.msg));

    ui.set_energy_power(cell(&v.energy.power));
    ui.set_energy_today(cell(&v.energy.today));
    ui.set_energy_cost(cell(&v.energy.cost));

    ui.set_bindicator_rows(list(
        v.bindicator
            .rows
            .iter()
            .map(|k| BinKind {
                name: s(&k.name),
                when: s(&k.when),
                sub: s(&k.sub),
                lit: k.lit,
            })
            .collect(),
    ));
    ui.set_bindicator_msg(s(&v.bindicator.msg));
}

fn apply_warnings(ui: &Kiosk, w: &view::warnings::Warnings, pages: &[Page]) {
    ui.set_home_chip(
        w.chip
            .as_ref()
            .map_or_else(WarnChip::default, |c| WarnChip {
                shown: true,
                needs_you: c.needs_you,
                text: s(&c.text),
                more: s(&c.more),
            }),
    );

    // Keep the open detail on the same issue as rows come and go.
    let old = ui.get_warnings();
    let open = usize::try_from(ui.get_warnings_open())
        .ok()
        .and_then(|i| slint::Model::row_data(&old.rows, i))
        .and_then(|r| w.rows.iter().position(|n| n.key == r.key.as_str()))
        .map_or(-1, |i| i as i32);
    ui.set_warnings(Warnings {
        rows: list(
            w.rows
                .iter()
                .map(|r| WarnRow {
                    key: s(&r.key),
                    needs_you: r.needs_you,
                    meta: s(&r.meta),
                    title: s(&r.title),
                    fix: s(&r.fix),
                    detail: s(&r.detail),
                    facts: s(&r.facts),
                    fix_lead: s(&r.fix_lead),
                    fix_code: s(&r.fix_code),
                })
                .collect(),
        ),
        needs_you: w.needs_you as i32,
        soon: w.soon as i32,
        caption: s(&w.caption),
        checked: s(&w.checked),
    });
    ui.set_warnings_open(open);

    // The Warnings page is in the strip only while there are issues.
    let (slots, count) = slots(pages, !w.rows.is_empty());
    if ui.get_slots() != slots {
        ui.set_slots(slots);
        ui.set_count(count);
        if ui.get_page() >= count {
            ui.invoke_go(count - 1);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;

    use slint::platform::PointerEventButton;
    use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
    use slint::platform::{Key, Platform, WindowAdapter, WindowEvent};
    use slint::{ComponentHandle, LogicalPosition, PlatformError};

    use super::Kiosk;
    use crate::config::{Config, Page};
    use crate::demo;
    use crate::view::view;

    struct Headless(Rc<MinimalSoftwareWindow>);

    impl Platform for Headless {
        fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
            Ok(self.0.clone())
        }
    }

    /// Key events go in through the window, as the linuxkms backend sends them.
    #[test]
    fn the_ring_turns_pages_and_stops_at_the_ends() {
        let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
        slint::platform::set_platform(Box::new(Headless(window))).unwrap();
        let ui = Kiosk::new().unwrap();
        ui.set_count(3);
        let touches = Rc::new(Cell::new(0));
        let count = touches.clone();
        ui.on_touched(move || count.set(count.get() + 1));
        ui.show().unwrap();

        let click = |key: Key| {
            let text: slint::SharedString = key.into();
            let window = ui.window();
            window.dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
            window.dispatch_event(WindowEvent::KeyReleased { text });
            ui.get_page()
        };
        assert_eq!(click(Key::LeftArrow), 0);
        assert_eq!(click(Key::RightArrow), 1);
        assert_eq!(click(Key::RightArrow), 2);
        assert_eq!(click(Key::RightArrow), 2);
        assert_eq!(click(Key::LeftArrow), 1);
        assert_eq!(touches.get(), 5);

        // Other keys do nothing, and don't count as a touch.
        assert_eq!(click(Key::Return), 1);
        assert_eq!(touches.get(), 5);
    }

    /// Demo data on Home, with these pages in the strip.
    fn home(pages: &[Page]) -> Kiosk {
        let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
        window.set_size(slint::PhysicalSize::new(480, 480));
        slint::platform::set_platform(Box::new(Headless(window))).unwrap();
        let ui = Kiosk::new().unwrap();
        let now = chrono::Utc::now();
        let config = Config::from_vars(|_| None);
        super::apply(&ui, &view(&demo::readings(now), &config, now), pages);
        ui.show().unwrap();
        ui
    }

    /// Touches the screen at the first point, moves through the rest and lets go,
    /// then says which page that left.
    fn touch(ui: &Kiosk, path: &[(f32, f32)]) -> i32 {
        let button = PointerEventButton::Left;
        let at = |&(x, y): &(f32, f32)| LogicalPosition::new(x, y);
        let (first, last) = (at(&path[0]), at(&path[path.len() - 1]));
        let window = ui.window();
        window.dispatch_event(WindowEvent::PointerPressed {
            position: first,
            button,
        });
        for position in path[1..].iter().map(at) {
            window.dispatch_event(WindowEvent::PointerMoved { position });
        }
        window.dispatch_event(WindowEvent::PointerReleased {
            position: last,
            button,
        });
        window.dispatch_event(WindowEvent::PointerExited);
        ui.get_page()
    }

    const BUS: (f32, f32) = (240.0, 170.0);
    const TUBE: [(f32, f32); 2] = [(150.0, 255.0), (330.0, 255.0)];
    const TAYCAN: (f32, f32) = (166.0, 344.0);

    #[test]
    fn a_tap_on_home_opens_its_page() {
        let ui = home(&Page::ALL);
        let touches = Rc::new(Cell::new(0));
        let count = touches.clone();
        ui.on_touched(move || count.set(count.get() + 1));
        let slots = ui.get_slots();
        for (at, page) in [
            ((180.0, 102.0), slots.weather),
            ((290.0, 102.0), slots.weather),
            (BUS, slots.travel),
            (TUBE[0], slots.tube),
            (TUBE[1], slots.tube),
            (TAYCAN, slots.garage),
            ((314.0, 322.0), slots.bindicator),
            ((314.0, 366.0), slots.bindicator),
            ((240.0, 408.0), slots.warnings),
        ] {
            assert!(page > 0);
            touches.set(0);
            assert_eq!(touch(&ui, &[at]), page, "tap at {at:?}");
            assert_eq!(touches.get(), 1);
            ui.invoke_go(0);
        }
    }

    #[test]
    fn a_swipe_over_a_tile_does_not_open_it() {
        let ui = home(&Page::ALL);
        let (x, y) = TAYCAN;
        // Far enough to turn one page, not to Garage.
        let swipe = [(x, y), (x - 40.0, y), (x - 90.0, y), (x - 140.0, y)];
        assert_eq!(touch(&ui, &swipe), 1);
        ui.invoke_go(0);
        // Right from the first page: nowhere to go.
        let swipe = [(x, y), (x + 40.0, y), (x + 60.0, y)];
        assert_eq!(touch(&ui, &swipe), 0);
    }

    #[test]
    fn a_tap_stays_on_home_if_the_page_is_not_shown() {
        let ui = home(&[Page::Home, Page::Travel]);
        assert_eq!(touch(&ui, &[TAYCAN]), 0);
        // Travel has the tube lines as well.
        assert_eq!(touch(&ui, &[TUBE[0]]), 1);
    }
}
