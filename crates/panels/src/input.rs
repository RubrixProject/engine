//! Input shared by desktop tools. Applications handle files and close themselves.
use egui::{Context, CursorIcon, Event, ImeEvent, Key, Modifiers, MouseWheelUnit, PointerButton, pos2, vec2};
use window::tool::{self, Button, Held, Pointer};
/// What the window has said so far.
#[derive(Default)]
pub struct Ears {
    held: Held,
    pub focus: bool,
    composing: bool,
}

impl Ears {
    pub fn focused() -> Self {
        Self { focus: true, ..Self::default() }
    }
    pub fn hear(
        &mut self,
        context: &Context,
        event: &tool::Event,
        scale: f32,
        paste: &impl Fn() -> Option<String>,
        all: &mut Vec<Event>,
    ) {
        let modifiers = modifiers(self.held);
        match event {
            tool::Event::Pointer(x, y) => {
                all.push(Event::PointerMoved(pos2(*x as f32 / scale, *y as f32 / scale)));
            }
            tool::Event::PointerGone => all.push(Event::PointerGone),
            tool::Event::Motion(right, down) => all.push(Event::MouseMoved(vec2(*right as f32, *down as f32))),
            tool::Event::Button { button, down } => {
                // While the mouse is held, the pointer has not moved since.
                let pos = all.iter().rev().find_map(|e| if let Event::PointerMoved(p) = e { Some(*p) } else { None });
                let Some(pos) = pos.or_else(|| context.input(|i| i.pointer.latest_pos())) else { return };
                let button = match button {
                    Button::Left => PointerButton::Primary,
                    Button::Right => PointerButton::Secondary,
                    Button::Middle => PointerButton::Middle,
                    Button::Back => PointerButton::Extra1,
                    Button::Forward => PointerButton::Extra2,
                };
                all.push(Event::PointerButton { pos, button, pressed: *down, modifiers });
            }
            tool::Event::Wheel { lines, by } => {
                let by = vec2(by.0 as f32, by.1 as f32);
                all.push(Event::MouseWheel {
                    unit: if *lines { MouseWheelUnit::Line } else { MouseWheelUnit::Point },
                    delta: if *lines { by } else { by / scale },
                    phase: egui::TouchPhase::Move,
                    source: egui::MouseWheelSource::Unknown,
                    modifiers,
                });
            }
            tool::Event::Key { label, place, down, repeated } => {
                let physical = place.as_deref().and_then(key_at);
                // On keyboards with other letters, the place of the key decides.
                let Some(key) = label.as_deref().and_then(key_named).or(physical) else { return };
                if *down && modifiers.command && !modifiers.alt {
                    match key {
                        Key::C => return all.push(Event::Copy),
                        Key::X => return all.push(Event::Cut),
                        // Objects are not in there, but whoever pastes them presses the same keys.
                        Key::V => return all.push(Event::Paste(paste().unwrap_or_default())),
                        _ => {}
                    }
                }
                all.push(Event::Key { key, physical_key: physical, pressed: *down, repeat: *repeated, modifiers });
            }
            tool::Event::Text(text) => {
                if std::mem::take(&mut self.composing) {
                    all.push(Event::Ime(ImeEvent::Commit(text.clone())));
                } else if !(modifiers.command && !modifiers.alt) && !text.chars().any(char::is_control) {
                    all.push(Event::Text(text.clone()));
                }
            }
            tool::Event::Composing(text) => {
                self.composing = !text.is_empty();
                all.push(Event::Ime(ImeEvent::Preedit { text: text.clone(), active_range_chars: None }));
            }
            tool::Event::Held(held) => {
                self.held = *held;
                all.push(Event::ModifiersChanged(self::modifiers(*held)));
            }
            tool::Event::Focus(focus) => {
                self.focus = *focus;
                if !focus {
                    self.held = Held::default();
                }
                all.push(Event::WindowFocused(*focus));
            }

            tool::Event::FilesAbove(_) | tool::Event::Files(_) | tool::Event::Close => {}
        }
    }
}
fn modifiers(held: Held) -> Modifiers {
    Modifiers { alt: held.alt, ctrl: held.ctrl, shift: held.shift, mac_cmd: false, command: held.ctrl }
}

/// A key by what stands on it.
fn key_named(label: &str) -> Option<Key> {
    let mut letters = label.chars();
    if let (Some(letter), None) = (letters.next(), letters.next()) {
        return Key::from_name(&letter.to_ascii_uppercase().to_string());
    }
    Key::from_name(label)
}

/// A key by its place on an American keyboard: `KeyA`, `Digit1`, `NumpadEnter`.
fn key_at(place: &str) -> Option<Key> {
    let name = place
        .strip_prefix("Key")
        .or_else(|| place.strip_prefix("Digit"))
        .or_else(|| place.strip_prefix("Numpad"))
        .unwrap_or(place);
    match name {
        "Equal" => Some(Key::Equals),
        "Add" => Some(Key::Plus),
        "Subtract" => Some(Key::Minus),
        "Decimal" => Some(Key::Period),
        name => Key::from_name(name),
    }
}

pub fn pointer(icon: CursorIcon) -> Pointer {
    match icon {
        CursorIcon::None => Pointer::Hidden,
        CursorIcon::PointingHand => Pointer::Hand,
        CursorIcon::Text | CursorIcon::VerticalText => Pointer::Text,
        CursorIcon::Crosshair | CursorIcon::Cell => Pointer::Cross,
        CursorIcon::Move | CursorIcon::AllScroll => Pointer::Move,
        CursorIcon::Grab => Pointer::Grab,
        CursorIcon::Grabbing => Pointer::Grabbing,
        CursorIcon::ResizeHorizontal | CursorIcon::ResizeColumn | CursorIcon::ResizeEast | CursorIcon::ResizeWest => {
            Pointer::AcrossWidth
        }
        CursorIcon::ResizeVertical | CursorIcon::ResizeRow | CursorIcon::ResizeNorth | CursorIcon::ResizeSouth => {
            Pointer::AcrossHeight
        }
        CursorIcon::ResizeNwSe | CursorIcon::ResizeNorthWest | CursorIcon::ResizeSouthEast => Pointer::Falling,
        CursorIcon::ResizeNeSw | CursorIcon::ResizeNorthEast | CursorIcon::ResizeSouthWest => Pointer::Rising,
        CursorIcon::NotAllowed | CursorIcon::NoDrop => Pointer::No,
        CursorIcon::Wait | CursorIcon::Progress => Pointer::Wait,
        _ => Pointer::Arrow,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_known_by_letter_and_by_place() {
        assert_eq!(
            [key_named("z"), key_named("Enter"), key_named("ArrowUp")],
            [Some(Key::Z), Some(Key::Enter), Some(Key::ArrowUp)]
        );
        assert_eq!(
            [key_named("1"), key_named(","), key_named("+")],
            [Some(Key::Num1), Some(Key::Comma), Some(Key::Plus)]
        );
        assert_eq!(
            [key_named("F12"), key_named("Delete"), key_named("PageDown")],
            [Some(Key::F12), Some(Key::Delete), Some(Key::PageDown)]
        );
        assert_eq!(
            [key_at("KeyY"), key_at("Digit3"), key_at("Numpad7")],
            [Some(Key::Y), Some(Key::Num3), Some(Key::Num7)]
        );
        assert_eq!(
            [key_at("NumpadEnter"), key_at("Minus"), key_at("Equal")],
            [Some(Key::Enter), Some(Key::Minus), Some(Key::Equals)]
        );
        // A Russian keyboard has no Latin letters, but its keys are at the same places.
        assert_eq!((key_named("\u{44f}"), key_at("KeyZ")), (None, Some(Key::Z)));
    }
}
