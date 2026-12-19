//! Performs the viewer's mouse and keyboard events on the host.
//!
//! Uses `enigo`: SendInput on Windows, CGEvent on macOS (the terminal or app needs the
//! Accessibility permission), and the X11 XTEST extension on Linux. On a Wayland session
//! only X11 apps (through XWayland) receive input for now.
//!
//! Everything still held down when a session ends is released, so a dropped connection
//! never leaves Ctrl or a mouse button stuck on the host.

use std::collections::HashSet;

use enigo::{Axis, Button, Coordinate, Direction, Enigo, Keyboard, Mouse, Settings};
use ov_net::{InputEvent, Key, MouseButton};

#[derive(Debug, thiserror::Error)]
pub enum InputError {
    #[error("cannot control this computer's mouse and keyboard: {0}")]
    Unavailable(String),
    #[error("input failed: {0}")]
    Failed(String),
}

pub type Result<T> = std::result::Result<T, InputError>;

pub struct Injector {
    enigo: Enigo,
    width: i32,
    height: i32,
    keys_down: HashSet<Key>,
    buttons_down: HashSet<u8>,
}

impl Injector {
    pub fn new() -> Result<Injector> {
        let enigo = Enigo::new(&Settings::default()).map_err(|e| InputError::Unavailable(e.to_string()))?;
        let (width, height) = enigo.main_display().map_err(|e| InputError::Unavailable(e.to_string()))?;
        Ok(Injector { enigo, width, height, keys_down: HashSet::new(), buttons_down: HashSet::new() })
    }

    /// The main display size, in the units the mouse moves in.
    pub fn display(&self) -> (i32, i32) {
        (self.width, self.height)
    }

    pub fn apply(&mut self, ev: InputEvent) -> Result<()> {
        let fail = |e: enigo::InputError| InputError::Failed(e.to_string());
        match ev {
            InputEvent::MouseMove { x, y } => {
                let (px, py) = to_pixels(x, y, self.width, self.height);
                self.enigo.move_mouse(px, py, Coordinate::Abs).map_err(fail)
            }
            InputEvent::Button { button, down } => {
                let id = button as u8;
                if down {
                    self.buttons_down.insert(id);
                } else {
                    self.buttons_down.remove(&id);
                }
                self.enigo.button(to_button(button), dir(down)).map_err(fail)
            }
            InputEvent::Scroll { dx, dy } => {
                if dy != 0 {
                    self.enigo.scroll(i32::from(dy), Axis::Vertical).map_err(fail)?;
                }
                if dx != 0 {
                    self.enigo.scroll(i32::from(dx), Axis::Horizontal).map_err(fail)?;
                }
                Ok(())
            }
            InputEvent::Key { key, down } => {
                let Some(k) = to_key(key) else { return Ok(()) };
                if down {
                    self.keys_down.insert(key);
                } else if !self.keys_down.remove(&key) {
                    return Ok(()); // never pressed here: nothing to release
                }
                self.enigo.key(k, dir(down)).map_err(fail)
            }
        }
    }

    /// Lets go of every key and button this session is holding.
    pub fn release_all(&mut self) {
        for key in std::mem::take(&mut self.keys_down) {
            if let Some(k) = to_key(key) {
                let _ = self.enigo.key(k, Direction::Release);
            }
        }
        for b in std::mem::take(&mut self.buttons_down) {
            let button = [MouseButton::Left, MouseButton::Right, MouseButton::Middle][b as usize];
            let _ = self.enigo.button(to_button(button), Direction::Release);
        }
    }
}

impl Drop for Injector {
    fn drop(&mut self) {
        self.release_all();
    }
}

fn dir(down: bool) -> Direction {
    if down { Direction::Press } else { Direction::Release }
}

fn to_button(b: MouseButton) -> Button {
    match b {
        MouseButton::Left => Button::Left,
        MouseButton::Right => Button::Right,
        MouseButton::Middle => Button::Middle,
    }
}

/// 0..=65535 across the screen → pixel inside it.
pub fn to_pixels(x: u16, y: u16, width: i32, height: i32) -> (i32, i32) {
    let scale = |v: u16, max: i32| ((i64::from(v) * i64::from((max - 1).max(0)) + 32767) / 65535) as i32;
    (scale(x, width), scale(y, height))
}

fn to_key(key: Key) -> Option<enigo::Key> {
    use enigo::Key as E;
    if let Some(c) = key.base_char() {
        return Some(if c == ' ' { E::Space } else { E::Unicode(c) });
    }
    Some(match key {
        Key::F1 => E::F1,
        Key::F2 => E::F2,
        Key::F3 => E::F3,
        Key::F4 => E::F4,
        Key::F5 => E::F5,
        Key::F6 => E::F6,
        Key::F7 => E::F7,
        Key::F8 => E::F8,
        Key::F9 => E::F9,
        Key::F10 => E::F10,
        Key::F11 => E::F11,
        Key::F12 => E::F12,
        Key::Escape => E::Escape,
        Key::Enter => E::Return,
        Key::Tab => E::Tab,
        Key::Backspace => E::Backspace,
        Key::Delete => E::Delete,
        #[cfg(not(target_os = "macos"))]
        Key::Insert => E::Insert,
        Key::Home => E::Home,
        Key::End => E::End,
        Key::PageUp => E::PageUp,
        Key::PageDown => E::PageDown,
        Key::Left => E::LeftArrow,
        Key::Right => E::RightArrow,
        Key::Up => E::UpArrow,
        Key::Down => E::DownArrow,
        Key::Shift => E::Shift,
        Key::Control => E::Control,
        Key::Alt => E::Alt,
        Key::Meta => E::Meta,
        Key::CapsLock => E::CapsLock,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn corners_map_to_corner_pixels() {
        assert_eq!(to_pixels(0, 0, 1920, 1080), (0, 0));
        assert_eq!(to_pixels(65535, 65535, 1920, 1080), (1919, 1079));
        assert_eq!(to_pixels(32768, 32768, 1920, 1080), (960, 540));
    }

    #[test]
    fn every_key_maps_except_insert_on_mac() {
        for &k in Key::ALL {
            if cfg!(target_os = "macos") && k == Key::Insert {
                continue;
            }
            assert!(to_key(k).is_some(), "{k:?} has no mapping");
        }
    }
}
