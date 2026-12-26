//! Puts a wallpaper out of focus, once, when the program starts.

/// A blurred picture has no detail, so it is kept this small.
pub const WIDTH: usize = 240;
/// Three passes of this are close to a blur of 26 px on a 1920 px screen.
const RADIUS: usize = 3;

/// `pixels` has no gaps between its rows.
pub fn blur(mut pixels: Vec<u8>, w: usize, h: usize, channels: usize) -> Vec<u8> {
    for _ in 0..3 {
        pixels = blur_rows(&pixels, w, h, channels);
        pixels = blur_rows(&pixels, h, w, channels);
    }
    pixels
}

/// Averages along each row, and turns the picture on its side: doing it twice
/// blurs both ways and turns it back.
fn blur_rows(pixels: &[u8], w: usize, h: usize, channels: usize) -> Vec<u8> {
    let mut out = vec![0; pixels.len()];
    let count = 2 * RADIUS + 1;
    for y in 0..h {
        for x in 0..w {
            for c in 0..channels {
                let at = |i: usize| {
                    let x = (x + i).saturating_sub(RADIUS).min(w - 1);
                    usize::from(pixels[(y * w + x) * channels + c])
                };
                let sum: usize = (0..count).map(at).sum();
                out[(x * h + y) * channels + c] = ((sum + count / 2) / count) as u8;
            }
        }
    }
    out
}

/// Makes a picture `to` pixels wide, or leaves it if it is not wider. Returns
/// its new size. Every pixel is the average of those it stands for.
pub fn shrink(
    pixels: &[u8],
    (w, h): (usize, usize),
    channels: usize,
    to: usize,
) -> (Vec<u8>, usize, usize) {
    if w <= to || h == 0 {
        return (pixels.to_vec(), w, h);
    }
    let high = (h * to / w).max(1);
    let mut out = Vec::with_capacity(to * high * channels);
    for y in 0..high {
        let rows = y * h / high..((y + 1) * h / high).max(y * h / high + 1);
        for x in 0..to {
            let (from, until) = (x * w / to, (x + 1) * w / to);
            let count = rows.len() * (until - from);
            for c in 0..channels {
                let row = |r: usize| (from..until).map(move |x| (r * w + x) * channels + c);
                let sum: usize = rows
                    .clone()
                    .flat_map(row)
                    .map(|i| usize::from(pixels[i]))
                    .sum();
                out.push((sum / count) as u8);
            }
        }
    }
    (out, to, high)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blurring_keeps_flat_colours_and_the_way_up() {
        let flat = [9, 90, 200].repeat(5 * 3);
        assert_eq!(blur(flat.clone(), 5, 3, 3), flat);

        // A light left half stays on the left.
        let row = [vec![255u8; 20], vec![0u8; 20]].concat();
        let back = blur(row.repeat(4), 40, 4, 1);
        assert_eq!((back[0], back[39]), (255, 0));
        assert!(back[19] > back[20] && back[20] > 0);
    }

    #[test]
    fn shrinking_averages() {
        let (small, w, h) = shrink(&[0, 100, 50, 50, 200, 100, 50, 50], (4, 2), 1, 2);
        assert_eq!((small, w, h), (vec![100, 50], 2, 1));
    }
}
