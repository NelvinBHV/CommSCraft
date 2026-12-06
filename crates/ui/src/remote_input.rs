//! Mouse and keyboard over a screen shared with us, as input for the sharer ([MS-RDPEMC]
//! control, [MS-RDPBCGR] §2.2.8.1.2 fast-path input).
//!
//! Typed characters go as Unicode (the sharer's keyboard layout does not matter); keys without
//! a character, and every key while Ctrl or Alt is held (shortcuts such as Ctrl+C), go as scan
//! codes of set 1 (the PC/AT keyboard's "make" codes; E0 keys are marked extended).

use crate::model::{RemoteButton, RemoteInput};

/// Scan code (set 1) of a key, and whether it is an E0 ("extended") key.
pub fn scancode(key: egui::Key) -> Option<(u8, bool)> {
    use egui::Key as K;
    let plain = |c: u8| Some((c, false));
    let ext = |c: u8| Some((c, true));
    match key {
        K::Escape => plain(0x01),
        K::Num1 => plain(0x02),
        K::Num2 => plain(0x03),
        K::Num3 => plain(0x04),
        K::Num4 => plain(0x05),
        K::Num5 => plain(0x06),
        K::Num6 => plain(0x07),
        K::Num7 => plain(0x08),
        K::Num8 => plain(0x09),
        K::Num9 => plain(0x0A),
        K::Num0 => plain(0x0B),
        K::Minus => plain(0x0C),
        K::Equals => plain(0x0D),
        K::Backspace => plain(0x0E),
        K::Tab => plain(0x0F),
        K::Q => plain(0x10),
        K::W => plain(0x11),
        K::E => plain(0x12),
        K::R => plain(0x13),
        K::T => plain(0x14),
        K::Y => plain(0x15),
        K::U => plain(0x16),
        K::I => plain(0x17),
        K::O => plain(0x18),
        K::P => plain(0x19),
        K::OpenBracket => plain(0x1A),
        K::CloseBracket => plain(0x1B),
        K::Enter => plain(0x1C),
        K::A => plain(0x1E),
        K::S => plain(0x1F),
        K::D => plain(0x20),
        K::F => plain(0x21),
        K::G => plain(0x22),
        K::H => plain(0x23),
        K::J => plain(0x24),
        K::K => plain(0x25),
        K::L => plain(0x26),
        K::Semicolon => plain(0x27),
        K::Quote => plain(0x28),
        K::Backtick => plain(0x29),
        K::Backslash => plain(0x2B),
        K::Z => plain(0x2C),
        K::X => plain(0x2D),
        K::C => plain(0x2E),
        K::V => plain(0x2F),
        K::B => plain(0x30),
        K::N => plain(0x31),
        K::M => plain(0x32),
        K::Comma => plain(0x33),
        K::Period => plain(0x34),
        K::Slash => plain(0x35),
        K::Space => plain(0x39),
        K::F1 => plain(0x3B),
        K::F2 => plain(0x3C),
        K::F3 => plain(0x3D),
        K::F4 => plain(0x3E),
        K::F5 => plain(0x3F),
        K::F6 => plain(0x40),
        K::F7 => plain(0x41),
        K::F8 => plain(0x42),
        K::F9 => plain(0x43),
        K::F10 => plain(0x44),
        K::F11 => plain(0x57),
        K::F12 => plain(0x58),
        K::Home => ext(0x47),
        K::ArrowUp => ext(0x48),
        K::PageUp => ext(0x49),
        K::ArrowLeft => ext(0x4B),
        K::ArrowRight => ext(0x4D),
        K::End => ext(0x4F),
        K::ArrowDown => ext(0x50),
        K::PageDown => ext(0x51),
        K::Insert => ext(0x52),
        K::Delete => ext(0x53),
        _ => None,
    }
}

/// Left Ctrl, left Shift, left Alt (set 1).
const CTRL: u8 = 0x1D;
const SHIFT: u8 = 0x2A;
const ALT: u8 = 0x38;

/// A position over the picture as a fraction in units of 1/65 535.
fn fraction(v: f32, min: f32, size: f32) -> u16 {
    if size <= 0.0 || !v.is_finite() {
        return 0;
    }
    let f = ((v - min) / size).clamp(0.0, 1.0);
    // In range by the clamp; `as` saturates in any case.
    (f * f32::from(u16::MAX)).round() as u16
}

/// Whether a key event is sent as scan code: keys without a character always, others while
/// Ctrl or Alt is held (the character comes as a text event otherwise).
fn as_scancode(key: egui::Key, m: egui::Modifiers) -> bool {
    let has_char = key.symbol_or_name().chars().count() == 1 || key == egui::Key::Space;
    !has_char || m.ctrl || m.alt || m.command
}

/// What is held down at the sharer: the modifiers and the keys sent as scan codes, so each is
/// released again (also when the focus leaves or control ends).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Held {
    mods: egui::Modifiers,
    keys: Vec<(u8, bool)>,
}

/// Most keys held at once (design).
const MAX_HELD: usize = 16;

/// The sharer's input from egui's events over the picture `shown`: the pointer only inside
/// it, the keyboard while `keys` (the picture has the focus). `held` is brought up to date.
pub fn collect(
    events: &[egui::Event],
    shown: egui::Rect,
    keys: bool,
    held: &mut Held,
) -> Vec<RemoteInput> {
    let mut out = Vec::new();
    let at = |p: egui::Pos2| {
        (
            fraction(p.x, shown.min.x, shown.width()),
            fraction(p.y, shown.min.y, shown.height()),
        )
    };
    let mut last = None;
    for e in events {
        match e {
            egui::Event::PointerMoved(p) if shown.contains(*p) => {
                let (x, y) = at(*p);
                last = Some(*p);
                out.push(RemoteInput::Move { x, y });
            }
            egui::Event::PointerButton {
                pos,
                button,
                pressed,
                ..
            } if shown.contains(*pos) || !pressed => {
                let button = match button {
                    egui::PointerButton::Primary => RemoteButton::Left,
                    egui::PointerButton::Secondary => RemoteButton::Right,
                    egui::PointerButton::Middle => RemoteButton::Middle,
                    _ => continue,
                };
                let (x, y) = at(*pos);
                out.push(RemoteInput::Button {
                    x,
                    y,
                    button,
                    down: *pressed,
                });
            }
            egui::Event::MouseWheel { delta, .. } => {
                let Some(p) = last else { continue };
                let notches = delta.y.clamp(-2.0, 2.0);
                if notches != 0.0 {
                    let (x, y) = at(p);
                    out.push(RemoteInput::Wheel {
                        x,
                        y,
                        delta: (notches * 120.0).round() as i16,
                    });
                }
            }
            egui::Event::Key {
                key,
                pressed,
                modifiers,
                ..
            } if keys => {
                let Some((code, extended)) = scancode(*key) else {
                    sync_modifiers(*modifiers, &mut held.mods, &mut out);
                    continue;
                };
                if !*pressed {
                    // Released: sent if it went down as scan code, whatever the modifiers now.
                    if let Some(i) = held.keys.iter().position(|k| *k == (code, extended)) {
                        held.keys.remove(i);
                        out.push(RemoteInput::Key {
                            scancode: code,
                            extended,
                            down: false,
                        });
                    }
                    sync_modifiers(*modifiers, &mut held.mods, &mut out);
                    continue;
                }
                sync_modifiers(*modifiers, &mut held.mods, &mut out);
                if as_scancode(*key, *modifiers) && held.keys.len() < MAX_HELD {
                    if !held.keys.contains(&(code, extended)) {
                        held.keys.push((code, extended));
                    }
                    out.push(RemoteInput::Key {
                        scancode: code,
                        extended,
                        down: true,
                    });
                }
            }
            egui::Event::Text(text) if keys => {
                for unit in text.encode_utf16() {
                    out.push(RemoteInput::Unicode { unit, down: true });
                    out.push(RemoteInput::Unicode { unit, down: false });
                }
            }
            _ => {}
        }
    }
    out
}

/// Ctrl, Shift and Alt pressed or released since the last event.
fn sync_modifiers(now: egui::Modifiers, sent: &mut egui::Modifiers, out: &mut Vec<RemoteInput>) {
    let pairs = [
        (now.ctrl, sent.ctrl, CTRL),
        (now.shift, sent.shift, SHIFT),
        (now.alt, sent.alt, ALT),
    ];
    for (on, was, scancode) in pairs {
        if on != was {
            out.push(RemoteInput::Key {
                scancode,
                extended: false,
                down: on,
            });
        }
    }
    sent.ctrl = now.ctrl;
    sent.shift = now.shift;
    sent.alt = now.alt;
}

/// Releases every key and modifier still held at the sharer (when control ends or the focus
/// leaves).
pub fn release(held: &mut Held) -> Vec<RemoteInput> {
    let mut out: Vec<RemoteInput> = std::mem::take(&mut held.keys)
        .into_iter()
        .map(|(scancode, extended)| RemoteInput::Key {
            scancode,
            extended,
            down: false,
        })
        .collect();
    sync_modifiers(egui::Modifiers::NONE, &mut held.mods, &mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect() -> egui::Rect {
        egui::Rect::from_min_size(egui::pos2(100.0, 50.0), egui::vec2(200.0, 100.0))
    }

    /// Pointer inside the picture maps to fractions; outside it is not sent.
    #[test]
    fn the_pointer_maps_onto_the_picture() {
        let mut m = Held::default();
        let ev = [
            egui::Event::PointerMoved(egui::pos2(200.0, 100.0)),
            egui::Event::PointerMoved(egui::pos2(10.0, 10.0)),
            egui::Event::PointerButton {
                pos: egui::pos2(300.0, 150.0),
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
        ];
        let out = collect(&ev, rect(), false, &mut m);
        assert_eq!(
            out,
            vec![
                RemoteInput::Move { x: 32768, y: 32768 },
                RemoteInput::Button {
                    x: 65535,
                    y: 65535,
                    button: RemoteButton::Left,
                    down: true
                }
            ]
        );
    }

    /// Typed text goes as Unicode; Ctrl+C as Ctrl and the C key's scan code; keys only with
    /// the focus.
    #[test]
    fn typing_and_shortcuts() {
        let mut m = Held::default();
        let key = |key, pressed, modifiers| egui::Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers,
        };
        let ev = [
            egui::Event::Text("ä".into()),
            key(egui::Key::A, true, egui::Modifiers::NONE),
            key(egui::Key::C, true, egui::Modifiers::CTRL),
            key(egui::Key::Enter, true, egui::Modifiers::NONE),
        ];
        assert!(collect(&ev, rect(), false, &mut m).is_empty());
        let out = collect(&ev, rect(), true, &mut m);
        assert_eq!(
            out,
            vec![
                RemoteInput::Unicode {
                    unit: 0xE4,
                    down: true
                },
                RemoteInput::Unicode {
                    unit: 0xE4,
                    down: false
                },
                RemoteInput::Key {
                    scancode: CTRL,
                    extended: false,
                    down: true
                },
                RemoteInput::Key {
                    scancode: 0x2E,
                    extended: false,
                    down: true
                },
                RemoteInput::Key {
                    scancode: CTRL,
                    extended: false,
                    down: false
                },
                RemoteInput::Key {
                    scancode: 0x1C,
                    extended: false,
                    down: true
                },
            ]
        );
        // C and Enter were not released: they are now.
        assert_eq!(
            release(&mut m),
            vec![
                RemoteInput::Key {
                    scancode: 0x2E,
                    extended: false,
                    down: false
                },
                RemoteInput::Key {
                    scancode: 0x1C,
                    extended: false,
                    down: false
                },
            ]
        );
        assert!(release(&mut m).is_empty());
    }

    /// Ctrl let go before C: C is still released at the sharer (no stuck key).
    #[test]
    fn a_key_is_released_after_its_modifier() {
        let mut m = Held::default();
        let key = |key, pressed, modifiers| egui::Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers,
        };
        let ev = [
            key(egui::Key::C, true, egui::Modifiers::CTRL),
            key(egui::Key::C, false, egui::Modifiers::NONE),
        ];
        let out = collect(&ev, rect(), true, &mut m);
        assert_eq!(
            out,
            vec![
                RemoteInput::Key {
                    scancode: CTRL,
                    extended: false,
                    down: true
                },
                RemoteInput::Key {
                    scancode: 0x2E,
                    extended: false,
                    down: true
                },
                RemoteInput::Key {
                    scancode: 0x2E,
                    extended: false,
                    down: false
                },
                RemoteInput::Key {
                    scancode: CTRL,
                    extended: false,
                    down: false
                },
            ]
        );
        assert!(release(&mut m).is_empty());
    }

    /// The E0 keys are marked extended.
    #[test]
    fn arrow_keys_are_extended() {
        assert_eq!(scancode(egui::Key::ArrowLeft), Some((0x4B, true)));
        assert_eq!(scancode(egui::Key::Delete), Some((0x53, true)));
        assert_eq!(scancode(egui::Key::Escape), Some((0x01, false)));
    }
}
