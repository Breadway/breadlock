//! breadgreet's app stylesheet.
//!
//! Layered on `bread_theme`'s shared palette (`@bg`, `@accent`, ...). The look
//! is that of the login in the BOS desktop mockup: a big clock, an avatar and
//! one round field over the wallpaper, which is out of focus. The sizes and
//! the motion are the mockup's too.

use bread_theme::gtk as bgtk;
use gtk4::prelude::*;
use gtk4::CssProvider;
use std::cell::RefCell;

thread_local! {
    static USER_PROVIDER: RefCell<Option<CssProvider>> = const { RefCell::new(None) };
}

fn css_font_family(family: &str) -> String {
    if family.is_empty() {
        return String::new();
    }
    let escaped = family.replace('\\', "\\\\").replace('"', "\\\"");
    format!("font-family: \"{escaped}\";")
}

/// The middle of the bar's clock, from the top of the screen.
pub const BAR_CLOCK_Y: f32 = 20.0;
const CLOCK_SIZE: f32 = 118.0;
/// The size of the bar's clock.
const BAR_CLOCK_SIZE: f32 = 14.0;

fn load_css(font_family: &str) -> String {
    let font = css_font_family(font_family);
    format!(
        "window.breadgreet {{ background-color: @bg; color: @on-bg; {font} }}
         .login-veil {{ background-color: alpha(@bg, 0.58); }}
         .login-dark {{ background-color: black; opacity: 0; animation: bg-out 900ms ease-out both; }}

         .login-clock {{
             font-size: {CLOCK_SIZE}px; line-height: 1; letter-spacing: -2px;
             animation: bg-rise 620ms {SPRING} 140ms both;
         }}
         .login-date {{ font-size: 13.5px; margin-top: -5px; animation: bg-rise 620ms {SPRING} 200ms both; }}
         .login-avatar {{
             min-width: 64px; min-height: 64px; margin-top: 50px;
             border-radius: 32px; font-size: 27px;
             background: @accent; color: @on-accent;
             animation: bg-rise 620ms {SPRING} 260ms both;
         }}
         .login-avatar.busy {{ animation: bg-breathe 1100ms ease-in-out infinite; }}

         .login-entry {{
             min-width: 242px; min-height: 24px; margin-top: 12px; padding: 12px 14px;
             border: none; border-radius: 20px; font-size: 16px;
             background: alpha(@bg, 0.8); color: @on-bg; caret-color: @on-bg;
             box-shadow: none;
             outline: 2px solid transparent; outline-offset: 2px;
             transition: outline-color 180ms ease;
             animation: bg-rise 620ms {SPRING} 320ms both;
         }}
         .login-entry:focus-within {{ outline-color: @accent; }}
         .login-entry.empty {{ caret-color: transparent; }}
         .login-entry.shake {{ animation: bg-shake 380ms linear; }}
         .login-entry > text {{ background: transparent; font-size: 16px; }}
         .login-entry > text > placeholder {{ color: alpha(@on-bg, 0.6); font-size: 16px; opacity: 1; }}

         .login-status {{
             min-height: 20px; margin-top: 12px; font-size: 12.5px;
             color: alpha(@on-bg, 0.6);
             animation: bg-rise 620ms {SPRING} 380ms both;
         }}
         .login-status.error {{ color: @on-bg; }}

         .login-face, .login-picker > button {{
             min-height: 30px; padding: 0 14px;
             border: none; border-radius: 15px; box-shadow: none; font-size: 12.5px;
             background: alpha(@bg, 0.5); color: alpha(@on-bg, 0.75);
             outline: 2px solid transparent; outline-offset: 2px;
         }}
         .login-face {{ margin-top: 6px; }}
         .login-face:hover, .login-picker > button:hover {{ background: alpha(@bg, 0.8); color: @on-bg; }}
         .login-face:focus-visible, .login-picker > button:focus-visible {{ outline-color: @accent; }}
         .login-picker {{ margin-top: 12px; margin-bottom: 28px; animation: bg-in 620ms ease-out 600ms both; }}
         .login-box .login-picker {{ margin-bottom: 0; }}
         popover.login-menu {{ background: transparent; }}
         popover.login-menu > contents {{
             min-width: 180px; margin: 8px; padding: 6px;
             background: @bg; color: @on-bg;
             border: none; border-radius: 20px;
             box-shadow: 0 8px 24px alpha(black, 0.35);
         }}
         popover.login-menu button {{
             min-height: 20px; padding: 8px 14px;
             border: none; border-radius: 14px; box-shadow: none; outline: none;
             background: transparent; color: @on-bg; font-size: 13.5px; font-weight: normal;
         }}
         popover.login-menu button:hover, popover.login-menu button:focus-visible {{
             background: alpha(@on-bg, 0.1);
         }}
         popover.login-menu button image {{ color: @accent; }}

         window.leaving .login-date, window.leaving .login-avatar, window.leaving .login-entry,
         window.leaving .login-status, window.leaving .login-picker {{
             animation: bg-drop 180ms ease-in both;
         }}

         @keyframes bg-rise {{ from {{ opacity: 0; transform: translateY(34px); }} to {{ opacity: 1; transform: none; }} }}
         @keyframes bg-drop {{ from {{ opacity: 1; }} to {{ opacity: 0; transform: translateY(20px); }} }}
         @keyframes bg-in {{ from {{ opacity: 0; }} to {{ opacity: 1; }} }}
         @keyframes bg-out {{ from {{ opacity: 1; }} to {{ opacity: 0; }} }}
         @keyframes bg-breathe {{ 0%, 100% {{ opacity: 1; }} 50% {{ opacity: 0.55; }} }}
         @keyframes bg-shake {{
             0%, 100% {{ transform: none; }}
             20% {{ transform: translateX(-10px); }}
             40% {{ transform: translateX(9px); }}
             60% {{ transform: translateX(-6px); }}
             80% {{ transform: translateX(4px); }}
         }}",
    )
}

/// A little too far, and back.
const SPRING: &str = "cubic-bezier(0.3, 1.32, 0.45, 1)";

/// Set where the clock goes when the session starts: this far down, or up.
pub fn leave_to(distance: f32, milliseconds: u64) {
    let scale = BAR_CLOCK_SIZE / CLOCK_SIZE;
    let css = format!(
        "window.leaving .login-clock {{ animation: bg-leave {milliseconds}ms cubic-bezier(0.5, 0, 0.15, 1) both; }}
         @keyframes bg-leave {{ from {{ transform: none; }} to {{ transform: translateY({distance}px) scale({scale}); }} }}"
    );
    let provider = CssProvider::new();
    provider.load_from_string(&css);
    if let Some(display) = gtk4::gdk::Display::default() {
        gtk4::style_context_add_provider_for_display(
            &display,
            &provider,
            gtk4::STYLE_PROVIDER_PRIORITY_USER,
        );
    }
}

pub fn apply(font_family: &str) {
    bgtk::apply_shared();
    let family = font_family.to_string();
    bgtk::apply_app_css(move || load_css(&family));

    let user_path = crate::config::xdg_config_dir()
        .join("breadgreet")
        .join("style.css");
    USER_PROVIDER.with(|cell| bgtk::apply_user_css(&user_path, cell));
}

/// Bind the greeter window to its output's wallpaper palette *and* re-apply
/// breadgreet's own sheet as a widget-tree provider.
///
/// [`apply`]'s `apply_app_css` loads at APPLICATION priority, but
/// `bind_window_auto` re-broadcasts the shared component sheet, including its
/// `* { font-size }` base rule, at `USER - 10`, which outranks APPLICATION
/// regardless of selector specificity. So the hero clock, the date, every
/// typographic override here would silently collapse back to the base size.
/// Riding our sheet at `USER - 9` (what `_with_app_css` does) puts it back on
/// top. `@accent`/`@surface`/… tokens are inlined against the same palette.
pub fn bind(window: &impl IsA<gtk4::Native>, font_family: &str) {
    let family = font_family.to_string();
    bgtk::bind_window_auto_with_app_css(window, move |_palette| load_css(&family));
}
