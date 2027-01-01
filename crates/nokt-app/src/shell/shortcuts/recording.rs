//! Slint key parsing, interactive shortcut recording, and rebinding mutations.

use super::super::SharedState;
use super::{MAC_STYLE, persist_async, set_status, sync};
use crate::slint_ui::{DarkroomWindow, L10n, Shortcuts};
use nokt_state::shortcut_action_label;
use nokt_types::{KeyChord, KeyCode, ShortcutAction, UiLocale};
use slint::{ComponentHandle, SharedString};
use std::sync::Arc;
use std::sync::atomic::AtomicU64;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ParsedKey {
    ModifierOnly,
    Chord(KeyChord),
    Unsupported,
}

fn parse_slint_key(text: &str, ctrl: bool, meta: bool, shift: bool, alt: bool) -> ParsedKey {
    let mut chars = text.chars();
    let Some(ch) = chars.next() else {
        return ParsedKey::Unsupported;
    };
    if chars.next().is_some() {
        return ParsedKey::Unsupported;
    }
    // Standalone modifier presses emitted by Slint/winit while recording a chord.
    if matches!(ch, '\u{0010}'..='\u{0018}') {
        return ParsedKey::ModifierOnly;
    }
    // Slint already maps macOS Cmd to `control` and leaves Windows Win / macOS Ctrl in `meta`.
    // Reject `meta` chords so OS shortcuts (Win+E / Win+S / Win+G) never hijack Nokt actions.
    if ch == '\u{001b}' || meta {
        return ParsedKey::Unsupported;
    }

    let (key, effective_shift) = match ch {
        '\u{0020}' => (KeyCode::Space, shift),
        '\u{0009}' => (KeyCode::Tab, shift),
        '\u{0019}' => (KeyCode::Tab, true), // Shift+Tab Backtab
        '\u{000a}' => (KeyCode::Return, shift),
        '\u{0008}' => (KeyCode::Backspace, shift),
        '\u{007f}' => (KeyCode::Delete, shift),
        '\u{F700}' => (KeyCode::Up, shift),
        '\u{F701}' => (KeyCode::Down, shift),
        '\u{F702}' => (KeyCode::Left, shift),
        '\u{F703}' => (KeyCode::Right, shift),
        '\u{F704}' => (KeyCode::F1, shift),
        '\u{F705}' => (KeyCode::F2, shift),
        '\u{F706}' => (KeyCode::F3, shift),
        '\u{F707}' => (KeyCode::F4, shift),
        '\u{F708}' => (KeyCode::F5, shift),
        '\u{F709}' => (KeyCode::F6, shift),
        '\u{F70A}' => (KeyCode::F7, shift),
        '\u{F70B}' => (KeyCode::F8, shift),
        '\u{F70C}' => (KeyCode::F9, shift),
        '\u{F70D}' => (KeyCode::F10, shift),
        '\u{F70E}' => (KeyCode::F11, shift),
        '\u{F70F}' => (KeyCode::F12, shift),
        '\u{F727}' => (KeyCode::Insert, shift),
        '\u{F729}' => (KeyCode::Home, shift),
        '\u{F72B}' => (KeyCode::End, shift),
        '\u{F72C}' => (KeyCode::PageUp, shift),
        '\u{F72D}' => (KeyCode::PageDown, shift),
        printable => match KeyCode::from_printable_char(printable) {
            Some(code) => (code, shift),
            None => return ParsedKey::Unsupported,
        },
    };

    ParsedKey::Chord(KeyChord {
        primary: ctrl,
        shift: effective_shift,
        alt,
        key,
    })
}

pub(super) fn bind_recording_callbacks(
    window: &DarkroomWindow,
    state: &SharedState,
    save_seq: &Arc<AtomicU64>,
) {
    let ui = window.global::<Shortcuts>();
    {
        let weak = window.as_weak();
        ui.on_start_recording(move |id| {
            if let Some(app) = weak.upgrade() {
                app.global::<Shortcuts>().set_recording_id(id);
                set_status(&app, "", false);
            }
        });
    }
    {
        let weak = window.as_weak();
        ui.on_cancel_recording(move || {
            if let Some(app) = weak.upgrade() {
                app.global::<Shortcuts>().set_recording_id("".into());
            }
        });
    }
    {
        let weak = window.as_weak();
        let st = Arc::clone(state);
        let seq = Arc::clone(save_seq);
        ui.on_capture_key(move |text, ctrl, meta, shift, alt| {
            let Some(app) = weak.upgrade() else {
                return false;
            };
            let id = app.global::<Shortcuts>().get_recording_id();
            let Some(action) = ShortcutAction::from_id(id.as_str()) else {
                return false;
            };
            let zh = app.global::<L10n>().get_zh();
            let chord = match parse_slint_key(text.as_str(), ctrl, meta, shift, alt) {
                ParsedKey::ModifierOnly => return true,
                ParsedKey::Unsupported => {
                    set_status(
                        &app,
                        if zh {
                            "暂不支持该按键，请使用英文键盘按键或功能键"
                        } else {
                            "Unsupported key; press an ASCII or function key"
                        },
                        true,
                    );
                    return true;
                }
                ParsedKey::Chord(chord) => chord,
            };

            let Ok(mut s) = st.lock() else {
                return false;
            };
            let displaced = s.rebind_shortcut(action, chord);
            let snapshot = s.shortcuts().clone();
            sync(&app, &s);
            drop(s);

            app.global::<Shortcuts>().set_recording_id("".into());
            let key_label = chord.display_label(MAC_STYLE);
            let act_label = shortcut_action_label(action, zh);
            let msg = match displaced {
                Some(prev) => {
                    let prev_label = shortcut_action_label(prev, zh);
                    if zh {
                        format!(
                            "已将「{act_label}」改为 {key_label}，并清除「{prev_label}」的原绑定"
                        )
                    } else {
                        format!(
                            "Bound “{act_label}” to {key_label} (cleared conflict on “{prev_label}”)"
                        )
                    }
                }
                None => {
                    if zh {
                        format!("已将「{act_label}」绑定为 {key_label}")
                    } else {
                        format!("Bound “{act_label}” to {key_label}")
                    }
                }
            };
            set_status(&app, msg, false);
            persist_async(weak.clone(), &seq, snapshot);
            true
        });
    }
    {
        let st = Arc::clone(state);
        ui.on_resolve_key(move |text, ctrl, meta, shift, alt| {
            let ParsedKey::Chord(chord) = parse_slint_key(text.as_str(), ctrl, meta, shift, alt)
            else {
                return SharedString::default();
            };
            st.lock()
                .ok()
                .and_then(|s| s.shortcuts().resolve(chord))
                .map(|action| SharedString::from(action.id()))
                .unwrap_or_default()
        });
    }
}

pub(super) fn bind_mutation_callbacks(
    window: &DarkroomWindow,
    state: &SharedState,
    save_seq: &Arc<AtomicU64>,
) {
    let ui = window.global::<Shortcuts>();
    {
        let weak = window.as_weak();
        let st = Arc::clone(state);
        let seq = Arc::clone(save_seq);
        ui.on_clear_binding(move |id| {
            let Some(app) = weak.upgrade() else { return };
            let Some(action) = ShortcutAction::from_id(id.as_str()) else {
                return;
            };
            app.global::<Shortcuts>().set_recording_id("".into());
            let Ok(mut s) = st.lock() else { return };
            if !s.clear_shortcut(action) {
                return;
            }
            let snapshot = s.shortcuts().clone();
            let zh = s.locale() == UiLocale::ZhCn;
            sync(&app, &s);
            drop(s);
            let label = shortcut_action_label(action, zh);
            set_status(
                &app,
                if zh {
                    format!("已清除「{label}」的快捷键")
                } else {
                    format!("Cleared shortcut for “{label}”")
                },
                false,
            );
            persist_async(weak.clone(), &seq, snapshot);
        });
    }
    {
        let weak = window.as_weak();
        let st = Arc::clone(state);
        let seq = Arc::clone(save_seq);
        ui.on_reset_binding(move |id| {
            let Some(app) = weak.upgrade() else { return };
            let Some(action) = ShortcutAction::from_id(id.as_str()) else {
                return;
            };
            app.global::<Shortcuts>().set_recording_id("".into());
            let Ok(mut s) = st.lock() else { return };
            let displaced = s.reset_shortcut(action);
            let snapshot = s.shortcuts().clone();
            let zh = s.locale() == UiLocale::ZhCn;
            sync(&app, &s);
            drop(s);
            let label = shortcut_action_label(action, zh);
            let msg = match displaced {
                Some(prev) => {
                    let prev_label = shortcut_action_label(prev, zh);
                    if zh {
                        format!("已恢复「{label}」默认键位，并清除「{prev_label}」的冲突绑定")
                    } else {
                        format!(
                            "Restored default for “{label}” (cleared conflict on “{prev_label}”)"
                        )
                    }
                }
                None => {
                    if zh {
                        format!("已恢复「{label}」默认键位")
                    } else {
                        format!("Restored default for “{label}”")
                    }
                }
            };
            set_status(&app, msg, false);
            persist_async(weak.clone(), &seq, snapshot);
        });
    }
    {
        let weak = window.as_weak();
        let st = Arc::clone(state);
        let seq = Arc::clone(save_seq);
        ui.on_reset_all_bindings(move || {
            let Some(app) = weak.upgrade() else { return };
            app.global::<Shortcuts>().set_recording_id("".into());
            let Ok(mut s) = st.lock() else { return };
            if !s.reset_all_shortcuts() {
                return;
            }
            let snapshot = s.shortcuts().clone();
            let zh = s.locale() == UiLocale::ZhCn;
            sync(&app, &s);
            drop(s);
            set_status(
                &app,
                if zh {
                    "已将全部快捷键恢复为默认设置"
                } else {
                    "Restored all default shortcuts"
                },
                false,
            );
            persist_async(weak.clone(), &seq, snapshot);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_slint_special_modifier_and_printable_keys() {
        assert_eq!(
            parse_slint_key("\u{0011}", true, false, false, false),
            ParsedKey::ModifierOnly
        );
        assert_eq!(
            parse_slint_key("\u{001b}", false, false, false, false),
            ParsedKey::Unsupported
        );
        assert_eq!(
            parse_slint_key("O", true, false, true, false),
            ParsedKey::Chord(KeyChord::primary_shift(KeyCode::Char('o')))
        );
        assert_eq!(
            parse_slint_key("\u{0019}", false, false, false, false),
            ParsedKey::Chord(KeyChord {
                primary: false,
                shift: true,
                alt: false,
                key: KeyCode::Tab,
            })
        );
        assert_eq!(
            parse_slint_key("\u{F702}", false, false, false, false),
            ParsedKey::Chord(KeyChord::plain(KeyCode::Left))
        );
        assert_eq!(
            parse_slint_key("\\", false, false, false, false),
            ParsedKey::Chord(KeyChord::plain(KeyCode::Char('\\')))
        );
        // Windows Win+E / Win+G (`meta = true`) must not trigger app shortcuts.
        assert_eq!(
            parse_slint_key("e", false, true, false, false),
            ParsedKey::Unsupported
        );
        // CapsLock produces uppercase with `shift = false`; still resolves to plain lowercase key.
        assert_eq!(
            parse_slint_key("G", false, false, false, false),
            ParsedKey::Chord(KeyChord::plain(KeyCode::Char('g')))
        );
    }
}
