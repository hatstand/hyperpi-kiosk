//! `--screenshot`: renders the UI with demo data through Slint's software
//! renderer into memory and writes a PNG, masked to the round screen. Uses the
//! same renderer as the Pi, so it shows what the HyperPixel would, without one.

use std::fs::File;
use std::io::BufWriter;
use std::rc::Rc;

use chrono::Utc;
use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType, Rgb565Pixel};
use slint::platform::{Platform, WindowAdapter};
use slint::{ComponentHandle, PhysicalSize, PlatformError};

use crate::{apply, demo_readings, ui, view};

const SIZE: u32 = 480;

struct Shot {
    window: Rc<MinimalSoftwareWindow>,
}

impl Platform for Shot {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        Ok(self.window.clone())
    }
}

pub fn screenshot(out: &str, page: i32) -> Result<(), PlatformError> {
    let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    window.set_size(PhysicalSize::new(SIZE, SIZE));
    slint::platform::set_platform(Box::new(Shot {
        window: window.clone(),
    }))
    .map_err(|e| PlatformError::Other(e.to_string()))?;

    let ui = ui::Kiosk::new()?;
    ui.set_clock("18:42".into());
    let lines: Vec<String> = ["victoria", "mildmay", "windrush"]
        .map(String::from)
        .to_vec();
    apply(
        &ui,
        &view::view(&demo_readings(Utc::now()), &lines, Utc::now()),
    );
    ui.set_page(page);
    ui.show()?;

    // The page change animates; let it finish before drawing.
    std::thread::sleep(std::time::Duration::from_millis(400));
    slint::platform::update_timers_and_animations();

    // RGB565, as the HyperPixel's 16-bit framebuffer, so colours band as they would there.
    let mut buf = vec![Rgb565Pixel::default(); (SIZE * SIZE) as usize];
    window.draw_if_needed(|renderer| {
        renderer.render(&mut buf, SIZE as usize);
    });

    let mut rgba = Vec::with_capacity(buf.len() * 4);
    let c = SIZE as f32 / 2.0;
    for (i, px) in buf.iter().enumerate() {
        let (x, y) = (
            (i as u32 % SIZE) as f32 + 0.5,
            (i as u32 / SIZE) as f32 + 0.5,
        );
        let inside = (x - c).hypot(y - c) <= c;
        let v = px.0;
        let r = ((v >> 11) & 0x1f) as u8;
        let g = ((v >> 5) & 0x3f) as u8;
        let b = (v & 0x1f) as u8;
        rgba.extend_from_slice(&[
            (r << 3) | (r >> 2),
            (g << 2) | (g >> 4),
            (b << 3) | (b >> 2),
            if inside { 255 } else { 0 },
        ]);
    }
    let file = File::create(out).map_err(|e| PlatformError::Other(e.to_string()))?;
    let mut enc = png::Encoder::new(BufWriter::new(file), SIZE, SIZE);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header()
        .and_then(|mut w| w.write_image_data(&rgba))
        .map_err(|e| PlatformError::Other(e.to_string()))?;
    drop(ui);
    Ok(())
}
