//! Copies a view into the Slint window, and works out where each page sits in
//! the strip. Runs on the UI thread; Slint redraws only what changed.

use slint::{Color, Image, ModelRc, SharedString, VecModel};

use crate::config::{Config, Page};
use crate::view::{self, View, taycan};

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
        bar: c.bar.map_or(Color::from_argb_u8(0, 0, 0, 0), rgb),
    }
}

fn home_dir(d: &view::bus::HomeDir) -> BusDir {
    BusDir {
        to: s(&d.to),
        sub: s(&d.sub),
        sub_warn: d.sub_warn,
        first: s(&d.first),
    }
}

fn detail_dir(d: &view::bus::DetailDir) -> BusDetail {
    BusDetail {
        to: s(&d.to),
        first: s(&d.first),
        later: list(d.later.iter().map(|t| s(t)).collect()),
        none: s(&d.none),
        sub: s(&d.sub),
        sub_warn: s(&d.sub_warn),
    }
}

/// Each shown page's position in the strip, and how many there are.
pub fn slots(config: &Config, has_issues: bool) -> (Slots, i32) {
    let shown: Vec<Page> = config
        .pages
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
        warnings: at(Page::Warnings),
    };
    (slots, shown.len() as i32)
}

pub fn apply(ui: &Kiosk, v: &View) {
    ui.set_home_weather(WeatherCap {
        icon: s(v.home.weather.icon),
        temp: s(&v.home.weather.temp),
        stale: v.home.weather.stale,
    });
    ui.set_home_bus_a(home_dir(&v.home.bus[0]));
    ui.set_home_bus_b(home_dir(&v.home.bus[1]));
    ui.set_home_tube(cell(&v.home.tube));
    ui.set_home_taycan(cell(&v.home.taycan));

    ui.set_travel_bus_a(detail_dir(&v.travel.bus[0]));
    ui.set_travel_bus_b(detail_dir(&v.travel.bus[1]));
    ui.set_travel_tube(list(v.travel.tube.iter().map(cell).collect()));

    ui.set_tube_rows(list(
        v.tube
            .rows
            .iter()
            .map(|d| Departure {
                bar: rgb(d.bar),
                dir: s(&d.dir),
                station: s(&d.station),
                next: s(&d.next),
                then: s(&d.then),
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
}
