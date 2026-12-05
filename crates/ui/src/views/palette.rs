//! The command palette (MCE-06, beyond Windows parity): Ctrl+Shift+P opens a field that finds
//! what the interface can do – views, status, options, the running call, push-to-talk – and the
//! contacts to chat with, by any part of their name. Enter runs the chosen entry, the arrow keys
//! choose, Esc closes. It only triggers actions the interface offers anyway.

use egui::{Key, RichText};

use crate::app::{CommsUi, NewChat, UiIntent};
use crate::model::{Presence, View};
use crate::theme::{self, Palette};

/// Entries shown at most.
const SHOWN: usize = 12;

/// What an entry does.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Action {
    View(View),
    NewChat,
    Status(Presence),
    ResetStatus,
    Options(usize),
    Mute,
    HangUp(u32),
    PushToTalk(bool),
    DataSaver(bool),
    Chat(String),
    SignOut,
}

/// The entries matching `needle` (any part of the label, case ignored), in order.
pub(crate) fn entries(app: &CommsUi, needle: &str) -> Vec<(String, Action)> {
    let t = app.t;
    let mut all: Vec<(String, Action)> = vec![
        (t.chats.to_string(), Action::View(View::Chats)),
        (t.contacts.to_string(), Action::View(View::Contacts)),
        (t.calls.to_string(), Action::View(View::Calls)),
        (t.meetings.to_string(), Action::View(View::Meetings)),
    ];
    if app.state.capabilities.chat.usable() {
        all.push((t.new_chat_title.to_string(), Action::NewChat));
    }
    if let Some((_, muted)) = app.connected_call() {
        all.push((
            (if muted { t.unmute } else { t.mute }).to_string(),
            Action::Mute,
        ));
    }
    if let Some(c) = app.state.active_call() {
        all.push((t.hang_up.to_string(), Action::HangUp(c.id)));
    }
    let ptt = app.prefs.push_to_talk;
    all.push((
        format!(
            "{}: {}",
            t.cmd_push_to_talk,
            if ptt { t.cmd_off } else { t.cmd_on }
        ),
        Action::PushToTalk(!ptt),
    ));
    let saver = app.prefs.data_saver;
    all.push((
        format!(
            "{}: {}",
            t.cmd_data_saver,
            if saver { t.cmd_off } else { t.cmd_on }
        ),
        Action::DataSaver(!saver),
    ));
    if app.state.capabilities.presence.usable() {
        for p in crate::views::main_window::CHOOSABLE {
            let name = match p {
                Presence::Away => t.appear_away,
                Presence::Offline => t.appear_offline,
                _ => t.presence(p),
            };
            all.push((format!("{}: {name}", t.my_status), Action::Status(p)));
        }
        all.push((t.reset_status.to_string(), Action::ResetStatus));
    }
    all.push((t.options.to_string(), Action::Options(0)));
    all.push((
        format!("{}: {}", t.options, t.opt_audio),
        Action::Options(crate::views::options::AUDIO),
    ));
    all.push((
        format!("{}: {}", t.options, t.opt_video),
        Action::Options(crate::views::options::VIDEO),
    ));
    all.push((t.sign_out.to_string(), Action::SignOut));
    let needle = needle.trim().to_lowercase();
    let mut hits: Vec<(String, Action)> = all
        .into_iter()
        .filter(|(l, _)| needle.is_empty() || l.to_lowercase().contains(&needle))
        .collect();
    // People only when something is typed: chat with them.
    if !needle.is_empty() && app.state.capabilities.chat.usable() {
        let mut people: Vec<(String, String)> = app
            .state
            .contacts
            .values()
            .filter(|c| c.display_name().to_lowercase().contains(&needle))
            .map(|c| (c.display_name().to_string(), c.uri.clone()))
            .collect();
        people.sort();
        people.dedup_by(|a, b| a.1 == b.1);
        hits.extend(
            people
                .into_iter()
                .take(SHOWN)
                .map(|(name, uri)| (format!("{}: {name}", t.cmd_chat), Action::Chat(uri))),
        );
    }
    hits.truncate(SHOWN);
    hits
}

/// Runs an entry.
pub(crate) fn run(app: &mut CommsUi, action: Action) {
    match action {
        Action::View(v) => app.set_view(v),
        Action::NewChat => app.new_chat = Some(NewChat::default()),
        Action::Status(p) => app.emit(UiIntent::SetPresence(p)),
        Action::ResetStatus => app.emit(UiIntent::ResetStatus),
        Action::Options(page) => app.open_options(page),
        Action::Mute => app.toggle_mute(),
        Action::HangUp(id) => app.emit(UiIntent::HangUp { id }),
        Action::PushToTalk(on) => {
            app.prefs.push_to_talk = on;
            app.emit(UiIntent::PrefsChanged);
        }
        Action::DataSaver(on) => {
            app.prefs.data_saver = on;
            app.emit(UiIntent::PrefsChanged);
        }
        Action::Chat(uri) => app.chat_with(&uri),
        Action::SignOut => app.emit(UiIntent::SignOut),
    }
}

pub fn show(app: &mut CommsUi, ctx: &egui::Context, pal: &Palette) {
    let Some((mut text, mut chosen)) = app.command_palette.take() else {
        return;
    };
    let t = app.t;
    let hits = entries(app, &text);
    let (up, down, enter, escape) = ctx.input_mut(|i| {
        (
            i.consume_key(egui::Modifiers::NONE, Key::ArrowUp),
            i.consume_key(egui::Modifiers::NONE, Key::ArrowDown),
            i.consume_key(egui::Modifiers::NONE, Key::Enter),
            i.consume_key(egui::Modifiers::NONE, Key::Escape),
        )
    });
    if down {
        chosen = (chosen + 1).min(hits.len().saturating_sub(1));
    }
    if up {
        chosen = chosen.saturating_sub(1);
    }
    let mut run_now = enter
        .then(|| hits.get(chosen).map(|(_, a)| a.clone()))
        .flatten();
    let mut keep = !escape;
    let modal = egui::Modal::new(egui::Id::unique("command-palette")).show(ctx, |ui| {
        ui.set_width(460.0);
        let before = text.clone();
        let field = ui.add(
            egui::TextEdit::singleline(&mut text)
                .hint_text(t.cmd_hint)
                .char_limit(128)
                .desired_width(f32::INFINITY),
        );
        field.request_focus();
        if text != before {
            chosen = 0;
        }
        ui.add_space(6.0);
        if hits.is_empty() {
            ui.label(RichText::new(t.cmd_none).color(pal.muted));
        }
        for (i, (label, action)) in hits.iter().enumerate() {
            let r = ui.add_sized(
                [ui.available_width(), 26.0],
                egui::Button::selectable(i == chosen, RichText::new(label).color(pal.ink)),
            );
            if r.clicked() {
                run_now = Some(action.clone());
            }
        }
        ui.add_space(4.0);
        ui.label(
            RichText::new(t.cmd_keys)
                .size(theme::text::SMALL)
                .color(pal.muted),
        );
    });
    if modal.should_close() {
        keep = false;
    }
    if let Some(a) = run_now {
        run(app, a);
        keep = false;
    }
    if keep {
        app.command_palette = Some((text, chosen));
    }
}
