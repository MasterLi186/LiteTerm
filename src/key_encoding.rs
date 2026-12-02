//! 终端按键编码。
//!
//! 编码分两层：
//! - 传统 xterm 规则：Ctrl+字母控制码、Alt→ESC 前缀、Shift+Tab→CSI Z、
//!   命名键带 modifier 参数；
//! - 应用通过 kitty keyboard protocol 请求扩展模式后，按 CSI u 规范编码，
//!   使 Shift+Enter、Ctrl+Shift+字母等组合天然可用，避免为每个 AI CLI
//!   的快捷键单独加分支。

use alacritty_terminal::term::TermMode;
use winit::keyboard::{Key, KeyCode, ModifiersState, NamedKey, PhysicalKey};

use crate::app_input::{is_tab_key, terminal_backspace_sequence};

#[derive(Clone, Copy, Debug, Default)]
struct Mods {
    shift: bool,
    alt: bool,
    ctrl: bool,
    super_key: bool,
}

impl Mods {
    fn new(state: ModifiersState) -> Self {
        Self {
            shift: state.shift_key(),
            alt: state.alt_key(),
            ctrl: state.control_key(),
            super_key: state.super_key(),
        }
    }

    fn any(self) -> bool {
        self.shift || self.alt || self.ctrl || self.super_key
    }

    /// kitty / xterm 的 modifier 掩码：Shift(1) + Alt(2) + Ctrl(4) + Super(8)。
    fn mask(self) -> u8 {
        u8::from(self.shift)
            + 2 * u8::from(self.alt)
            + 4 * u8::from(self.ctrl)
            + 8 * u8::from(self.super_key)
    }

    /// kitty / xterm 的 modifier 数值：1 + 掩码。
    fn number(self) -> u8 {
        1 + self.mask()
    }

    /// 传统 Alt/Meta 组合：发送 ESC 前缀。
    fn legacy_meta(self) -> bool {
        self.alt && !self.ctrl && !self.super_key
    }

    /// 传统 Ctrl 组合：发送 ASCII 控制字符。
    fn legacy_ctrl(self) -> bool {
        self.ctrl && !self.alt && !self.super_key
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct Kitty {
    disambiguate: bool,
    all_keys: bool,
    event_types: bool,
    alternate_keys: bool,
    associated_text: bool,
}

impl Kitty {
    fn from_mode(mode: TermMode) -> Self {
        Self {
            disambiguate: mode.contains(TermMode::DISAMBIGUATE_ESC_CODES),
            all_keys: mode.contains(TermMode::REPORT_ALL_KEYS_AS_ESC),
            event_types: mode.contains(TermMode::REPORT_EVENT_TYPES),
            alternate_keys: mode.contains(TermMode::REPORT_ALTERNATE_KEYS),
            associated_text: mode.contains(TermMode::REPORT_ASSOCIATED_TEXT),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum KeyEventKind {
    Press,
    Repeat,
    Release,
}

impl KeyEventKind {
    fn kitty_event_type(self) -> u8 {
        match self {
            Self::Press => 1,
            Self::Repeat => 2,
            Self::Release => 3,
        }
    }
}

pub(crate) struct EncodedKey {
    pub sequence: String,
    /// 该键是否属于 escape 编码（可携带 event type，释放事件也只对它上报）。
    pub escape_encoded: bool,
}

impl EncodedKey {
    fn escape(sequence: String) -> Self {
        Self {
            sequence,
            escape_encoded: true,
        }
    }

    fn raw(sequence: String) -> Self {
        Self {
            sequence,
            escape_encoded: false,
        }
    }
}

/// 把一个按键事件编码成应写入 PTY 的字节序列。
///
/// 返回 `None` 表示普通可打印文本，由调用方走 IME 过滤后的文本路径。
pub(crate) fn encode_key(
    logical_key: &Key,
    physical_key: PhysicalKey,
    text: Option<&str>,
    modifiers: ModifiersState,
    mode: TermMode,
    application_cursor: bool,
    kind: KeyEventKind,
) -> Option<EncodedKey> {
    let mods = Mods::new(modifiers);
    let kitty = Kitty::from_mode(mode);
    let event = kitty.event_types.then(|| kind.kitty_event_type());
    let mods_number = mods.number();

    // kitty 的 report-all 模式会上报 modifier 键自身（带左右区分）。
    if kitty.all_keys {
        if let Some(code) = modifier_key_code(physical_key) {
            let mut mask = mods.mask();
            if let Some(bit) = modifier_bit(physical_key) {
                // winit 的 ModifiersState 在修饰键事件到达时可能尚未更新：
                // 按下/重复时补上当前修饰位，释放时清除它。左右同名键同时
                // 按住的极端情况按“已释放”处理。
                if kind == KeyEventKind::Release {
                    mask &= !bit;
                } else {
                    mask |= bit;
                }
            }
            return Some(EncodedKey::escape(csi_u(code, 1 + mask, event, None, None)));
        }
    }

    if matches!(logical_key, Key::Named(NamedKey::Escape)) {
        return Some(if kitty.disambiguate || kitty.all_keys {
            EncodedKey::escape(csi_u(27, mods_number, event, None, None))
        } else {
            EncodedKey::raw("\x1b".to_string())
        });
    }

    if matches!(logical_key, Key::Named(NamedKey::Enter)) {
        if kitty.all_keys || (kitty.disambiguate && mods.any()) {
            return Some(EncodedKey::escape(csi_u(
                13,
                mods_number,
                event,
                None,
                None,
            )));
        }
        // 传统终端：Alt+Enter 发送 ESC CR，其余保持 CR。
        return Some(EncodedKey::raw(if mods.legacy_meta() {
            "\x1b\r".to_string()
        } else {
            "\r".to_string()
        }));
    }

    if is_tab_key(logical_key) {
        if kitty.all_keys || (kitty.disambiguate && mods.any()) {
            return Some(EncodedKey::escape(csi_u(9, mods_number, event, None, None)));
        }
        return Some(EncodedKey::raw(
            if mods.shift && !mods.ctrl && !mods.alt && !mods.super_key {
                "\x1b[Z".to_string()
            } else {
                "\t".to_string()
            },
        ));
    }

    if matches!(logical_key, Key::Named(NamedKey::Backspace)) {
        if kitty.all_keys || (kitty.disambiguate && mods.any()) {
            return Some(EncodedKey::escape(csi_u(
                127,
                mods_number,
                event,
                None,
                None,
            )));
        }
        return Some(EncodedKey::raw(
            terminal_backspace_sequence(mods.alt).to_string(),
        ));
    }

    if let Some(sequence) = functional_key(logical_key, mods, event, application_cursor) {
        return Some(EncodedKey::escape(sequence));
    }

    let (base_char, code) = printable_key(logical_key, physical_key)?;
    let ctrl_alt_super = mods.ctrl || mods.alt || mods.super_key;

    if kitty.all_keys || (kitty.disambiguate && ctrl_alt_super) {
        let alternate = if kitty.alternate_keys && mods.shift {
            text.and_then(|text| text.chars().next())
                .filter(|character| *character != base_char)
        } else {
            None
        };
        let associated = if kitty.associated_text {
            text.filter(|text| !text.is_empty())
        } else {
            None
        };
        return Some(EncodedKey::escape(csi_u(
            code,
            mods_number,
            event,
            alternate,
            associated,
        )));
    }

    if mods.legacy_meta() {
        let payload = text
            .filter(|text| !text.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| base_char.to_string());
        return Some(EncodedKey::raw(format!("\x1b{payload}")));
    }

    if mods.legacy_ctrl() {
        if let Some(byte) = legacy_control_byte(base_char) {
            return Some(EncodedKey::raw((byte as char).to_string()));
        }
    }

    None
}

/// winit 左右修饰键到 kitty 键码的映射。
fn modifier_key_code(physical_key: PhysicalKey) -> Option<u32> {
    let PhysicalKey::Code(code) = physical_key else {
        return None;
    };
    Some(match code {
        KeyCode::ShiftLeft => 57441,
        KeyCode::ControlLeft => 57442,
        KeyCode::AltLeft => 57443,
        KeyCode::SuperLeft => 57444,
        KeyCode::ShiftRight => 57447,
        KeyCode::ControlRight => 57448,
        KeyCode::AltRight => 57449,
        KeyCode::SuperRight => 57450,
        _ => return None,
    })
}

fn modifier_bit(physical_key: PhysicalKey) -> Option<u8> {
    let PhysicalKey::Code(code) = physical_key else {
        return None;
    };
    Some(match code {
        KeyCode::ShiftLeft | KeyCode::ShiftRight => 1,
        KeyCode::AltLeft | KeyCode::AltRight => 2,
        KeyCode::ControlLeft | KeyCode::ControlRight => 4,
        KeyCode::SuperLeft | KeyCode::SuperRight => 8,
        _ => return None,
    })
}

fn functional_key(
    logical_key: &Key,
    mods: Mods,
    event: Option<u8>,
    application_cursor: bool,
) -> Option<String> {
    let modifier = modifier_field(mods.number(), event);
    let cursor = |final_byte: char| match &modifier {
        Some(parameter) => format!("\x1b[1;{parameter}{final_byte}"),
        None if application_cursor => format!("\x1bO{final_byte}"),
        None => format!("\x1b[{final_byte}"),
    };
    let function = |final_byte: char| match &modifier {
        Some(parameter) => format!("\x1b[1;{parameter}{final_byte}"),
        None => format!("\x1bO{final_byte}"),
    };
    let tilde = |code: u8| match &modifier {
        Some(parameter) => format!("\x1b[{code};{parameter}~"),
        None => format!("\x1b[{code}~"),
    };

    match logical_key {
        Key::Named(NamedKey::ArrowUp) => Some(cursor('A')),
        Key::Named(NamedKey::ArrowDown) => Some(cursor('B')),
        Key::Named(NamedKey::ArrowRight) => Some(cursor('C')),
        Key::Named(NamedKey::ArrowLeft) => Some(cursor('D')),
        Key::Named(NamedKey::Home) => Some(cursor('H')),
        Key::Named(NamedKey::End) => Some(cursor('F')),
        Key::Named(NamedKey::PageUp) => Some(tilde(5)),
        Key::Named(NamedKey::PageDown) => Some(tilde(6)),
        Key::Named(NamedKey::Delete) => Some(tilde(3)),
        Key::Named(NamedKey::Insert) => Some(tilde(2)),
        Key::Named(NamedKey::F1) => Some(function('P')),
        Key::Named(NamedKey::F2) => Some(function('Q')),
        Key::Named(NamedKey::F3) => Some(function('R')),
        Key::Named(NamedKey::F4) => Some(function('S')),
        Key::Named(NamedKey::F5) => Some(tilde(15)),
        Key::Named(NamedKey::F6) => Some(tilde(17)),
        Key::Named(NamedKey::F7) => Some(tilde(18)),
        Key::Named(NamedKey::F8) => Some(tilde(19)),
        Key::Named(NamedKey::F9) => Some(tilde(20)),
        Key::Named(NamedKey::F10) => Some(tilde(21)),
        Key::Named(NamedKey::F11) => Some(tilde(23)),
        Key::Named(NamedKey::F12) => Some(tilde(24)),
        _ => None,
    }
}

/// 修饰参数：有 event type 时必须带上 `mods:event`；否则仅在有修饰时出现。
fn modifier_field(mods: u8, event: Option<u8>) -> Option<String> {
    match event {
        Some(event) => Some(format!("{mods}:{event}")),
        None if mods > 1 => Some(mods.to_string()),
        None => None,
    }
}

/// kitty CSI u：`CSI code[:shifted];mods[:event];text u`。
fn csi_u(
    code: u32,
    mods: u8,
    event: Option<u8>,
    alternate: Option<char>,
    associated_text: Option<&str>,
) -> String {
    let mut key_field = code.to_string();
    if let Some(alternate) = alternate {
        key_field.push(':');
        key_field.push_str(&(alternate as u32).to_string());
    }

    let text_field = associated_text.map(|text| {
        text.chars()
            .map(|character| (character as u32).to_string())
            .collect::<Vec<_>>()
            .join(":")
    });

    let mut sequence = format!("\x1b[{key_field}");
    if mods != 1 || event.is_some() || text_field.is_some() {
        sequence.push(';');
        sequence.push_str(&mods.to_string());
        if let Some(event) = event {
            sequence.push(':');
            sequence.push_str(&event.to_string());
        }
    }
    if let Some(text_field) = text_field {
        sequence.push(';');
        sequence.push_str(&text_field);
    }
    sequence.push('u');
    sequence
}

/// 可打印键的“基础码点”：
/// - 字母优先使用逻辑字符的小写形式（跟随当前键盘布局，非 US 布局也正确）；
/// - Shift 后的数字/符号回退到物理键位（如 Shift+1 的基础码点是 '1'）；
/// - 其余情况使用逻辑字符本身。
fn printable_key(logical_key: &Key, physical_key: PhysicalKey) -> Option<(char, u32)> {
    if matches!(logical_key, Key::Named(NamedKey::Space)) {
        return Some((' ', 32));
    }
    let logical = match logical_key {
        Key::Character(text) => text.chars().next()?,
        _ => return None,
    };
    let base = if logical.is_alphabetic() {
        logical.to_lowercase().next().unwrap_or(logical)
    } else {
        physical_base_char(physical_key).unwrap_or(logical)
    };
    Some((base, base as u32))
}

fn physical_base_char(physical_key: PhysicalKey) -> Option<char> {
    let PhysicalKey::Code(code) = physical_key else {
        return None;
    };
    Some(match code {
        KeyCode::KeyA => 'a',
        KeyCode::KeyB => 'b',
        KeyCode::KeyC => 'c',
        KeyCode::KeyD => 'd',
        KeyCode::KeyE => 'e',
        KeyCode::KeyF => 'f',
        KeyCode::KeyG => 'g',
        KeyCode::KeyH => 'h',
        KeyCode::KeyI => 'i',
        KeyCode::KeyJ => 'j',
        KeyCode::KeyK => 'k',
        KeyCode::KeyL => 'l',
        KeyCode::KeyM => 'm',
        KeyCode::KeyN => 'n',
        KeyCode::KeyO => 'o',
        KeyCode::KeyP => 'p',
        KeyCode::KeyQ => 'q',
        KeyCode::KeyR => 'r',
        KeyCode::KeyS => 's',
        KeyCode::KeyT => 't',
        KeyCode::KeyU => 'u',
        KeyCode::KeyV => 'v',
        KeyCode::KeyW => 'w',
        KeyCode::KeyX => 'x',
        KeyCode::KeyY => 'y',
        KeyCode::KeyZ => 'z',
        KeyCode::Digit0 => '0',
        KeyCode::Digit1 => '1',
        KeyCode::Digit2 => '2',
        KeyCode::Digit3 => '3',
        KeyCode::Digit4 => '4',
        KeyCode::Digit5 => '5',
        KeyCode::Digit6 => '6',
        KeyCode::Digit7 => '7',
        KeyCode::Digit8 => '8',
        KeyCode::Digit9 => '9',
        KeyCode::Minus => '-',
        KeyCode::Equal => '=',
        KeyCode::BracketLeft => '[',
        KeyCode::BracketRight => ']',
        KeyCode::Backslash => '\\',
        KeyCode::Semicolon => ';',
        KeyCode::Quote => '\'',
        KeyCode::Backquote => '`',
        KeyCode::Comma => ',',
        KeyCode::Period => '.',
        KeyCode::Slash => '/',
        KeyCode::Space => ' ',
        _ => return None,
    })
}

/// 传统 Ctrl 组合：`@ A-Z [ \ ] ^ _` 映射到 0x00–0x1f。
fn legacy_control_byte(base: char) -> Option<u8> {
    if base == ' ' {
        return Some(0);
    }
    let upper = base.to_ascii_uppercase() as u32;
    if (0x40..=0x5f).contains(&upper) {
        Some((upper - 0x40) as u8)
    } else {
        None
    }
}
