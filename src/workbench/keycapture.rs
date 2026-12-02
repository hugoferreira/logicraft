use eframe::egui::{Event, Key, Modifiers, Rect};
use std::collections::BTreeSet;

use crate::terminal::KeyboardMode;

const MATRIX: [[Key; 8]; 7] = {
    use Key::*;
    [
        [Num1, Num2, Num3, Num4, Num5, Num6, Num7, Num8],
        [Num9, Num0, Minus, Equals, Backspace, Tab, Q, W],
        [E, R, T, Y, U, I, O, P],
        [OpenBracket, CloseBracket, Enter, A, S, D, F, G],
        [H, J, K, L, Semicolon, Quote, Backtick, Backslash],
        [Z, X, C, V, B, N, M, Comma],
        [
            Period, Slash, Space, ArrowUp, ArrowDown, ArrowLeft, ArrowRight, Delete,
        ],
    ]
};

pub(super) fn matrix_labels() -> impl Iterator<Item = [String; 8]> {
    MATRIX
        .into_iter()
        .map(|row| row.map(|key| key.symbol_or_name().to_owned()))
        .chain([["Shift", "Ctrl", "Alt", "Esc", "—", "—", "—", "—"].map(str::to_owned)])
}

pub(super) struct Capture {
    pub index: usize,
    pub instance: Vec<usize>,
    pub mode: KeyboardMode,
    pub bounds: Rect,
    keys: BTreeSet<Key>,
    modifiers: Modifiers,
    matrix: u64,
}

#[derive(Default)]
pub(super) struct Output {
    pub bytes: Vec<u8>,
    pub matrix: Option<u64>,
}

impl Capture {
    pub(super) fn new(index: usize, mode: KeyboardMode, bounds: Rect) -> Self {
        Self {
            index,
            instance: Vec::new(),
            mode,
            bounds,
            keys: BTreeSet::new(),
            modifiers: Modifiers::NONE,
            matrix: 0,
        }
    }

    pub(super) fn handle(&mut self, events: &[Event], modifiers: Modifiers) -> Output {
        let mut output = Output::default();
        if self.mode == KeyboardMode::Uart {
            for event in events {
                match event {
                    Event::Text(text) | Event::Paste(text) => {
                        output.bytes.extend(text.chars().map(|ch| {
                            if ch == '\n' {
                                b'\r'
                            } else if ch.is_ascii() {
                                ch as u8
                            } else {
                                b'?'
                            }
                        }))
                    }
                    Event::Key {
                        key,
                        pressed: true,
                        modifiers,
                        ..
                    } => uart_key(*key, *modifiers, &mut output.bytes),
                    Event::Copy if modifiers.ctrl => output.bytes.push(3),
                    Event::Cut if modifiers.ctrl => output.bytes.push(24),
                    _ => {}
                }
            }
            return output;
        }
        for event in events {
            match event {
                Event::ModifiersChanged(modifiers) => {
                    self.set_modifiers(*modifiers, &mut output.bytes)
                }
                Event::Key {
                    key,
                    physical_key,
                    pressed,
                    modifiers,
                    ..
                } => {
                    self.set_modifiers(*modifiers, &mut output.bytes);
                    let key = physical_key.unwrap_or(*key);
                    let changed = if *pressed {
                        self.keys.insert(key)
                    } else {
                        self.keys.remove(&key)
                    };
                    if self.mode == KeyboardMode::Ps2
                        && (changed || *pressed)
                        && let Some(code) = scan_code(key)
                    {
                        emit(code, *pressed, &mut output.bytes);
                    }
                }
                Event::Copy | Event::Cut | Event::Paste(_) => {
                    let key = match event {
                        Event::Copy => Key::C,
                        Event::Cut => Key::X,
                        _ => Key::V,
                    };
                    self.set_modifiers(modifiers, &mut output.bytes);
                    self.keys.insert(key);
                    if self.mode == KeyboardMode::Ps2
                        && let Some(code) = scan_code(key)
                    {
                        emit(code, true, &mut output.bytes);
                    }
                }
                _ => {}
            }
        }
        self.set_modifiers(modifiers, &mut output.bytes);
        if self.mode == KeyboardMode::Matrix {
            let mut mask = 0;
            for (index, key) in MATRIX.iter().flatten().enumerate() {
                if self.keys.contains(key) {
                    mask |= 1 << index;
                }
            }
            mask |= u64::from(self.modifiers.shift) << 56;
            mask |= u64::from(self.modifiers.ctrl) << 57;
            mask |= u64::from(self.modifiers.alt) << 58;
            mask |= u64::from(self.keys.contains(&Key::Escape)) << 59;
            if self.matrix != mask {
                self.matrix = mask;
                output.matrix = Some(mask);
            }
        }
        output
    }

    fn set_modifiers(&mut self, modifiers: Modifiers, bytes: &mut Vec<u8>) {
        if self.mode == KeyboardMode::Ps2 {
            for (was, is, code) in [
                (self.modifiers.shift, modifiers.shift, 0x12),
                (self.modifiers.ctrl, modifiers.ctrl, 0x14),
                (self.modifiers.alt, modifiers.alt, 0x11),
                (self.modifiers.mac_cmd, modifiers.mac_cmd, 0xe01f),
            ] {
                if was != is {
                    emit(code, is, bytes);
                }
            }
        }
        self.modifiers = modifiers;
    }

    pub(super) fn release(mut self) -> Output {
        let mut output = Output::default();
        if self.mode == KeyboardMode::Ps2 {
            for key in &self.keys {
                if let Some(code) = scan_code(*key) {
                    emit(code, false, &mut output.bytes);
                }
            }
            self.set_modifiers(Modifiers::NONE, &mut output.bytes);
        } else if self.mode == KeyboardMode::Matrix {
            output.matrix = Some(0);
        }
        output
    }
}

pub(super) fn supports_keystroke(mode: KeyboardMode, key: Key, modifiers: Modifiers) -> bool {
    match mode {
        KeyboardMode::Uart => {
            uart_control(key, modifiers).is_some() || !uart_sequence(key).is_empty()
        }
        KeyboardMode::Ps2 => scan_code(key).is_some(),
        KeyboardMode::Matrix => {
            !modifiers.mac_cmd && (key == Key::Escape || MATRIX.iter().flatten().any(|&k| k == key))
        }
    }
}

fn uart_key(key: Key, modifiers: Modifiers, bytes: &mut Vec<u8>) {
    if let Some(byte) = uart_control(key, modifiers) {
        bytes.push(byte);
    } else {
        bytes.extend_from_slice(uart_sequence(key));
    }
}

fn uart_control(key: Key, modifiers: Modifiers) -> Option<u8> {
    if modifiers.ctrl
        && !modifiers.alt
        && !modifiers.mac_cmd
        && let Some(ch) = key.name().as_bytes().first().copied()
        && key.name().len() == 1
        && ch.is_ascii_uppercase()
    {
        return Some(ch & 31);
    }
    None
}

fn uart_sequence(key: Key) -> &'static [u8] {
    use Key::*;
    match key {
        Escape => b"\x1b",
        Enter => b"\r",
        Tab => b"\t",
        Backspace => b"\x08",
        ArrowUp => b"\x1b[A",
        ArrowDown => b"\x1b[B",
        ArrowRight => b"\x1b[C",
        ArrowLeft => b"\x1b[D",
        Home => b"\x1b[H",
        End => b"\x1b[F",
        Delete => b"\x1b[3~",
        Insert => b"\x1b[2~",
        PageUp => b"\x1b[5~",
        PageDown => b"\x1b[6~",
        F1 => b"\x1bOP",
        F2 => b"\x1bOQ",
        F3 => b"\x1bOR",
        F4 => b"\x1bOS",
        _ => b"",
    }
}

fn emit(code: u16, down: bool, bytes: &mut Vec<u8>) {
    let [prefix, byte] = code.to_be_bytes();
    if prefix != 0 {
        bytes.push(prefix);
    }
    if !down {
        bytes.push(0xf0);
    }
    bytes.push(byte);
}

fn scan_code(key: Key) -> Option<u16> {
    use Key::*;
    Some(match key {
        A => 0x1c,
        B => 0x32,
        C => 0x21,
        D => 0x23,
        E => 0x24,
        F => 0x2b,
        G => 0x34,
        H => 0x33,
        I => 0x43,
        J => 0x3b,
        K => 0x42,
        L => 0x4b,
        M => 0x3a,
        N => 0x31,
        O => 0x44,
        P => 0x4d,
        Q => 0x15,
        R => 0x2d,
        S => 0x1b,
        T => 0x2c,
        U => 0x3c,
        V => 0x2a,
        W => 0x1d,
        X => 0x22,
        Y => 0x35,
        Z => 0x1a,
        Num0 => 0x45,
        Num1 => 0x16,
        Num2 => 0x1e,
        Num3 => 0x26,
        Num4 => 0x25,
        Num5 => 0x2e,
        Num6 => 0x36,
        Num7 => 0x3d,
        Num8 => 0x3e,
        Num9 => 0x46,
        Enter => 0x5a,
        Tab => 0x0d,
        Backspace => 0x66,
        Space => 0x29,
        Minus => 0x4e,
        Equals | Plus => 0x55,
        OpenBracket => 0x54,
        CloseBracket => 0x5b,
        Backslash => 0x5d,
        Semicolon | Colon => 0x4c,
        Quote => 0x52,
        Backtick => 0x0e,
        Comma => 0x41,
        Period => 0x49,
        Slash | Questionmark => 0x4a,
        F1 => 0x05,
        F2 => 0x06,
        F3 => 0x04,
        F4 => 0x0c,
        F5 => 0x03,
        F6 => 0x0b,
        F7 => 0x83,
        F8 => 0x0a,
        F9 => 0x01,
        F10 => 0x09,
        F11 => 0x78,
        F12 => 0x07,
        ArrowUp => 0xe075,
        ArrowDown => 0xe072,
        ArrowLeft => 0xe06b,
        ArrowRight => 0xe074,
        Home => 0xe06c,
        End => 0xe069,
        PageUp => 0xe07d,
        PageDown => 0xe07a,
        Insert => 0xe070,
        Delete => 0xe071,
        Escape => 0x76,
        _ => return None,
    })
}
