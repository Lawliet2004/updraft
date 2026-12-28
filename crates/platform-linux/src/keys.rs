//! Our keys as X keysyms, which the portal takes, and as Qt key codes, which
//! KDE's shortcut service takes.

use updraft_platform::{Chord, Key};

pub(crate) fn keysym(key: Key) -> i32 {
    let code = match key {
        Key::Ctrl => 0xffe3,
        Key::Alt => 0xffe9,
        Key::Shift => 0xffe1,
        Key::Meta => 0xffeb,
        Key::Enter => 0xff0d,
        Key::Tab => 0xff09,
        Key::Escape => 0xff1b,
        Key::Space => 0x20,
        Key::Backspace => 0xff08,
        Key::Delete => 0xffff,
        Key::Insert => 0xff63,
        Key::Home => 0xff50,
        Key::End => 0xff57,
        Key::PageUp => 0xff55,
        Key::PageDown => 0xff56,
        Key::Up => 0xff52,
        Key::Down => 0xff54,
        Key::Left => 0xff51,
        Key::Right => 0xff53,
        Key::F(n) => 0xffbd + u32::from(n),
        Key::Char(c) => char_keysym(c),
    };
    code.cast_signed()
}

/// Latin-1 letters are their own keysym. All others have a fixed offset.
fn char_keysym(c: char) -> u32 {
    match u32::from(c) {
        0x09 => 0xff09,
        code @ (0x20..=0x7e | 0xa0..=0xff) => code,
        code => 0x0100_0000 | code,
    }
}

pub(crate) fn char_code(c: char) -> i32 {
    char_keysym(c).cast_signed()
}

pub(crate) fn qt(chord: &Chord) -> i32 {
    let bits = |k: &Key| match k {
        Key::Shift => 0x0200_0000,
        Key::Ctrl => 0x0400_0000,
        Key::Alt => 0x0800_0000,
        Key::Meta => 0x1000_0000,
        _ => 0,
    };
    let key = match chord.key {
        Key::Escape => 0x0100_0000,
        Key::Tab => 0x0100_0001,
        Key::Backspace => 0x0100_0003,
        Key::Enter => 0x0100_0004,
        Key::Insert => 0x0100_0006,
        Key::Delete => 0x0100_0007,
        Key::Home => 0x0100_0010,
        Key::End => 0x0100_0011,
        Key::Left => 0x0100_0012,
        Key::Up => 0x0100_0013,
        Key::Right => 0x0100_0014,
        Key::Down => 0x0100_0015,
        Key::PageUp => 0x0100_0016,
        Key::PageDown => 0x0100_0017,
        Key::F(n) => 0x0100_002f + i32::from(n),
        Key::Space => 0x20,
        Key::Char(c) => u32::from(c.to_ascii_uppercase()).cast_signed(),
        // A modifier alone.
        Key::Shift => 0x0100_0020,
        Key::Ctrl => 0x0100_0021,
        Key::Meta => 0x0100_0022,
        Key::Alt => 0x0100_0023,
    };
    chord.modifiers.iter().map(bits).fold(key, |all, bit| all | bit)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_codes() {
        assert_eq!(keysym(Key::Char('a')), 0x61);
        assert_eq!(keysym(Key::F(1)), 0xffbe);
        assert_eq!(char_code('é'), 0xe9);
        assert_eq!(char_code('ন'), 0x0100_09a8);
        assert_eq!(char_code('😀'), 0x0101_f600);
        // Qt::CTRL | Qt::ALT | Qt::Key_Backspace
        assert_eq!(qt(&"ctrl+alt+backspace".parse().unwrap()), 0x0d00_0003);
        assert_eq!(qt(&"ctrl+alt+v".parse().unwrap()), 0x0c00_0056);
    }
}
