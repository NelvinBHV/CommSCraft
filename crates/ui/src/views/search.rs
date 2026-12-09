//! The search of the classic layout (`people`): as in the Windows client, the people from the
//! contact list and the address book under one tab, as contact rows.
//!
//! The global search of the modern layout (`results`): only sources that exist – the contact list, this session's conversations
//! by title and by their messages, the Exchange history once loaded (subject and participants),
//! and the server's address book search when it is available. The messages and the history are
//! searched where they already are (MCE-06): nothing is fetched or kept for the search.

use crate::app::{CommsUi, UiIntent};
use crate::model::ConvKey;
use crate::theme::{self, Palette};
use crate::widgets;
use egui::{RichText, Ui};

/// Shortest text that is sent to the address book search.
const MIN_DIRECTORY: usize = 3;
/// Most messages and history entries shown (design).
const MAX_HITS: usize = 50;
/// How long the search text rests before the server is asked (ms).
const SETTLE_MS: u64 = 600;

pub fn results(app: &mut CommsUi, ui: &mut Ui, pal: &Palette) {
    let t = app.t;
    let needle = app.search.trim().to_lowercase();
    ui.horizontal_wrapped(|ui| {
        ui.add_space(8.0);
        ui.label(
            RichText::new(t.search_results)
                .size(theme::text::PANEL_TITLE)
                .family(crate::theme::bold())
                .color(pal.ink),
        );
    });
    ui.horizontal_wrapped(|ui| {
        ui.add_space(8.0);
        ui.label(
            RichText::new(t.search_scope)
                .size(theme::text::SMALL)
                .color(pal.muted),
        );
    });
    ui.add_space(6.0);
    let contacts: Vec<String> = app
        .state
        .contacts
        .values()
        .filter(|c| {
            c.name.to_lowercase().contains(&needle) || c.uri.to_lowercase().contains(&needle)
        })
        .take(50)
        .map(|c| c.uri.clone())
        .collect();
    let convs: Vec<(ConvKey, String)> = app
        .state
        .conversations
        .iter()
        .filter(|c| c.title.to_lowercase().contains(&needle))
        .take(30)
        .map(|c| (c.key, c.title.clone()))
        .collect();
    let hits = app.state.search_messages(&needle, MAX_HITS);
    let history: Option<Vec<crate::model::HistoryEntry>> = match &app.state.history {
        Some(Ok(list)) => Some(
            list.iter()
                .filter(|e| {
                    needle.chars().count() >= 2
                        && (e.subject.to_lowercase().contains(&needle)
                            || e.with.to_lowercase().contains(&needle))
                })
                .take(MAX_HITS)
                .cloned()
                .collect(),
        ),
        _ => None,
    };
    let gate = app.state.capabilities.directory_search.clone();
    ask_directory(app, ui, &needle);
    let directory: Vec<String> = app
        .state
        .search_results
        .iter()
        .filter(|c| !app.state.contacts.contains_key(&c.uri))
        .map(|c| c.uri.clone())
        .collect();
    egui::ScrollArea::vertical()
        .id_salt("search")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.add_space(8.0);
                widgets::section(ui, t.source_contact_list, pal);
            });
            if contacts.is_empty() {
                ui.horizontal_wrapped(|ui| {
                    ui.add_space(8.0);
                    ui.label(RichText::new(t.nothing_found).color(pal.muted));
                });
            }
            for uri in contacts {
                crate::views::main_window::contact_row_of(app, ui, pal, &uri);
            }
            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                ui.add_space(8.0);
                widgets::section(ui, t.conversations, pal);
            });
            if convs.is_empty() {
                ui.horizontal_wrapped(|ui| {
                    ui.add_space(8.0);
                    ui.label(RichText::new(t.nothing_found).color(pal.muted));
                });
            }
            for (k, title) in convs {
                if ui
                    .selectable_label(app.selected_conv == Some(k), &title)
                    .clicked()
                {
                    app.select_conversation(k);
                    app.search.clear();
                }
            }
            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                ui.add_space(8.0);
                widgets::section(ui, t.search_messages, pal);
            });
            if hits.is_empty() {
                ui.horizontal_wrapped(|ui| {
                    ui.add_space(8.0);
                    ui.label(RichText::new(t.nothing_found).color(pal.muted));
                });
            }
            for h in hits {
                let who = h
                    .sender
                    .as_deref()
                    .map_or(t.me_label.to_string(), |s| app.state.name_of(s));
                let when = crate::format::clock(h.at, app.utc_offset);
                let r = ui.add(
                    egui::Button::new(
                        RichText::new(format!("{} · {who} · {when}\n{}", h.title, h.excerpt))
                            .color(pal.ink),
                    )
                    .frame(false)
                    .wrap(),
                );
                if r.clicked() {
                    app.select_conversation(h.conversation);
                    app.search.clear();
                }
            }
            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                ui.add_space(8.0);
                widgets::section(ui, t.search_history, pal);
            });
            match history {
                None => {
                    let online = app.state.connection.is_online();
                    ui.horizontal_wrapped(|ui| {
                        ui.add_space(8.0);
                        if ui
                            .add_enabled(online, egui::Button::new(t.search_history_load).small())
                            .clicked()
                        {
                            app.emit(UiIntent::LoadHistory);
                        }
                    });
                }
                Some(list) if list.is_empty() => {
                    ui.horizontal_wrapped(|ui| {
                        ui.add_space(8.0);
                        ui.label(RichText::new(t.nothing_found).color(pal.muted));
                    });
                }
                Some(list) => {
                    for e in list {
                        let when =
                            e.at.map(|a| crate::format::date(a, app.utc_offset))
                                .unwrap_or_default();
                        let title = if e.with.is_empty() {
                            e.subject.clone()
                        } else {
                            format!("{} – {}", e.with, e.subject)
                        };
                        let r = ui.add(
                            egui::Button::new(
                                RichText::new(format!("{title}  ·  {when}")).color(pal.ink),
                            )
                            .frame(false)
                            .wrap(),
                        );
                        if r.clicked() {
                            app.state.history_open = Some((e.id.clone(), None));
                            app.emit(UiIntent::OpenHistory { id: e.id.clone() });
                        }
                    }
                }
            }
            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                ui.add_space(8.0);
                widgets::section(ui, t.source_directory, pal);
            });
            match &gate {
                crate::model::Gate::Unavailable(r) => {
                    ui.horizontal_wrapped(|ui| {
                        ui.add_space(8.0);
                        ui.label(RichText::new(t.reason(*r)).color(pal.muted));
                    });
                }
                _ if needle.chars().count() < MIN_DIRECTORY => {
                    ui.horizontal_wrapped(|ui| {
                        ui.add_space(8.0);
                        ui.label(RichText::new(t.search_more_letters).color(pal.muted));
                    });
                }
                _ => {
                    if directory.is_empty() {
                        ui.horizontal_wrapped(|ui| {
                            ui.add_space(8.0);
                            ui.label(RichText::new(t.nothing_found).color(pal.muted));
                        });
                    }
                    for uri in directory {
                        crate::views::main_window::contact_row_of(app, ui, pal, &uri);
                    }
                }
            }
            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                ui.add_space(8.0);
                ui.label(
                    RichText::new(t.no_message_search)
                        .size(theme::text::SMALL)
                        .color(pal.muted),
                );
            });
        });
}

/// Asks the server's address book once the text has rested for a moment – not on every key,
/// and not before three characters (fewer would match most of the directory).
fn ask_directory(app: &mut CommsUi, ui: &Ui, needle: &str) {
    let gate = app.state.capabilities.directory_search.clone();
    if gate.usable() && needle.chars().count() >= MIN_DIRECTORY && app.last_search != needle {
        let time = ui.input(|i| i.time);
        let settle = std::time::Duration::from_millis(SETTLE_MS);
        if app.search_pending.0 != needle {
            app.search_pending = (needle.to_string(), time);
            ui.ctx().request_repaint_after(settle);
        } else if (time - app.search_pending.1) * 1000.0 >= SETTLE_MS as f64 {
            app.last_search = needle.to_string();
            app.emit(UiIntent::SearchDirectory {
                text: app.search.trim().to_string(),
            });
        } else {
            ui.ctx().request_repaint_after(settle);
        }
    }
}

/// The classic layout's search, as in the Windows client: one tab "My contacts" with the
/// matching people – the contact list first, then the address book's – as contact rows, or a
/// note that nothing matched.
pub fn people(app: &mut CommsUi, ui: &mut Ui, pal: &Palette) {
    let t = app.t;
    let needle = app.search.trim().to_lowercase();
    ask_directory(app, ui, &needle);
    let mut tab = 0u8;
    crate::views::main_window::sub_tabs(ui, pal, &mut tab, &[(0u8, t.search_my_contacts)]);
    ui.add_space(4.0);
    let mut uris: Vec<String> = app
        .state
        .contacts
        .values()
        .filter(|c| {
            c.name.to_lowercase().contains(&needle) || c.uri.to_lowercase().contains(&needle)
        })
        .take(MAX_HITS)
        .map(|c| c.uri.clone())
        .collect();
    // The address book's answer belongs to the text it was asked for.
    if app.last_search == needle {
        for c in &app.state.search_results {
            if uris.len() >= 2 * MAX_HITS {
                break;
            }
            if !uris.iter().any(|u| u.eq_ignore_ascii_case(&c.uri)) {
                uris.push(c.uri.clone());
            }
        }
    }
    let waiting = app.state.capabilities.directory_search.usable()
        && needle.chars().count() >= MIN_DIRECTORY
        && app.last_search != needle;
    egui::ScrollArea::vertical()
        .id_salt("search")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            if uris.is_empty() && !waiting {
                ui.add_space(6.0);
                ui.horizontal_wrapped(|ui| {
                    ui.add_space(8.0);
                    ui.label(RichText::new(t.search_no_match).color(pal.ink));
                });
            }
            for uri in uris {
                crate::views::main_window::contact_row_of(app, ui, pal, &uri);
            }
        });
}
