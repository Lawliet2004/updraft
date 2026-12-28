use updraft_core::{Point, Rect};
use updraft_platform::{Button, InputEvent, InputSink, Key, PlatformError};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBD_EVENT_FLAGS, KEYBDINPUT,
    KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, MAPVK_VK_TO_VSC, MOUSE_EVENT_FLAGS,
    MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_HWHEEL, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP,
    MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP, MOUSEEVENTF_MOVE, MOUSEEVENTF_RIGHTDOWN,
    MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_VIRTUALDESK, MOUSEEVENTF_WHEEL, MOUSEINPUT, MapVirtualKeyW,
    SendInput, VIRTUAL_KEY, VK_BACK, VK_CONTROL, VK_DELETE, VK_DOWN, VK_END, VK_ESCAPE, VK_F1,
    VK_HOME, VK_INSERT, VK_LEFT, VK_LWIN, VK_MENU, VK_NEXT, VK_PRIOR, VK_RETURN, VK_RIGHT,
    VK_SHIFT, VK_SPACE, VK_TAB, VK_UP, VkKeyScanW,
};

use crate::window::virtual_screen;

/// Marks our events, so the hooks can tell them from the user's: "UPDR".
pub(crate) const TAG: usize = 0x5550_4452;
const WHEEL_NOTCH: i32 = 120;

/// Sends input through `SendInput`.
pub struct WindowsInput;

impl InputSink for WindowsInput {
    fn send(&self, event: &InputEvent) -> Result<(), PlatformError> {
        self.send_all(std::slice::from_ref(event))
    }

    /// Windows puts everything from one call into the input stream in one
    /// piece, so the user's own keys never land in the middle of a shortcut.
    fn send_all(&self, events: &[InputEvent]) -> Result<(), PlatformError> {
        let mut inputs = Vec::with_capacity(events.len());
        for event in events {
            add(&mut inputs, event)?;
        }
        if inputs.is_empty() {
            return Ok(());
        }
        let size = i32::try_from(size_of::<INPUT>()).unwrap_or(0);
        // SAFETY: `inputs` holds fully set up `INPUT` values of the given size.
        let sent = unsafe { SendInput(&inputs, size) };
        if usize::try_from(sent) == Ok(inputs.len()) {
            Ok(())
        } else {
            Err(PlatformError::Os("Windows did not accept the input".into()))
        }
    }
}

fn add(inputs: &mut Vec<INPUT>, event: &InputEvent) -> Result<(), PlatformError> {
    match event {
        InputEvent::Move(p) => {
            let (dx, dy) = absolute(*p, virtual_screen());
            let flags = MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK;
            inputs.push(mouse(flags, dx, dy, 0));
        }
        InputEvent::Press(b) => {
            let flags = match b {
                Button::Left => MOUSEEVENTF_LEFTDOWN,
                Button::Right => MOUSEEVENTF_RIGHTDOWN,
                Button::Middle => MOUSEEVENTF_MIDDLEDOWN,
            };
            inputs.push(mouse(flags, 0, 0, 0));
        }
        InputEvent::Release(b) => {
            let flags = match b {
                Button::Left => MOUSEEVENTF_LEFTUP,
                Button::Right => MOUSEEVENTF_RIGHTUP,
                Button::Middle => MOUSEEVENTF_MIDDLEUP,
            };
            inputs.push(mouse(flags, 0, 0, 0));
        }
        InputEvent::Scroll { dx, dy } => {
            if *dy != 0 {
                inputs.push(mouse(MOUSEEVENTF_WHEEL, 0, 0, dy * WHEEL_NOTCH));
            }
            if *dx != 0 {
                inputs.push(mouse(MOUSEEVENTF_HWHEEL, 0, 0, dx * WHEEL_NOTCH));
            }
        }
        InputEvent::KeyDown(k) => inputs.push(key(*k, false)?),
        InputEvent::KeyUp(k) => inputs.push(key(*k, true)?),
        InputEvent::Char(c) => {
            let mut units = [0u16; 2];
            let units = c.encode_utf16(&mut units);
            for up in [KEYBD_EVENT_FLAGS(0), KEYEVENTF_KEYUP] {
                let all = units.iter();
                inputs.extend(all.map(|u| keyboard(VIRTUAL_KEY(0), *u, KEYEVENTF_UNICODE | up)));
            }
        }
    }
    Ok(())
}

/// The whole virtual desktop maps to 0..=65535. Rounds up, because Windows
/// rounds down again.
fn absolute(p: Point, screen: Rect) -> (i32, i32) {
    let scale = |v: i32, start: i32, size: i32| {
        let size = i64::from(size.max(2));
        let offset = (i64::from(v) - i64::from(start)).clamp(0, size - 1);
        i32::try_from((offset * 65_536 + size - 1) / size).unwrap_or(65_535)
    };
    (scale(p.x, screen.x, screen.w), scale(p.y, screen.y, screen.h))
}

fn mouse(flags: MOUSE_EVENT_FLAGS, dx: i32, dy: i32, data: i32) -> INPUT {
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx,
                dy,
                // The field is unsigned, but holds a signed wheel distance.
                mouseData: data.cast_unsigned(),
                dwFlags: flags,
                time: 0,
                dwExtraInfo: TAG,
            },
        },
    }
}

fn keyboard(vk: VIRTUAL_KEY, scan: u16, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT { wVk: vk, wScan: scan, dwFlags: flags, time: 0, dwExtraInfo: TAG },
        },
    }
}

fn key(key: Key, up: bool) -> Result<INPUT, PlatformError> {
    let vk = virtual_key(key)
        .ok_or(PlatformError::Unsupported("that key is not on this keyboard layout"))?;
    // SAFETY: no preconditions.
    let scan = unsafe { MapVirtualKeyW(u32::from(vk.0), MAPVK_VK_TO_VSC) };
    let mut flags = if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) };
    if matches!(
        key,
        Key::Up
            | Key::Down
            | Key::Left
            | Key::Right
            | Key::Home
            | Key::End
            | Key::PageUp
            | Key::PageDown
            | Key::Insert
            | Key::Delete
            | Key::Meta
    ) {
        flags |= KEYEVENTF_EXTENDEDKEY;
    }
    Ok(keyboard(vk, u16::try_from(scan).unwrap_or(0), flags))
}

fn virtual_key(key: Key) -> Option<VIRTUAL_KEY> {
    Some(match key {
        Key::Ctrl => VK_CONTROL,
        Key::Alt => VK_MENU,
        Key::Shift => VK_SHIFT,
        Key::Meta => VK_LWIN,
        Key::Enter => VK_RETURN,
        Key::Tab => VK_TAB,
        Key::Escape => VK_ESCAPE,
        Key::Space => VK_SPACE,
        Key::Backspace => VK_BACK,
        Key::Delete => VK_DELETE,
        Key::Insert => VK_INSERT,
        Key::Home => VK_HOME,
        Key::End => VK_END,
        Key::PageUp => VK_PRIOR,
        Key::PageDown => VK_NEXT,
        Key::Up => VK_UP,
        Key::Down => VK_DOWN,
        Key::Left => VK_LEFT,
        Key::Right => VK_RIGHT,
        Key::F(n) => VIRTUAL_KEY(VK_F1.0 + u16::from(n) - 1),
        Key::Char(c @ ('a'..='z' | '0'..='9')) => {
            VIRTUAL_KEY(u16::try_from(u32::from(c.to_ascii_uppercase())).ok()?)
        }
        Key::Char(c) => {
            let unit = u16::try_from(u32::from(c)).ok()?;
            // SAFETY: no preconditions.
            let found = unsafe { VkKeyScanW(unit) };
            // The low byte is the key, and -1 means there is none.
            let vk = u16::from(found.to_le_bytes()[0]);
            if found == -1 { return None } else { VIRTUAL_KEY(vk) }
        }
    })
}

/// The reverse, for the hook. Keys that the app does not use are `Char('\0')`,
/// which still counts as the user typing.
pub(crate) fn from_virtual_key(vk: u32) -> Key {
    let vk = u16::try_from(vk).unwrap_or(0);
    match vk {
        0x11 | 0xA2 | 0xA3 => Key::Ctrl,
        0x12 | 0xA4 | 0xA5 => Key::Alt,
        0x10 | 0xA0 | 0xA1 => Key::Shift,
        0x5B | 0x5C => Key::Meta,
        0x30..=0x39 | 0x41..=0x5A => {
            Key::Char(char::from(vk.to_le_bytes()[0]).to_ascii_lowercase())
        }
        0x70..=0x87 => Key::F(vk.to_le_bytes()[0] - 0x6F),
        _ => [
            (VK_RETURN, Key::Enter),
            (VK_TAB, Key::Tab),
            (VK_ESCAPE, Key::Escape),
            (VK_SPACE, Key::Space),
            (VK_BACK, Key::Backspace),
            (VK_DELETE, Key::Delete),
            (VK_INSERT, Key::Insert),
            (VK_HOME, Key::Home),
            (VK_END, Key::End),
            (VK_PRIOR, Key::PageUp),
            (VK_NEXT, Key::PageDown),
            (VK_UP, Key::Up),
            (VK_DOWN, Key::Down),
            (VK_LEFT, Key::Left),
            (VK_RIGHT, Key::Right),
        ]
        .into_iter()
        .find(|(known, _)| known.0 == vk)
        .map_or(Key::Char('\0'), |(_, key)| key),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_pixel_survives_the_round_trip() {
        // Two monitors, the second one left of the first.
        let screen = Rect::new(-1920, -200, 4480, 1640);
        for x in screen.x..screen.right() {
            let (dx, _) = absolute(Point::new(x, 0), screen);
            assert!((0..=65_535).contains(&dx));
            let back = i64::from(dx) * i64::from(screen.w) / 65_536 + i64::from(screen.x);
            assert_eq!(back, i64::from(x));
        }
    }

    #[test]
    fn a_shortcut_is_one_block_of_input() {
        let mut inputs = Vec::new();
        for e in [
            InputEvent::KeyDown(Key::Ctrl),
            InputEvent::KeyDown(Key::Char('a')),
            InputEvent::KeyUp(Key::Char('a')),
            InputEvent::KeyUp(Key::Ctrl),
            InputEvent::Char('😀'),
        ] {
            add(&mut inputs, &e).unwrap();
        }
        // An emoji is two units, each pressed and released.
        assert_eq!(inputs.len(), 8);
    }

    #[test]
    fn keys_map_both_ways() {
        for key in
            [Key::Ctrl, Key::Escape, Key::Backspace, Key::F(12), Key::Char('q'), Key::Char('7')]
        {
            let vk = virtual_key(key).unwrap();
            assert_eq!(from_virtual_key(u32::from(vk.0)), key);
        }
    }
}
