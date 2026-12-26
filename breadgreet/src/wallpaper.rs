//! The wallpaper behind the login: cover-fit, blurred once at the start, and
//! with a slow pan if that is on.

use breadlock_ui::blur;
use gtk4::gdk_pixbuf::{Colorspace, InterpType, Pixbuf};
use gtk4::prelude::*;

/// Extra zoom beyond plain cover-fit: matches breadlock's `KENBURNS_ZOOM`.
const KENBURNS_ZOOM: f32 = 1.06;

/// Paints `path` in `area`. A missing or unreadable file leaves the plain
/// background colour.
pub fn show(
    window: &gtk4::ApplicationWindow,
    area: &gtk4::DrawingArea,
    path: &str,
    blur: bool,
    ken_burns: bool,
) {
    let picture = match Pixbuf::from_file(path) {
        Ok(picture) => picture,
        Err(err) => {
            tracing::warn!(%err, path, "failed to load wallpaper");
            return;
        }
    };
    let picture = if blur {
        blurred(&picture).unwrap_or(picture)
    } else {
        picture
    };
    let (iw, ih) = (picture.width() as f32, picture.height() as f32);
    if iw <= 0.0 || ih <= 0.0 {
        return;
    }

    // The tick callback moves the phase on, and the draw callback reads it.
    // That way the wallpaper never feeds the window's minimum size.
    let phase = std::rc::Rc::new(std::cell::Cell::new(0.0f64));
    let drawn_phase = phase.clone();
    area.set_draw_func(move |_, cr, w, h| {
        let (w, h) = (w as f32, h as f32);
        if w <= 0.0 || h <= 0.0 {
            return;
        }
        let cover = (w / iw).max(h / ih);
        let scale = if ken_burns {
            cover * KENBURNS_ZOOM
        } else {
            cover
        };
        let (room_x, room_y) = ((iw * scale - w).max(0.0), (ih * scale - h).max(0.0));
        let phase = drawn_phase.get();
        let x = room_x * (0.5 + 0.5 * phase.sin() as f32);
        let y = room_y * (0.5 + 0.5 * (phase * 0.7).sin() as f32);
        cr.translate(-x as f64, -y as f64);
        cr.scale(scale as f64, scale as f64);
        cr.set_source_pixbuf(&picture, 0.0, 0.0);
        // Without this the edges of a small picture fade out.
        cr.source().set_extend(gtk4::cairo::Extend::Pad);
        let _ = cr.paint();
    });

    if !ken_burns {
        return;
    }
    let area = area.clone();
    let start = std::time::Instant::now();
    window.add_tick_callback(move |_, _| {
        let elapsed = start.elapsed().as_secs_f64();
        phase.set(elapsed * std::f64::consts::TAU / 90.0);
        area.queue_draw();
        gtk4::glib::ControlFlow::Continue
    });
}

fn blurred(picture: &Pixbuf) -> Option<Pixbuf> {
    let width = (blur::WIDTH as i32).min(picture.width());
    let height = (picture.height() * width / picture.width().max(1)).max(1);
    let small = picture.scale_simple(width, height, InterpType::Bilinear)?;
    let channels = small.n_channels() as usize;
    let stride = small.rowstride() as usize;
    let (w, h) = (width as usize, height as usize);
    let bytes = small.read_pixel_bytes();
    let pixels: Vec<u8> = (0..h)
        .flat_map(|y| bytes[y * stride..][..w * channels].iter().copied())
        .collect();
    Some(Pixbuf::from_mut_slice(
        blur::blur(pixels, w, h, channels),
        Colorspace::Rgb,
        small.has_alpha(),
        8,
        width,
        height,
        (w * channels) as i32,
    ))
}
