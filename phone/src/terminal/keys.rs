//! One native input per live shell. The field never contains shell history.

use std::{sync::Arc, time::Duration};

use nsh_base::{alert_dialog, button, theme};
use nsh_core::element::input;
use nsh_core::platform::Os;
use nsh_core::prelude::*;
use rho_mobile_core::Terminal;

use crate::design::{BODY, Icon, ROW, SIBLING, chat_fill, icon, ink};

#[derive(Clone, Copy)]
struct Keys {
    shell: Stored<Arc<Terminal>>,
    ctrl: Signal<bool>,
    composing: Signal<bool>,
}

pub(super) fn keyboard(
    shell: Arc<Terminal>,
    focused: Signal<bool>,
    preedit: Signal<String>,
    attached: Signal<bool>,
    connection: impl Fn() -> Option<&'static str> + Copy + 'static,
) -> impl IntoElement {
    let keys = Keys {
        shell: stored(shell),
        ctrl: signal(false),
        composing: signal(false),
    };
    let editor = element_ref();
    let composition = stored(None);
    effect(move || {
        if !attached.get() {
            keys.ctrl.set(false);
            preedit.set(String::new());
        }
    });
    let value = signal(String::new());
    effect(move || {
        if focused.get() {
            editor.focus();
        } else {
            editor.blur();
            keys.ctrl.set(false);
            keys.composing.set(false);
            preedit.set(String::new());
        }
    });
    effect(move || {
        if focused.get() && !keys.composing.get() {
            keys.bind_hardware();
        }
    });

    // First echo the committed edit, then clear the controlled field in a
    // separate turn. A new edit or a composition cancels the pending reset.
    effect(move || {
        if !keys.composing.get() && !value.with(String::is_empty) {
            set_timeout(Duration::ZERO, move || value.set(String::new()));
        }
    });

    view()
        .flex_shrink_0()
        .child(
            input()
                .test_id("terminal-input")
                .element_ref(&editor)
                .absolute()
                .size(px(1.0))
                .pointer_events(PointerEvents::None)
                .caret(false)
                .text_color(AdaptiveColor::from(rgba(0)))
                .auto_correct(false)
                .auto_capitalize(AutoCapitalize::None)
                .submit_behavior(SubmitBehavior::Submit)
                .on_focus(move || focused.set(true))
                .on_blur(move || focused.set(false))
                .on_composition_change(move |edit: &Composition| {
                    if edit.composing && !keys.composing.get_untracked() {
                        composition.replace(keys.shell.get().writer());
                    } else if !edit.composing {
                        composition.replace(None);
                    }
                    keys.composing.set(edit.composing);
                    if attached.get_untracked() {
                        preedit.set(edit.text.clone());
                    }
                })
                // NSH reports a commit before composition ends. KeyPress, by
                // contrast, also sees the individual edits of the marked text.
                .value(value)
                .on_change(move |text: &str| {
                    value.with_untracked(|previous| {
                        if attached.get_untracked() && !previous.starts_with(text) {
                            let typed = text.strip_prefix(previous).unwrap_or(text);
                            if keys.composing.get_untracked() {
                                composition.with(|writer| {
                                    if let Some(write) = writer.as_ref() {
                                        keys.type_text(typed, write);
                                    }
                                });
                            } else {
                                keys.type_text(typed, |bytes| keys.shell.get().write(bytes));
                            }
                        }
                    });
                    value.set(text.to_owned());
                })
                .on_key_press(move |key: &str| {
                    if key == "Backspace" {
                        keys.send(b"\x7f");
                    }
                })
                .on_submit(move |_: &str| keys.send(b"\r"))
                .paste_behavior(PasteBehavior::Report)
                .paste_max_size(0)
                .on_paste(move |event: &PasteEvent| {
                    keys.paste(std::future::ready(event.text.clone()));
                }),
        )
        .child(when(
            move || focused.get() || !attached.get() && connection().is_some(),
            move || {
                view()
                    .px(SIBLING)
                    .pb(SIBLING)
                    .bg(|| theme().background)
                    // Without the keyboard it covers the last lines: the grid
                    // keeps its size.
                    .style_when(
                        move || !focused.get(),
                        |s| s.absolute().bottom_0().left_0().right_0(),
                    )
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .h(BAR)
                            .rounded(BAR * 0.5)
                            .test_id("terminal-bar")
                            // Until the shell is back on a link that is, it
                            // has nothing to show: it only keeps its room.
                            .bg(move || {
                                if attached.get() || connection().is_some() {
                                    chat_fill()
                                } else {
                                    AdaptiveColor::TRANSPARENT
                                }
                            })
                            .child(when(attached, move || keys.row()).otherwise(move || {
                                view().flex_grow(KEYS).basis(px(0.)).px(ROW).child(
                                    text(move || connection().unwrap_or_default())
                                        .text_size(BODY)
                                        .line_height(LINE)
                                        .max_font_size_multiplier(BAR / LINE)
                                        .text_color(ink)
                                        .text_center()
                                        .number_of_lines(1),
                                )
                            }))
                            .child(when(super::typing_sideways, move || {
                                key("Hide keyboard")
                                    .on_press(move || focused.set(false))
                                    .child(icon(Icon::Open, 20., ink))
                            })),
                    )
            },
        ))
}

/// The height of the bar of keys.
const BAR: Points = px(48.);
/// The height of a line of its words.
const LINE: Points = px(22.);

/// One key of the bar. It leaves the keyboard open.
fn key(name: &'static str) -> nsh_base::ButtonElement {
    button()
        .focusable(false)
        .flex_1()
        .h(px(44.))
        .items_center()
        .justify_center()
        .accessibility_label(name)
}

impl Keys {
    fn send(self, bytes: &[u8]) {
        if !self.composing.get_untracked() {
            self.ctrl.set(false);
            self.shell.get().write(bytes);
        }
    }

    fn type_text(self, text: &str, write: impl Fn(&[u8])) {
        if !self.ctrl.get_untracked() {
            write(text.as_bytes());
            return;
        }
        self.ctrl.set(false);
        let mut bytes = text.as_bytes().to_vec();
        bytes[0] = match bytes[0] {
            b' ' | b'2' => 0,
            b'@'..=b'_' | b'a'..=b'z' => bytes[0] & 0x1f,
            b'?' => 0x7f,
            other => other,
        };
        write(&bytes);
    }

    fn paste(self, text: impl Future<Output = String> + 'static) {
        let Some(write) = self.shell.get().writer() else {
            return;
        };
        spawn(async move {
            let text = text.await;
            if text.is_empty() || self.composing.get_untracked() {
                return;
            }
            let shell = self.shell.get();
            let bracketed = shell.bracketed_paste();
            if text.contains(['\r', '\n']) && !bracketed {
                let answer = alert_dialog()
                    .title("Paste multiple lines?")
                    .description("This may run commands immediately.")
                    .cancel("cancel", "Cancel")
                    .action("paste", "Paste")
                    .show()
                    .await;
                if !answer.is_ok_and(|r| r.action.as_deref() == Some("paste")) {
                    return;
                }
            }
            self.ctrl.set(false);
            if bracketed {
                write(
                    format!("\x1b[200~{}\x1b[201~", text.replace(['\x1b', '\x03'], "")).as_bytes(),
                );
            } else {
                write(text.replace("\r\n", "\r").replace('\n', "\r").as_bytes());
            }
        });
    }

    fn arrow(self, code: u8, modifier: Option<u8>) {
        self.arrow_to(code, modifier, |bytes| self.send(bytes));
    }

    fn arrow_to(self, code: u8, modifier: Option<u8>, send: impl Fn(&[u8])) {
        let modifier = modifier.or_else(|| self.ctrl.get_untracked().then_some(b'5'));
        if let Some(modifier) = modifier {
            send(&[0x1b, b'[', b'1', b';', modifier, code]);
        } else {
            let prefix = if self.shell.get().application_cursor() {
                b'O'
            } else {
                b'['
            };
            send(&[0x1b, prefix, code]);
        }
    }

    fn bind_hardware(self) {
        let options = KeyOptions {
            when: nsh_core::keymap::When::Always,
            repeat: true,
            ..Default::default()
        };
        for (key, bytes) in [
            ("escape", &b"\x1b"[..]),
            ("tab", b"\t"),
            ("shift+tab", b"\x1b[Z"),
            ("ctrl+space", b"\0"),
            ("ctrl+[", b"\x1b"),
            ("ctrl+\\", b"\x1c"),
            ("ctrl+]", b"\x1d"),
            ("alt+backspace", b"\x1b\x7f"),
        ] {
            on_key_with(key, options, move |_| self.send(bytes));
        }
        for byte in b'a'..=b'z' {
            let letter = char::from(byte);
            if letter != 'q' || matches!(os(), Os::Ios | Os::MacOs) {
                on_key_with(&format!("ctrl+{letter}"), options, move |_| {
                    self.send(&[byte & 0x1f]);
                });
            }
            // Leave the US Option dead keys to UIKit: the first stroke
            // starts composition before there is marked text to guard it.
            if !matches!(letter, 'e' | 'i' | 'n' | 'u') {
                on_key_with(&format!("alt+{letter}"), options, move |_| {
                    self.send(&[0x1b, byte]);
                });
            }
        }
        for (name, code, _) in ARROWS {
            for (prefix, modifier) in [("", None), ("ctrl+", Some(b'5')), ("alt+", Some(b'3'))] {
                on_key_with(&format!("{prefix}{name}"), options, move |_| {
                    self.arrow(code, modifier);
                });
            }
        }
    }

    fn row(self) -> impl IntoElement {
        let mut row = view()
            .test_id("terminal-keys")
            .flex_grow(KEYS)
            .basis(px(0.))
            .flex_row();
        for label in ["Esc", "Tab", "Ctrl"] {
            let armed = move || label == "Ctrl" && self.ctrl.get();
            row = row.child(
                key(label)
                    .selected(armed)
                    .on_press(move || match label {
                        "Esc" => self.send(b"\x1b"),
                        "Tab" => self.send(b"\t"),
                        _ => self.ctrl.update(|held| *held = !*held),
                    })
                    .child(
                        text(label)
                            .flex_shrink_0()
                            .text_size(BODY)
                            .line_height(LINE)
                            .max_font_size_multiplier(1.1)
                            .font_weight(FontWeight::MEDIUM)
                            .py(px(5.))
                            .px(px(7.))
                            .rounded(px(9.))
                            .bg(move || {
                                if armed() {
                                    ink()
                                } else {
                                    AdaptiveColor::TRANSPARENT
                                }
                            })
                            .text_color(move || if armed() { theme().background } else { ink() }),
                    ),
            );
        }
        for (name, code, angle) in ARROWS {
            row = row.child(self.arrow_button(name, code, angle));
        }
        row.child(
            key("Paste")
                .on_press(move || self.paste(clipboard_text()))
                .child(icon(Icon::Paste, 20., ink)),
        )
    }

    fn arrow_button(self, name: &'static str, code: u8, angle: f32) -> impl IntoElement {
        let repeat = stored(None::<Spawned<()>>);
        let pressed = stored(false);
        key(name)
            .on_press_down(move || {
                pressed.replace(true);
                let Some(write) = self.shell.get().writer() else {
                    return;
                };
                self.arrow(code, None);
                if let Some(task) = repeat.replace(None) {
                    task.cancel();
                }
                repeat.replace(Some(spawn(async move {
                    // Match NSH's hardware repeat on iOS.
                    timer(Duration::from_millis(400)).await;
                    loop {
                        if !self.composing.get_untracked() {
                            self.arrow_to(code, None, &write);
                        }
                        timer(Duration::from_millis(100)).await;
                    }
                })));
            })
            .on_press_up(move || {
                if let Some(task) = repeat.replace(None) {
                    task.cancel();
                }
            })
            .on_press(move || {
                // Accessibility activation has no preceding press down.
                if !pressed.replace(false) {
                    self.arrow(code, None);
                }
            })
            .child(
                image(asset!("icons/arrow-up.svg"))
                    .size(px(20.0))
                    .rotate(deg(angle))
                    .tint_color(ink),
            )
    }
}

/// The keys of [`Keys::row`], each as wide as the one to hide the keyboard.
const KEYS: f32 = 8.;

const ARROWS: [(&str, u8, f32); 4] = [
    ("left", b'D', -90.0),
    ("up", b'A', 0.0),
    ("down", b'B', 180.0),
    ("right", b'C', 90.0),
];
