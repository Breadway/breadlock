//! Dev-only harness: renders the breadlock lock-screen motion system to a
//! folder of PNGs so the new animations can be eyeballed without locking a
//! session (or even touching Wayland). Every scene below pins concrete
//! progress values into `render::FrameInputs`: the same struct the real
//! locker feeds from live timestamps, so what you see here is exactly what
//! `state.rs` computes at runtime.
//!
//! Not installed by the package; run from a build tree with
//! `cargo run --bin breadlock-preview [out-dir]` (default `preview/`).
//! Scenes are written as `NN-<name>.png` in alphabetical-file order, so a
//! file manager or `for f in preview/*.png; do ...` steps through them as a
//! flipbook roughly in timeline order.

use breadlock_ui::painter::TextRenderer;
use breadlock_ui::theme;
use render::{compose, FrameInputs};

// Reuse the real renderer + background code via the same `#[path]` include
// trick as `breadlock-auth-check` (dev bins are separate crates and can't see
// `main.rs`'s modules otherwise). `render.rs` pulls `crate::background::Background`,
// which this crate root provides below. Only `compose`/`FrameInputs` are used
// here; the compositor-side helpers (blit_to_shm, the timing consts) stay
// included so this harness exercises the *real* renderer, so dead-code is
// expected and silenced.
#[allow(dead_code)]
#[path = "../background.rs"]
mod background;

#[allow(dead_code)]
#[path = "../render.rs"]
mod render;

const W: u32 = 1920;
const H: u32 = 1200;
const FONT: &str = "Varela Round";

struct Scene {
    name: &'static str,
    clock: &'static str,
    date: &'static str,
    clock_old: Option<(&'static str, f32)>,
    password_len: usize,
    /// Actual password bytes. Empty except for the reveal scene: production
    /// `submit()` zeros the secret (and `password_len` follows `password.len()`),
    /// so checking frames show an empty pill under "Checking…".
    password: &'static str,
    failed_t: f32,
    dot_pop_t: f32,
    keystroke_age: Option<f32>,
    /// Idle caret blink phase driver (`t_secs` in FrameInputs). Only matters
    /// for scenes with no keystroke age: phase = (t × 1.8) % 1.0, caret is
    /// lit below 0.5.
    t_secs: f32,
    status: Option<&'static str>,
    /// Now-playing / battery line under the clock (empty hides it).
    info: &'static str,
    appear_t: f32,
    unlock_t: f32,
    checking_s: Option<f32>,
    status_t: f32,
    caps_lock: bool,
    layout_index: u32,
    reveal: bool,
    idle_dim: f32,
}

impl Default for Scene {
    fn default() -> Self {
        Self {
            name: "",
            clock: "12:34",
            date: "Friday 21 August",
            clock_old: None,
            password_len: 0,
            password: "",
            failed_t: 0.0,
            dot_pop_t: 1.0,
            keystroke_age: None,
            t_secs: 0.2,
            status: None,
            info: "",
            appear_t: 1.0,
            unlock_t: 0.0,
            checking_s: None,
            status_t: 1.0,
            caps_lock: false,
            layout_index: 0,
            reveal: false,
            idle_dim: 0.0,
        }
    }
}

/// `--time [WxH] [frames] [wallpaper.png]`: renders the real compose() path
/// (image background + Ken Burns, full chrome) in a loop and prints per-frame
/// timings, so the software renderer's cost can be measured without Wayland.
fn bench(args: &[String]) {
    let parse = |s: &str, d: &str| -> String {
        args.iter()
            .find(|a| a.starts_with(s))
            .map(|a| a[s.len()..].to_string())
            .unwrap_or_else(|| d.to_string())
    };
    let size: (u32, u32) = {
        let v: Vec<u32> = parse("--size=", "1920x1200")
            .split('x')
            .filter_map(|s| s.parse().ok())
            .collect();
        (v[0], v[1])
    };
    let frames: u32 = parse("--frames=", "120").parse().unwrap_or(120);
    let path = parse(
        "--wallpaper=",
        "/home/breadway/.config/breadlock/wallpaper.png",
    );

    let palette = theme::load_palette();
    let bg_cfg = breadlock_ui::config::Background {
        mode: breadlock_ui::config::BackgroundMode::Image,
        path,
        blur: false,
        ken_burns: true,
    };
    let background = background::Background::load(&bg_cfg, &palette);

    let mut text = TextRenderer::new();
    // Warm up once: the first frame builds the scaled-wallpaper cache and
    // shapes the glyphs. Steady-state frames are what the timer loop sees.
    let warm = FrameInputs {
        width: size.0,
        height: size.1,
        scale: 1.0,
        background: &background,
        palette: &palette,
        font_family: FONT,
        clock_text: "12:34",
        date_text: "Friday 21 August",
        clock_old: None,
        clock_travels: true,
        initial: "B",
        password_len: 6,
        password: "hunter2",
        reveal: false,
        caps_lock: false,
        layout_index: 0,
        idle_dim: 0.0,
        failed_t: 0.0,
        dot_pop_t: 1.0,
        keystroke_age: None,
        t_secs: 0.0,
        checking_s: None,
        status_t: 1.0,
        status_text: None,
        info_text: "",
        appear_t: 1.0,
        unlock_t: 0.0,
        smooth_pan: true,
    };
    compose(&mut text, &warm).expect("warm-up compose failed");

    // Isolate the background pass cost (wallpaper blit + fills) alone.
    let mut bg_times = Vec::new();
    {
        let mut dummy = tiny_skia::Pixmap::new(size.0, size.1).expect("pixmap");
        for i in 0..60 {
            let t = std::time::Instant::now();
            background.paint(&mut dummy, (i as f32 / 60.0) * 90.0, true);
            bg_times.push(t.elapsed().as_secs_f64() * 1000.0);
        }
        bg_times.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let avg: f64 = bg_times.iter().sum::<f64>() / bg_times.len() as f64;
        println!(
            "background.paint only: avg {avg:.2} ms  max {:.2} ms",
            bg_times[bg_times.len() - 1]
        );
    }

    let mut times = Vec::with_capacity(frames as usize);
    let start = std::time::Instant::now();
    for i in 0..frames {
        let t = std::time::Instant::now();
        let inputs = FrameInputs {
            width: size.0,
            height: size.1,
            scale: 1.0,
            background: &background,
            palette: &palette,
            font_family: FONT,
            clock_text: "12:34",
            date_text: "Friday 21 August",
            clock_old: None,
            clock_travels: true,
            initial: "B",
            password_len: 6,
            password: "hunter2",
            reveal: false,
            caps_lock: false,
            layout_index: 0,
            idle_dim: 0.0,
            failed_t: 0.0,
            dot_pop_t: 1.0,
            keystroke_age: None,
            // Walk t_secs through a Ken Burns cycle so every frame differs.
            t_secs: (i as f32 / frames as f32) * 90.0,
            checking_s: None,
            status_t: 1.0,
            status_text: None,
            info_text: "",
            appear_t: 1.0,
            unlock_t: 0.0,
            smooth_pan: true,
        };
        if compose(&mut text, &inputs).is_none() {
            eprintln!("compose returned None at frame {i}");
            std::process::exit(1);
        }
        times.push(t.elapsed().as_secs_f64() * 1000.0);
    }
    let total = start.elapsed().as_secs_f64() * 1000.0;
    times.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let avg: f64 = times.iter().sum::<f64>() / times.len() as f64;
    let p95 = times[(times.len() as f64 * 0.95) as usize];
    println!(
        "{frames} frames @ {}x{}: avg {avg:.2} ms  p95 {p95:.2} ms  max {:.2} ms  total {total:.0} ms (first frame excluded from avg? no)",
        size.0, size.1, times[times.len() - 1]
    );
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--time") {
        bench(&args);
        return;
    }
    let out_dir = args
        .first()
        .cloned()
        .unwrap_or_else(|| "preview".to_string());
    std::fs::create_dir_all(&out_dir).expect("failed to create preview output dir");

    let palette = theme::load_palette();
    // The BOS wallpaper if it is there, as without a config file.
    let mut look = breadlock_ui::config::Appearance::default();
    look.or_wallpaper(std::path::Path::new(""));
    let background = background::Background::load(&look.background, &palette);

    let wrong = "That password didn't work. Try again.";
    let scene = |name| Scene {
        name,
        ..Scene::default()
    };
    let scenes = [
        // ---- The clock comes out of the bar, and the rest rises after it.
        Scene {
            appear_t: 0.1,
            ..scene("01-appear-start")
        },
        Scene {
            appear_t: 0.3,
            ..scene("02-appear-clock")
        },
        Scene {
            appear_t: 0.5,
            ..scene("03-appear-rest")
        },
        scene("04-rest-pose"),
        Scene {
            password_len: 6,
            dot_pop_t: 0.4,
            keystroke_age: Some(0.2),
            ..scene("05-typing")
        },
        Scene {
            password_len: 6,
            checking_s: Some(0.55),
            ..scene("06-checking")
        },
        Scene {
            failed_t: 0.2,
            status: Some(wrong),
            ..scene("07-wrong")
        },
        Scene {
            password_len: 6,
            unlock_t: 0.15,
            ..scene("08-unlock-start")
        },
        Scene {
            unlock_t: 0.5,
            ..scene("09-unlock-later")
        },
        Scene {
            clock: "12:35",
            clock_old: Some(("12:34", 0.5)),
            ..scene("10-new-minute")
        },
        Scene {
            password_len: 4,
            caps_lock: true,
            layout_index: 1,
            ..scene("11-caps-lock")
        },
        Scene {
            password_len: 7,
            password: "hunter2",
            reveal: true,
            ..scene("12-reveal")
        },
        Scene {
            idle_dim: 1.0,
            ..scene("13-idle-dim")
        },
        Scene {
            info: "The War on Drugs, Red Eyes  ·  87% · charging",
            ..scene("14-status-info")
        },
    ];

    let mut text = TextRenderer::new();
    let mut count = 0;
    for scene in &scenes {
        let inputs = FrameInputs {
            width: W,
            height: H,
            scale: 1.0,
            background: &background,
            palette: &palette,
            font_family: FONT,
            clock_text: scene.clock,
            date_text: scene.date,
            clock_old: scene.clock_old,
            clock_travels: true,
            initial: "B",
            password_len: scene.password_len,
            password: scene.password,
            reveal: scene.reveal,
            caps_lock: scene.caps_lock,
            layout_index: scene.layout_index,
            idle_dim: scene.idle_dim,
            failed_t: scene.failed_t,
            dot_pop_t: scene.dot_pop_t,
            keystroke_age: scene.keystroke_age,
            t_secs: scene.t_secs,
            checking_s: scene.checking_s,
            status_t: scene.status_t,
            status_text: scene.status,
            info_text: scene.info,
            appear_t: scene.appear_t,
            unlock_t: scene.unlock_t,
            smooth_pan: false,
        };
        let Some(pixmap) = compose(&mut text, &inputs) else {
            eprintln!("compose returned None for scene {}", scene.name);
            std::process::exit(1);
        };
        let path = format!("{}/{}.png", out_dir, scene.name);
        pixmap
            .save_png(&path)
            .unwrap_or_else(|err| panic!("failed to write {path}: {err}"));
        count += 1;
        println!("wrote {path}");
    }
    println!("{count} frames → {out_dir}/");
}
