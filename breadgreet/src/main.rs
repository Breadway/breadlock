mod config;
mod greetd;
mod sessions;
mod theme;
mod wallpaper;

use greetd::{AuthPrompt, Outcome};
use gtk4::gdk::Key;
use gtk4::glib::Propagation;
use gtk4::prelude::*;
use relm4::prelude::*;
use tokio::sync::mpsc;

/// How long the clock takes to shrink to where the bar's clock will be.
const LEAVE_MS: u64 = 420;

#[derive(Debug, Clone, Copy)]
enum Stage {
    /// Waiting for a username typed into `entry`: only reached when user
    /// enumeration is off or found nothing (see [`App::typed_mode`]).
    Username,
    /// PAM is waiting for the user to choose password or face sign-in.
    Method,
    /// greetd/PAM asked a question; `entry` holds the answer (masking is
    /// applied imperatively on the entry widget when the prompt arrives).
    Prompt { secret: bool },
    /// A request is in flight; input is disabled so a second Enter can't
    /// race it. Also the initial stage in auto-user mode, while the opening
    /// `CreateSession` is in flight.
    Working,
    /// `StartSession` has been sent; Escape must not cancel.
    Starting,
}

#[derive(Default)]
struct Attempt(u64);

impl Attempt {
    fn current_event(&self, id: u64, event: greetd::Event) -> Option<greetd::Event> {
        (id == self.0).then_some(event)
    }

    fn invalidate(&mut self) {
        self.0 = self.0.wrapping_add(1);
    }

    fn escape(&mut self, stage: Stage) -> bool {
        if matches!(stage, Stage::Username | Stage::Starting) {
            return false;
        }
        self.invalidate();
        true
    }

    fn switch_user(&mut self, stage: Stage, current: usize, next: usize, count: usize) -> bool {
        if matches!(stage, Stage::Starting) || next >= count || next == current {
            return false;
        }
        self.invalidate();
        true
    }
}

#[derive(Debug)]
enum AppInput {
    ClockTick,
    /// Enter pressed in the entry: behavior depends on `Stage`.
    Submit,
    ChooseFace,
    Greetd(u64, greetd::Event),
    /// Picker changed; `u32::MAX` (`INVALID_LIST_POSITION`) is ignored.
    SessionSelected(u32),
    /// User picker changed (multi-user auto mode); restart auth for that user.
    UserSelected(u32),
    /// Post-init kick in auto-user mode: open the greetd conversation for the
    /// resolved user so the greeter lands straight on the password prompt.
    AutoStart,
    /// Escape: abort the in-progress PAM conversation.
    Cancel,
}

struct App {
    clock_lbl: gtk4::Label,
    date_lbl: gtk4::Label,
    status_lbl: gtk4::Label,
    entry: gtk4::Entry,
    face_button: gtk4::Button,
    avatar: gtk4::Label,
    root_box: gtk4::Box,
    stage: Stage,
    /// The name currently being authenticated: typed in [`Stage::Username`],
    /// or the resolved account in auto-user mode.
    username: String,
    /// Enumerated login accounts. Empty ⇒ typed-username mode; one ⇒ straight
    /// to the password prompt; several ⇒ `user_idx` selects among them.
    users: Vec<breadlock_ui::users::User>,
    user_idx: usize,
    sessions: Vec<sessions::Session>,
    selected: usize,
    clock_format: String,
    date_format: String,
    /// Last status line was a PAM Info/Error: keep it when the next
    /// Secret/Visible prompt arrives.
    pam_status_held: bool,
    /// While PAM switches from method selection to its first password prompt,
    /// keep the submitted text in the disabled, masked entry.
    password_submitted: bool,
    attempt: Attempt,
    cmd_tx: mpsc::UnboundedSender<greetd::RequestForAttempt>,
}

#[relm4::component]
impl SimpleComponent for App {
    type Init = ();
    type Input = AppInput;
    type Output = ();

    view! {
        gtk4::ApplicationWindow {
            add_css_class: "breadgreet",
            set_title: Some("breadgreet"),

            #[name = "overlay"]
            gtk4::Overlay {
                // The relm4 view macro supports a single `set_child` per
                // widget, so `root_box` is declared as the overlay's child
                // here; the wallpaper (main child) and veil layers are
                // stacked in `init` via `set_child` + `add_overlay`.
                #[name = "root_box"]
                gtk4::Box {
                    set_orientation: gtk4::Orientation::Vertical,
                    add_css_class: "login-box",
                    set_halign: gtk4::Align::Center,
                    set_valign: gtk4::Align::Center,
                }
            }
        }
    }

    fn init(
        _init: Self::Init,
        root: Self::Root,
        sender: ComponentSender<Self>,
    ) -> ComponentParts<Self> {
        root.fullscreen();

        let config = config::load();
        let sessions = sessions::list(
            &config.sessions.wayland_dirs,
            &config.sessions.xsessions_dirs,
        );
        let default = &config.sessions.default;
        let sessions = sessions::without(sessions, &config.sessions.hide, default);
        let selected = sessions::default_index(&sessions, default);

        // Who's logging in. `[user] prompt` keeps the old type-it flow; a set
        // `[user] name` pins one account; otherwise enumerate `/etc/passwd`.
        // A non-empty list means "auto mode": no username field, straight to
        // the password prompt (with a picker if there's more than one).
        let users = if config.user.prompt {
            Vec::new()
        } else if !config.user.name.trim().is_empty() {
            let name = config.user.name.trim().to_string();
            vec![breadlock_ui::users::User {
                display: name.clone(),
                name,
                uid: 0,
            }]
        } else {
            breadlock_ui::users::list()
        };
        let auto_user = !users.is_empty();

        let clock_lbl = gtk4::Label::new(None);
        clock_lbl.add_css_class("login-clock");

        let date_lbl = gtk4::Label::new(None);
        date_lbl.add_css_class("login-date");
        if config.appearance.clock.date_format.is_empty() {
            date_lbl.set_visible(false);
        } else {
            date_lbl.set_label(&current_time(&config.appearance.clock.date_format));
        }

        // The first letter of who is logging in.
        let avatar = gtk4::Label::new(None);
        avatar.add_css_class("login-avatar");
        avatar.set_halign(gtk4::Align::Center);

        let entry = gtk4::Entry::new();
        entry.add_css_class("login-entry");
        EntryExt::set_alignment(&entry, 0.5);
        // A centred field puts the cursor in the middle of its placeholder.
        entry.add_css_class("empty");
        entry.connect_changed(|entry| {
            if entry.text().is_empty() {
                entry.add_css_class("empty");
            } else {
                entry.remove_css_class("empty");
            }
        });
        entry.set_halign(gtk4::Align::Center);
        // In auto-user mode the entry is only ever the password field, and
        // starts disabled until the opening `CreateSession` brings a prompt.
        if auto_user {
            entry.set_placeholder_text(Some("Password"));
            entry.set_visibility(false);
            entry.set_sensitive(false);
        } else {
            entry.set_placeholder_text(Some("Username"));
        }
        {
            let sender = sender.clone();
            entry.connect_activate(move |_| sender.input(AppInput::Submit));
        }

        let face_button = gtk4::Button::with_label("Use face unlock");
        face_button.add_css_class("login-face");
        face_button.set_halign(gtk4::Align::Center);
        face_button.set_visible(false);
        {
            let sender = sender.clone();
            face_button.connect_clicked(move |_| sender.input(AppInput::ChooseFace));
        }

        let status_lbl = gtk4::Label::new(None);
        status_lbl.add_css_class("login-status");
        status_lbl.set_wrap(true);
        status_lbl.set_max_width_chars(48);
        status_lbl.set_justify(gtk4::Justification::Center);

        if sessions.is_empty() {
            entry.set_sensitive(false);
            status_lbl.set_label("No session found: cannot log in");
            status_lbl.add_css_class("error");
        }

        // At the bottom, out of the way, and only if there is a choice.
        let session_widget = (sessions.len() > 1).then(|| {
            let names: Vec<&str> = sessions.iter().map(|s| s.name.as_str()).collect();
            let sender = sender.clone();
            let picker = picker(&names, selected, "Session", &entry, move |idx| {
                sender.input(AppInput::SessionSelected(idx));
            });
            picker.set_direction(gtk4::ArrowType::Up);
            picker.set_valign(gtk4::Align::End);
            picker
        });

        // With one account the avatar says enough.
        let user_widget = (users.len() > 1).then(|| {
            let names: Vec<&str> = users.iter().map(|u| u.display.as_str()).collect();
            let sender = sender.clone();
            picker(&names, 0, "User", &entry, move |idx| {
                sender.input(AppInput::UserSelected(idx));
            })
        });

        let widgets = view_output!();

        // Bottom to top: wallpaper, tint, the black it comes out of, the login.
        let bg_area = gtk4::DrawingArea::new();
        bg_area.set_hexpand(true);
        bg_area.set_vexpand(true);
        widgets.overlay.set_child(Some(&bg_area));
        for class in ["login-veil", "login-dark"] {
            let layer = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
            layer.set_can_target(false);
            layer.set_can_focus(false);
            layer.add_css_class(class);
            widgets.overlay.add_overlay(&layer);
        }
        widgets.overlay.add_overlay(&widgets.root_box);
        if let Some(sessions) = &session_widget {
            widgets.overlay.add_overlay(sessions);
        }

        widgets.root_box.append(&clock_lbl);
        widgets.root_box.append(&date_lbl);
        widgets.root_box.append(&avatar);
        if let Some(users) = &user_widget {
            widgets.root_box.append(users);
        }
        widgets.root_box.append(&entry);
        widgets.root_box.append(&status_lbl);
        widgets.root_box.append(&face_button);

        {
            let tx = sender.input_sender().clone();
            let key = gtk4::EventControllerKey::new();
            key.set_propagation_phase(gtk4::PropagationPhase::Capture);
            let window = root.clone();
            key.connect_key_pressed(move |_, keyval, _, _| {
                // In a menu it closes the menu.
                let focus = gtk4::prelude::GtkWindowExt::focus(&window);
                let menu = focus.and_then(|f| f.ancestor(gtk4::Popover::static_type()));
                if keyval == Key::Escape && menu.is_none() {
                    let _ = tx.send(AppInput::Cancel);
                    Propagation::Stop
                } else {
                    Propagation::Proceed
                }
            });
            root.add_controller(key);
        }

        let background = &config.appearance.background;
        if background.mode == breadlock_ui::config::BackgroundMode::Image
            && !background.path.is_empty()
        {
            wallpaper::show(
                &root,
                &bg_area,
                &background.path,
                background.blur,
                background.ken_burns,
            );
        }

        let (cmd_tx, cmd_rx) = mpsc::unbounded_channel();
        spawn_greetd_actor(cmd_rx, sender.clone());

        theme::apply(&config.appearance.font.family);
        theme::bind(&root, &config.appearance.font.family);
        spawn_clock_ticker(sender.clone());

        let username = users.first().map(|u| u.name.clone()).unwrap_or_default();
        let model = App {
            clock_lbl,
            date_lbl,
            status_lbl,
            entry,
            face_button,
            avatar,
            root_box: widgets.root_box.clone(),
            // Auto mode opens in `Working`; the greeter is already waiting on
            // greetd for the first prompt (kicked by `AutoStart` below).
            stage: if auto_user {
                Stage::Working
            } else {
                Stage::Username
            },
            username,
            users,
            user_idx: 0,
            sessions,
            selected,
            clock_format: config.appearance.clock.format.clone(),
            date_format: config.appearance.clock.date_format.clone(),
            pam_status_held: false,
            password_submitted: false,
            attempt: Attempt::default(),
            cmd_tx,
        };
        model
            .clock_lbl
            .set_label(&current_time(&model.clock_format));
        model.show_avatar();
        if auto_user {
            sender.input(AppInput::AutoStart);
        } else if !model.sessions.is_empty() {
            model.entry.grab_focus();
        }

        ComponentParts { model, widgets }
    }

    fn update(&mut self, msg: Self::Input, _sender: ComponentSender<Self>) {
        match msg {
            AppInput::ClockTick => {
                self.clock_lbl.set_label(&current_time(&self.clock_format));
                if !self.date_format.is_empty() {
                    self.date_lbl.set_label(&current_time(&self.date_format));
                }
            }
            AppInput::Submit => self.handle_submit(),
            AppInput::ChooseFace => self.choose_face(),
            AppInput::Greetd(attempt, event) => match self.attempt.current_event(attempt, event) {
                Some(greetd::Event::Outcome(Outcome::Success)) => self.start_session(),
                Some(greetd::Event::Outcome(Outcome::Prompt(prompt))) => self.handle_prompt(prompt),
                Some(greetd::Event::Error(description)) => self.show_error(&description),
                Some(greetd::Event::SessionStarted) => {
                    // greetd waits for this process to exit before exec'ing the session.
                    let left = self.leave();
                    gtk4::glib::timeout_add_local_once(left, || {
                        relm4::main_application().quit();
                        std::process::exit(0);
                    });
                }
                None => {}
            },
            AppInput::SessionSelected(idx) => {
                let idx = idx as usize;
                if idx < self.sessions.len() {
                    self.selected = idx;
                }
            }
            AppInput::UserSelected(idx) => self.switch_user(idx as usize),
            AppInput::AutoStart => {
                if self.sessions.is_empty() {
                    // Nothing to log into: leave the "no session" error up.
                    self.stage = Stage::Username;
                } else {
                    self.status_lbl.set_label("");
                    self.dispatch(greetd::Command::CreateSession(self.username.clone()));
                }
            }
            AppInput::Cancel => self.cancel_auth(),
        }
        self.face_button
            .set_visible(matches!(self.stage, Stage::Method));
        self.sync_busy();
    }
}

impl App {
    /// The avatar breathes exactly while a greetd request is in flight. Driven
    /// from one place (the end of `update`) so every path (submit, prompt,
    /// cancel, error) stays in sync with `self.stage`.
    fn sync_busy(&self) {
        if matches!(self.stage, Stage::Working) {
            self.avatar.add_css_class("busy");
        } else {
            self.avatar.remove_css_class("busy");
        }
    }

    fn show_avatar(&self) {
        let user = self.users.get(self.user_idx);
        let name = user.map_or(self.username.as_str(), |u| u.display.as_str());
        self.avatar.set_label(&breadlock_ui::users::initial(name));
        self.avatar
            .set_tooltip_text((!name.is_empty()).then_some(name));
    }

    /// One-shot shake of the field. Re-armed each call by dropping the class
    /// first (a running animation won't restart just from re-adding it).
    fn flash_error(&self) {
        self.entry.remove_css_class("shake");
        let entry = self.entry.clone();
        gtk4::glib::timeout_add_local_once(std::time::Duration::from_millis(10), move || {
            entry.add_css_class("shake");
            let entry = entry.clone();
            gtk4::glib::timeout_add_local_once(std::time::Duration::from_millis(400), move || {
                entry.remove_css_class("shake");
            });
        });
    }

    /// Everything fades but the clock, which goes to where the bar's will be.
    /// Returns how long that takes.
    fn leave(&self) -> std::time::Duration {
        let animated = gtk4::Settings::default().is_none_or(|s| s.is_gtk_enable_animations());
        let window = self.root_box.root();
        let bounds = window.and_then(|w| self.clock_lbl.compute_bounds(&w));
        let Some(bounds) = bounds.filter(|_| animated) else {
            return std::time::Duration::ZERO;
        };
        theme::leave_to(
            theme::BAR_CLOCK_Y - bounds.y() - bounds.height() / 2.0,
            LEAVE_MS,
        );
        if let Some(window) = self.root_box.root() {
            window.add_css_class("leaving");
        }
        std::time::Duration::from_millis(LEAVE_MS)
    }

    fn handle_submit(&mut self) {
        if matches!(self.stage, Stage::Working | Stage::Starting) {
            return;
        }
        match &self.stage {
            Stage::Username => {
                if self.sessions.is_empty() {
                    self.show_error("No session found: cannot log in");
                    return;
                }
                let username = self.entry.text().to_string();
                if username.is_empty() {
                    return;
                }
                self.username = username;
                self.show_avatar();
                self.entry.set_text("");
                self.entry.set_sensitive(false);
                self.stage = Stage::Working;
                self.status_lbl.set_label("");
                self.status_lbl.remove_css_class("error");
                self.pam_status_held = false;
                self.dispatch(greetd::Command::CreateSession(self.username.clone()));
            }
            Stage::Prompt { secret } => {
                let text = self.entry.text().to_string();
                let Some(answer) = prompt_answer(text, *secret) else {
                    return;
                };
                self.entry.set_text("");
                self.entry.set_sensitive(false);
                self.stage = Stage::Working;
                self.dispatch(greetd::Command::Respond(Some(answer)));
            }
            Stage::Method => {
                if self.entry.text().is_empty() {
                    return;
                }
                self.password_submitted = true;
                self.choose_method("password");
            }
            Stage::Working | Stage::Starting => {}
        }
    }

    fn choose_face(&mut self) {
        if matches!(self.stage, Stage::Method) {
            self.entry.set_text("");
            self.choose_method("face");
        }
    }

    fn choose_method(&mut self, method: &str) {
        self.entry.set_sensitive(false);
        self.stage = Stage::Working;
        self.dispatch(greetd::Command::Respond(Some(method.into())));
    }

    fn handle_prompt(&mut self, prompt: AuthPrompt) {
        match prompt {
            AuthPrompt::SignInMethod => {
                self.show_auth_entry("Password", false);
                self.stage = Stage::Method;
                // The greetd roundtrip is done while PAM waits for the method
                // answer, so the spinner must not keep spinning.
                self.sync_busy();
            }
            AuthPrompt::Info(message) => {
                self.status_lbl.remove_css_class("error");
                self.status_lbl.set_label(&message);
                self.pam_status_held = true;
                self.dispatch(greetd::Command::Respond(None));
            }
            AuthPrompt::Error(message) => {
                self.status_lbl.add_css_class("error");
                self.status_lbl.set_label(&message);
                self.flash_error();
                self.pam_status_held = true;
                self.dispatch(greetd::Command::Respond(None));
            }
            AuthPrompt::Visible(message) => {
                self.entry.set_text("");
                self.password_submitted = false;
                self.show_auth_entry(&message, true);
            }
            AuthPrompt::Secret(_) if self.password_submitted => {
                self.password_submitted = false;
                self.stage = Stage::Prompt { secret: true };
                self.handle_submit();
            }
            AuthPrompt::Secret(message) => self.show_auth_entry(&message, false),
        }
    }

    fn show_auth_entry(&mut self, message: &str, visible: bool) {
        // The prompt text goes in the placeholder; the status line stays for
        // Info/Error messages only (a preceding one is kept via
        // `pam_status_held`, otherwise it's cleared: no echoing "Password:"
        // both in the field and under it).
        if !self.pam_status_held {
            self.status_lbl.remove_css_class("error");
            self.status_lbl.set_label("");
        }
        self.pam_status_held = false;
        self.entry.set_visibility(visible);
        let message = message.trim().trim_end_matches(':');
        self.entry.set_placeholder_text(Some(message));
        self.entry.set_sensitive(true);
        self.entry.grab_focus();
        self.stage = Stage::Prompt { secret: !visible };
    }

    fn start_session(&mut self) {
        let (cmd, env) = match self.sessions.get(self.selected) {
            Some(session) => (session.exec.clone(), session.start_env()),
            None => {
                self.dispatch(greetd::Command::CancelSession);
                self.show_error("No session available to start");
                return;
            }
        };
        self.status_lbl.remove_css_class("error");
        self.status_lbl.set_label("");
        self.password_submitted = false;
        self.entry.set_text("");
        self.entry.set_sensitive(false);
        self.stage = Stage::Starting;
        self.dispatch(greetd::Command::StartSession { cmd, env });
    }

    /// No account resolved up front: the greeter asks for the username.
    fn typed_mode(&self) -> bool {
        self.users.is_empty()
    }

    /// Multi-user auto mode: the picker changed. Tear down the current greetd
    /// conversation and open a fresh one for the newly selected account.
    fn switch_user(&mut self, idx: usize) {
        if !self
            .attempt
            .switch_user(self.stage, self.user_idx, idx, self.users.len())
        {
            return;
        }
        self.user_idx = idx;
        self.username = self.users[idx].name.clone();
        self.show_avatar();
        self.status_lbl.set_label("");
        self.status_lbl.remove_css_class("error");
        self.pam_status_held = false;
        self.password_submitted = false;
        self.entry.set_text("");
        self.entry.set_sensitive(false);
        self.entry.set_placeholder_text(Some("Password"));
        self.stage = Stage::Working;
        self.dispatch(greetd::Command::CancelSession);
        self.dispatch(greetd::Command::CreateSession(self.username.clone()));
    }

    fn cancel_auth(&mut self) {
        if self.attempt.escape(self.stage) {
            self.status_lbl.set_label("");
            self.status_lbl.remove_css_class("error");
            self.reset_auth();
        } else if matches!(self.stage, Stage::Username) {
            self.entry.set_text("");
        }
    }

    fn dispatch(&mut self, cmd: greetd::Command) {
        if !self.send(cmd) {
            self.show_error("Cannot reach greetd");
        }
    }

    fn send(&self, command: greetd::Command) -> bool {
        self.cmd_tx
            .send(greetd::RequestForAttempt {
                attempt: self.attempt.0,
                command,
            })
            .is_ok()
    }

    fn show_error(&mut self, description: &str) {
        self.status_lbl.set_label(description);
        if description.is_empty() {
            self.status_lbl.remove_css_class("error");
        } else {
            self.status_lbl.add_css_class("error");
            self.flash_error();
        }
        self.attempt.invalidate();
        self.reset_auth();
        // The next prompt comes at once, and must not take this away.
        self.pam_status_held = !description.is_empty();
    }

    /// Return to the start of the auth flow after an error or an Escape.
    ///
    /// Typed mode goes back to the username field; auto mode re-opens the
    /// password prompt for the same account (there's no username step to
    /// return to). Either way the stale greetd conversation is cancelled
    /// first, so the next `CreateSession` doesn't stack on a half-done one.
    fn reset_auth(&mut self) {
        self.entry.set_text("");
        self.entry.set_visibility(true);
        self.pam_status_held = false;
        self.password_submitted = false;

        // On a broken channel set the failure label directly rather than
        // recursing through `show_error` (which calls back here forever).
        let channel_ok = self.send(greetd::Command::CancelSession);
        if !channel_ok {
            self.status_lbl.set_label("Cannot reach greetd");
            self.status_lbl.add_css_class("error");
        }

        if self.typed_mode() {
            self.entry.set_placeholder_text(Some("Username"));
            self.entry.set_sensitive(!self.sessions.is_empty());
            self.stage = Stage::Username;
            self.username.clear();
            self.show_avatar();
            if !self.sessions.is_empty() {
                self.entry.grab_focus();
            }
        } else {
            // Auto mode: straight back to a fresh password prompt. The entry
            // stays disabled until the reopened conversation's Secret prompt
            // arrives (see `show_auth_entry`).
            self.entry.set_visibility(false);
            self.entry.set_placeholder_text(Some("Password"));
            self.entry.set_sensitive(false);
            self.stage = Stage::Working;
            if channel_ok && !self.sessions.is_empty() {
                self.send(greetd::Command::CreateSession(self.username.clone()));
            }
        }
    }
}

/// Ignore empty secret answers. Visible PAM questions can accept an empty
/// answer, which must still be sent as `Some("")` in the greetd protocol.
fn prompt_answer(text: String, secret: bool) -> Option<String> {
    (!secret || !text.is_empty()).then_some(text)
}

/// A button that says what is chosen, and opens a menu to choose another. The
/// keyboard then goes back to `entry`.
fn picker(
    names: &[&str],
    selected: usize,
    what: &str,
    entry: &gtk4::Entry,
    choose: impl Fn(u32) + 'static,
) -> gtk4::MenuButton {
    let chosen = gtk4::Label::new(names.get(selected).copied());
    let face = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    face.append(&chosen);
    face.append(&gtk4::Image::from_icon_name("pan-down-symbolic"));

    let list = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
    let menu = gtk4::Popover::new();
    menu.add_css_class("login-menu");
    menu.set_has_arrow(false);
    menu.set_child(Some(&list));
    let choose = std::rc::Rc::new(choose);
    let ticks: std::rc::Rc<Vec<gtk4::Image>> = std::rc::Rc::new(
        names
            .iter()
            .map(|_| gtk4::Image::from_icon_name("object-select-symbolic"))
            .collect(),
    );
    for (idx, name) in names.iter().enumerate() {
        let label = gtk4::Label::new(Some(name));
        label.set_hexpand(true);
        label.set_halign(gtk4::Align::Start);
        ticks[idx].set_opacity(f64::from(u8::from(idx == selected)));
        let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 16);
        row.append(&label);
        row.append(&ticks[idx]);
        let button = gtk4::Button::new();
        button.set_child(Some(&row));
        let (chosen, name) = (chosen.clone(), name.to_string());
        let (menu, ticks) = (menu.clone(), ticks.clone());
        let (choose, entry) = (choose.clone(), entry.clone());
        button.connect_clicked(move |_| {
            chosen.set_label(&name);
            for (i, tick) in ticks.iter().enumerate() {
                tick.set_opacity(f64::from(u8::from(i == idx)));
            }
            choose(idx as u32);
            menu.popdown();
            entry.grab_focus();
        });
        list.append(&button);
    }

    let picker = gtk4::MenuButton::new();
    picker.add_css_class("login-picker");
    picker.set_halign(gtk4::Align::Center);
    picker.set_child(Some(&face));
    picker.set_popover(Some(&menu));
    picker.set_tooltip_text(Some(what));
    picker.update_property(&[gtk4::accessible::Property::Label(what)]);
    picker
}

/// Owns the single stateful connection to `$GREETD_SOCK` and translates the
/// UI's [`greetd::Command`]s into greetd IPC round-trips, forwarding each
/// outcome back as an [`AppInput`].
fn spawn_greetd_actor(
    cmd_rx: mpsc::UnboundedReceiver<greetd::RequestForAttempt>,
    sender: ComponentSender<App>,
) {
    let input = sender.input_sender().clone();
    relm4::spawn(async move {
        greetd::run_actor(cmd_rx, move |attempt, event| {
            let _ = input.send(AppInput::Greetd(attempt, event));
        })
        .await;
    });
}

fn spawn_clock_ticker(sender: ComponentSender<App>) {
    let tx = sender.input_sender().clone();
    relm4::spawn(async move {
        loop {
            tokio::time::sleep(std::time::Duration::from_secs(1)).await;
            if tx.send(AppInput::ClockTick).is_err() {
                break;
            }
        }
    });
}

fn current_time(format: &str) -> String {
    chrono::Local::now().format(format).to_string()
}

fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .init();

    let app = RelmApp::new("sh.breadway.breadgreet");
    app.run::<App>(());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_password_is_ignored_but_empty_visible_answer_is_valid() {
        assert_eq!(prompt_answer(String::new(), true), None);
        assert_eq!(prompt_answer(String::new(), false), Some(String::new()));
        assert_eq!(
            prompt_answer("hunter2".into(), true),
            Some("hunter2".into())
        );
    }

    #[test]
    fn escape_during_scan_suppresses_stale_success_before_start_session() {
        let mut attempt = Attempt::default();
        let scanning = attempt.0;
        assert!(attempt.escape(Stage::Working));
        assert_stale_success_cannot_start_session(&attempt, scanning);
    }

    #[test]
    fn switching_account_during_scan_suppresses_stale_success_before_start_session() {
        let mut attempt = Attempt::default();
        let scanning = attempt.0;
        assert!(attempt.switch_user(Stage::Working, 0, 1, 2));
        assert_stale_success_cannot_start_session(&attempt, scanning);
    }

    fn assert_stale_success_cannot_start_session(attempt: &Attempt, stale: u64) {
        let success = || greetd::Event::Outcome(Outcome::Success);
        assert!(attempt.current_event(stale, success()).is_none());
        assert!(matches!(
            attempt.current_event(attempt.0, success()),
            Some(greetd::Event::Outcome(Outcome::Success))
        ));
    }
}
