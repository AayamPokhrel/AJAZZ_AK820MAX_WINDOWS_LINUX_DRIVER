use crate::engine::math::{vec2, Pos2, Vec2};
use winit::keyboard::{Key, KeyCode, NamedKey, PhysicalKey};

#[derive(Clone, Copy, Debug, Default)]
pub struct Modifiers {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LogicalKey {
    Tab,
    Enter,
    Escape,
    Backspace,
    Delete,
    Home,
    End,
    Left,
    Right,
    Up,
    Down,
    Space,
    F11,
    Char(char),
}

#[derive(Clone, Debug)]
pub struct InputState {
    pub pointer_pos: Option<Pos2>,
    pub prev_pointer_pos: Option<Pos2>,
    pub pointer_delta: Vec2,
    pub primary_down: bool,
    pub primary_pressed: bool,
    pub primary_released: bool,
    pub right_released: bool,
    pub scroll_delta: Vec2,
    pub modifiers: Modifiers,
    pub keys_pressed: Vec<LogicalKey>,
    pub physical_events: Vec<(String, bool)>,
    pub text_chars: String,
    pub focused_window: bool,
    pub close_requested: bool,
}

impl Default for InputState {
    fn default() -> Self {
        Self {
            pointer_pos: None,
            prev_pointer_pos: None,
            pointer_delta: Vec2::ZERO,
            primary_down: false,
            primary_pressed: false,
            primary_released: false,
            right_released: false,
            scroll_delta: Vec2::ZERO,
            modifiers: Modifiers::default(),
            keys_pressed: Vec::new(),
            physical_events: Vec::new(),
            text_chars: String::new(),
            focused_window: true,
            close_requested: false,
        }
    }
}

impl InputState {
    pub fn end_frame(&mut self) {
        self.prev_pointer_pos = self.pointer_pos;
        self.pointer_delta = Vec2::ZERO;
        self.primary_pressed = false;
        self.primary_released = false;
        self.right_released = false;
        self.scroll_delta = Vec2::ZERO;
        self.keys_pressed.clear();
        self.physical_events.clear();
        self.text_chars.clear();
        self.close_requested = false;
    }

    pub fn on_cursor_moved(&mut self, pos: Pos2) {
        if let Some(prev) = self.pointer_pos {
            self.pointer_delta = self.pointer_delta + (pos - prev);
        }
        self.pointer_pos = Some(pos);
    }

    pub fn on_cursor_left(&mut self) {
        self.pointer_pos = None;
    }

    pub fn key_pressed(&self, target: LogicalKey) -> bool {
        self.keys_pressed.contains(&target)
    }

    pub fn on_winit_key(&mut self, event: &winit::event::KeyEvent) {
        let pressed = event.state == winit::event::ElementState::Pressed;
        if let Some(name) = physical_key_name(event.physical_key) {
            if !event.repeat {
                self.physical_events.push((name, pressed));
            }
        }
        if !pressed {
            return;
        }
        match &event.logical_key {
            Key::Named(n) => {
                let mapped = match n {
                    NamedKey::Tab => Some(LogicalKey::Tab),
                    NamedKey::Enter => Some(LogicalKey::Enter),
                    NamedKey::Escape => Some(LogicalKey::Escape),
                    NamedKey::Backspace => Some(LogicalKey::Backspace),
                    NamedKey::Delete => Some(LogicalKey::Delete),
                    NamedKey::Home => Some(LogicalKey::Home),
                    NamedKey::End => Some(LogicalKey::End),
                    NamedKey::ArrowLeft => Some(LogicalKey::Left),
                    NamedKey::ArrowRight => Some(LogicalKey::Right),
                    NamedKey::ArrowUp => Some(LogicalKey::Up),
                    NamedKey::ArrowDown => Some(LogicalKey::Down),
                    NamedKey::Space => {
                        if !self.modifiers.ctrl && !self.modifiers.alt {
                            self.text_chars.push(' ');
                        }
                        Some(LogicalKey::Space)
                    }
                    NamedKey::F11 => Some(LogicalKey::F11),
                    _ => None,
                };
                if let Some(k) = mapped {
                    self.keys_pressed.push(k);
                }
            }
            Key::Character(s) => {
                for ch in s.chars() {
                    if !ch.is_control() && !self.modifiers.ctrl && !self.modifiers.alt {
                        self.text_chars.push(ch);
                    }
                    self.keys_pressed
                        .push(LogicalKey::Char(ch.to_ascii_lowercase()));
                }
            }
            _ => {}
        }
    }

    pub fn on_wheel(&mut self, delta: winit::event::MouseScrollDelta) {
        let add = match delta {
            winit::event::MouseScrollDelta::LineDelta(x, y) => vec2(x * 38.0, y * 38.0),
            winit::event::MouseScrollDelta::PixelDelta(p) => vec2(p.x as f32, p.y as f32),
        };
        self.scroll_delta = self.scroll_delta + add;
    }
}

fn physical_key_name(pk: PhysicalKey) -> Option<String> {
    let PhysicalKey::Code(code) = pk else {
        return None;
    };
    let name = match code {
        KeyCode::Escape => "esc",
        KeyCode::F1 => "f1",
        KeyCode::F2 => "f2",
        KeyCode::F3 => "f3",
        KeyCode::F4 => "f4",
        KeyCode::F5 => "f5",
        KeyCode::F6 => "f6",
        KeyCode::F7 => "f7",
        KeyCode::F8 => "f8",
        KeyCode::F9 => "f9",
        KeyCode::F10 => "f10",
        KeyCode::F11 => "f11",
        KeyCode::F12 => "f12",
        KeyCode::Delete => "del",
        KeyCode::Backquote => "grave",
        KeyCode::Digit1 => "1",
        KeyCode::Digit2 => "2",
        KeyCode::Digit3 => "3",
        KeyCode::Digit4 => "4",
        KeyCode::Digit5 => "5",
        KeyCode::Digit6 => "6",
        KeyCode::Digit7 => "7",
        KeyCode::Digit8 => "8",
        KeyCode::Digit9 => "9",
        KeyCode::Digit0 => "0",
        KeyCode::Minus => "minus",
        KeyCode::Equal => "equal",
        KeyCode::Backspace => "backspace",
        KeyCode::Home => "home",
        KeyCode::Tab => "tab",
        KeyCode::KeyQ => "q",
        KeyCode::KeyW => "w",
        KeyCode::KeyE => "e",
        KeyCode::KeyR => "r",
        KeyCode::KeyT => "t",
        KeyCode::KeyY => "y",
        KeyCode::KeyU => "u",
        KeyCode::KeyI => "i",
        KeyCode::KeyO => "o",
        KeyCode::KeyP => "p",
        KeyCode::BracketLeft => "lbracket",
        KeyCode::BracketRight => "rbracket",
        KeyCode::Backslash => "backslash",
        KeyCode::PageUp => "pgup",
        KeyCode::CapsLock => "capslock",
        KeyCode::KeyA => "a",
        KeyCode::KeyS => "s",
        KeyCode::KeyD => "d",
        KeyCode::KeyF => "f",
        KeyCode::KeyG => "g",
        KeyCode::KeyH => "h",
        KeyCode::KeyJ => "j",
        KeyCode::KeyK => "k",
        KeyCode::KeyL => "l",
        KeyCode::Semicolon => "semicolon",
        KeyCode::Quote => "quote",
        KeyCode::Enter => "enter",
        KeyCode::PageDown => "pgdn",
        KeyCode::ShiftLeft => "lshift",
        KeyCode::KeyZ => "z",
        KeyCode::KeyX => "x",
        KeyCode::KeyC => "c",
        KeyCode::KeyV => "v",
        KeyCode::KeyB => "b",
        KeyCode::KeyN => "n",
        KeyCode::KeyM => "m",
        KeyCode::Comma => "comma",
        KeyCode::Period => "period",
        KeyCode::Slash => "slash",
        KeyCode::ShiftRight => "rshift",
        KeyCode::ArrowUp => "up",
        KeyCode::End => "end",
        KeyCode::ControlLeft => "lctrl",
        KeyCode::SuperLeft => "lwin",
        KeyCode::AltLeft => "lalt",
        KeyCode::Space => "space",
        KeyCode::AltRight => "ralt",
        KeyCode::ControlRight => "rctrl",
        KeyCode::ArrowLeft => "left",
        KeyCode::ArrowDown => "down",
        KeyCode::ArrowRight => "right",
        _ => return None,
    };
    Some(name.to_string())
}
