//! Viewer side of remote control: turns mouse and keyboard activity in the viewer window
//! into input events for the host.

use std::sync::{Arc, Mutex};

use minifb::{InputCallback, MouseMode, Window};
use ov_net::{InputEvent, Key, MouseButton};

#[derive(Default)]
pub struct InputCapture {
    last_pos: Option<(u16, u16)>,
    buttons: [bool; 3],
    /// Key presses and releases in the order they happened. Keys come from a callback,
    /// not from polling, so a quick tap between two frames is never lost.
    keys: Arc<Mutex<Vec<(Key, bool)>>>,
}

struct KeyQueue(Arc<Mutex<Vec<(Key, bool)>>>);

impl InputCallback for KeyQueue {
    fn add_char(&mut self, _uni_char: u32) {}

    fn set_key_state(&mut self, key: minifb::Key, state: bool) {
        if let Some(k) = map_key(key) {
            self.0.lock().expect("key queue").push((k, state));
        }
    }
}

impl InputCapture {
    /// Starts listening to the window's keyboard.
    pub fn attach(&self, win: &mut Window) {
        win.set_input_callback(Box::new(KeyQueue(self.keys.clone())));
    }

    /// Events since the last call. `picture` is the host picture size the window shows.
    pub fn poll(&mut self, win: &Window, picture: (usize, usize)) -> Vec<InputEvent> {
        let mut out = Vec::new();
        if picture.0 == 0 || picture.1 == 0 {
            return out;
        }

        if let Some((mx, my)) = win.get_unscaled_mouse_pos(MouseMode::Discard)
            && let Some(pos) = to_host(mx, my, win.get_size(), picture)
            && self.last_pos != Some(pos)
        {
            self.last_pos = Some(pos);
            out.push(InputEvent::MouseMove { x: pos.0, y: pos.1 });
        }

        let buttons = [
            (minifb::MouseButton::Left, MouseButton::Left),
            (minifb::MouseButton::Right, MouseButton::Right),
            (minifb::MouseButton::Middle, MouseButton::Middle),
        ];
        for (i, (theirs, ours)) in buttons.into_iter().enumerate() {
            let down = win.get_mouse_down(theirs);
            if down != self.buttons[i] {
                self.buttons[i] = down;
                out.push(InputEvent::Button { button: ours, down });
            }
        }

        if let Some((dx, dy)) = win.get_scroll_wheel() {
            // minifb: positive y is up. Ours: positive is down. Round small trackpad deltas
            // away from zero so slow scrolling still moves.
            let step = |v: f32| if v == 0.0 { 0 } else { (v / 10.0).round().clamp(-20.0, 20.0) as i16 };
            let (sx, sy) = (step(dx), -step(dy));
            let (sx, sy) = (
                if sx == 0 && dx != 0.0 { dx.signum() as i16 } else { sx },
                if sy == 0 && dy != 0.0 { -dy.signum() as i16 } else { sy },
            );
            if sx != 0 || sy != 0 {
                out.push(InputEvent::Scroll { dx: sx, dy: sy });
            }
        }

        out.extend(
            self.keys.lock().expect("key queue").drain(..).map(|(key, down)| InputEvent::Key { key, down }),
        );
        out
    }

    /// Events that let go of everything still held, for when the window loses the session.
    pub fn release_all(&mut self) -> Vec<InputEvent> {
        let all = [MouseButton::Left, MouseButton::Right, MouseButton::Middle];
        let mut out = Vec::new();
        for (i, b) in all.into_iter().enumerate() {
            if std::mem::take(&mut self.buttons[i]) {
                out.push(InputEvent::Button { button: b, down: false });
            }
        }
        out
    }
}

/// Window pixel → 0..=65535 on the host screen, allowing for the letterbox bars that
/// keep the picture's shape. `None` when the pointer is on a bar.
pub fn to_host(mx: f32, my: f32, window: (usize, usize), picture: (usize, usize)) -> Option<(u16, u16)> {
    let (ww, wh) = (window.0 as f32, window.1 as f32);
    let (pw, ph) = (picture.0 as f32, picture.1 as f32);
    let s = (ww / pw).min(wh / ph);
    let (ox, oy) = ((ww - pw * s) / 2.0, (wh - ph * s) / 2.0);
    let (nx, ny) = ((mx - ox) / (pw * s), (my - oy) / (ph * s));
    if !(0.0..=1.0).contains(&nx) || !(0.0..=1.0).contains(&ny) {
        return None;
    }
    Some(((nx * 65535.0).round() as u16, (ny * 65535.0).round() as u16))
}

pub fn map_key(k: minifb::Key) -> Option<Key> {
    use minifb::Key as M;
    Some(match k {
        M::A => Key::A,
        M::B => Key::B,
        M::C => Key::C,
        M::D => Key::D,
        M::E => Key::E,
        M::F => Key::F,
        M::G => Key::G,
        M::H => Key::H,
        M::I => Key::I,
        M::J => Key::J,
        M::K => Key::K,
        M::L => Key::L,
        M::M => Key::M,
        M::N => Key::N,
        M::O => Key::O,
        M::P => Key::P,
        M::Q => Key::Q,
        M::R => Key::R,
        M::S => Key::S,
        M::T => Key::T,
        M::U => Key::U,
        M::V => Key::V,
        M::W => Key::W,
        M::X => Key::X,
        M::Y => Key::Y,
        M::Z => Key::Z,
        M::Key0 | M::NumPad0 => Key::Num0,
        M::Key1 | M::NumPad1 => Key::Num1,
        M::Key2 | M::NumPad2 => Key::Num2,
        M::Key3 | M::NumPad3 => Key::Num3,
        M::Key4 | M::NumPad4 => Key::Num4,
        M::Key5 | M::NumPad5 => Key::Num5,
        M::Key6 | M::NumPad6 => Key::Num6,
        M::Key7 | M::NumPad7 => Key::Num7,
        M::Key8 | M::NumPad8 => Key::Num8,
        M::Key9 | M::NumPad9 => Key::Num9,
        M::F1 => Key::F1,
        M::F2 => Key::F2,
        M::F3 => Key::F3,
        M::F4 => Key::F4,
        M::F5 => Key::F5,
        M::F6 => Key::F6,
        M::F7 => Key::F7,
        M::F8 => Key::F8,
        M::F9 => Key::F9,
        M::F10 => Key::F10,
        M::F11 => Key::F11,
        M::F12 => Key::F12,
        M::Escape => Key::Escape,
        M::Enter | M::NumPadEnter => Key::Enter,
        M::Tab => Key::Tab,
        M::Backspace => Key::Backspace,
        M::Space => Key::Space,
        M::Delete => Key::Delete,
        M::Insert => Key::Insert,
        M::Home => Key::Home,
        M::End => Key::End,
        M::PageUp => Key::PageUp,
        M::PageDown => Key::PageDown,
        M::Left => Key::Left,
        M::Right => Key::Right,
        M::Up => Key::Up,
        M::Down => Key::Down,
        M::LeftShift | M::RightShift => Key::Shift,
        M::LeftCtrl | M::RightCtrl => Key::Control,
        M::LeftAlt | M::RightAlt => Key::Alt,
        M::LeftSuper | M::RightSuper => Key::Meta,
        M::CapsLock => Key::CapsLock,
        M::Minus | M::NumPadMinus => Key::Minus,
        M::Equal => Key::Equal,
        M::LeftBracket => Key::LeftBracket,
        M::RightBracket => Key::RightBracket,
        M::Backslash => Key::Backslash,
        M::Semicolon => Key::Semicolon,
        M::Apostrophe => Key::Apostrophe,
        M::Comma => Key::Comma,
        M::Period | M::NumPadDot => Key::Period,
        M::Slash | M::NumPadSlash => Key::Slash,
        M::Backquote => Key::Backquote,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::to_host;

    #[test]
    fn letterboxed_window_maps_to_the_picture() {
        // 16:9 picture in a 4:3 window: bars above and below.
        let win = (800, 600);
        let pic = (1920, 1080);
        assert_eq!(to_host(0.0, 75.0, win, pic), Some((0, 0)));
        assert_eq!(to_host(800.0, 525.0, win, pic), Some((65535, 65535)));
        assert_eq!(to_host(400.0, 300.0, win, pic), Some((32768, 32768)));
        assert_eq!(to_host(400.0, 20.0, win, pic), None, "on the bar");
    }
}
