//! The wallpaper behind the login: cover-fit, blurred once at the start, and
//! with a slow pan if that is on.

use gtk4::gdk_pixbuf::{Colorspace, InterpType, Pixbuf};
use gtk4::prelude::*;

/// Extra zoom beyond plain cover-fit: matches breadlock's `KENBURNS_ZOOM`.
const KENBURNS_ZOOM: f32 = 1.06;
/// A blurred picture has no detail, so it is kept this small.
const BLURRED_WIDTH: i32 = 240;
/// Three passes of this are close to a blur of 26 px on a 1920 px screen.
const BLUR_RADIUS: usize = 3;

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
    let width = BLURRED_WIDTH.min(picture.width());
    let height = (picture.height() * width / picture.width().max(1)).max(1);
    let small = picture.scale_simple(width, height, InterpType::Bilinear)?;
    let channels = small.n_channels() as usize;
    let stride = small.rowstride() as usize;
    let (w, h) = (width as usize, height as usize);
    let bytes = small.read_pixel_bytes();
    let mut pixels: Vec<u8> = (0..h)
        .flat_map(|y| bytes[y * stride..][..w * channels].iter().copied())
        .collect();
    for _ in 0..3 {
        pixels = blur_rows(&pixels, w, h, channels);
        pixels = blur_rows(&pixels, h, w, channels);
    }
    Some(Pixbuf::from_mut_slice(
        pixels,
        Colorspace::Rgb,
        small.has_alpha(),
        8,
        width,
        height,
        (w * channels) as i32,
    ))
}

/// Averages along each row, and turns the picture on its side: doing it twice
/// blurs both ways and turns it back.
fn blur_rows(pixels: &[u8], w: usize, h: usize, channels: usize) -> Vec<u8> {
    let mut out = vec![0; pixels.len()];
    let count = 2 * BLUR_RADIUS + 1;
    for y in 0..h {
        for x in 0..w {
            for c in 0..channels {
                let at = |i: usize| {
                    let x = (x + i).saturating_sub(BLUR_RADIUS).min(w - 1);
                    usize::from(pixels[(y * w + x) * channels + c])
                };
                let sum: usize = (0..count).map(at).sum();
                out[(x * h + y) * channels + c] = ((sum + count / 2) / count) as u8;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blurring_twice_turns_it_back_and_keeps_flat_colours() {
        let flat = [9, 90, 200].repeat(5 * 3);
        assert_eq!(blur_rows(&blur_rows(&flat, 5, 3, 3), 3, 5, 3), flat);

        // A light left half stays on the left.
        let row = [vec![255u8; 20], vec![0u8; 20]].concat();
        let picture = row.repeat(4);
        let back = blur_rows(&blur_rows(&picture, 40, 4, 1), 4, 40, 1);
        assert_eq!((back[0], back[39]), (255, 0));
        assert!(back[19] > back[20] && back[20] > 0);
    }
}
