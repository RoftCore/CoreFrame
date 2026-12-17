//! Global hotkey that toggles the command palette from anywhere.
//!
//! Same combos and codes as the host's coreframe/host/hotkey.py
//! (default Alt+Space, configurable; Ctrl+K also works in-window):
//! Windows RegisterHotKey via user32 FFI, Linux X11 XGrabKey via x11rb
//! (already in the tree through winit, so no new crate). Wayland cannot
//! grab global keys from a normal client: the listener reports that and
//! the in-window Alt+Space/Ctrl+K keeps working, exactly like the host.
//!
//! Presses are delivered on a channel; the UI thread toggles the palette
//! and raises the window. Registration state is reported back so the UI
//! can show honestly whether the grab succeeded.

use std::sync::mpsc::{channel, Receiver, Sender};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Combo {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub win: bool,
    pub key: String,
}

pub fn parse_combo(s: &str) -> Result<Combo, String> {
    let mut c = Combo { ctrl: false, alt: false, shift: false, win: false,
                        key: String::new() };
    for part in s.to_ascii_lowercase().split('+') {
        match part.trim() {
            "ctrl" | "control" => c.ctrl = true,
            "alt" => c.alt = true,
            "shift" => c.shift = true,
            "win" | "super" | "meta" | "cmd" => c.win = true,
            "space" | "tab" | "enter" | "return" | "esc" | "escape"
            | "grave" | "backtick" => {
                if !c.key.is_empty() { return Err("two keys".into()); }
                c.key = match part.trim() {
                    "return" => "enter", "esc" => "escape",
                    "backtick" => "grave", other => other,
                }.to_string();
            }
            other if other.len() == 1
                && other.chars().next().unwrap().is_ascii_alphanumeric() => {
                if !c.key.is_empty() { return Err("two keys".into()); }
                c.key = other.to_string();
            }
            other if other.len() > 1 && other.starts_with('f')
                && other[1..].parse::<u32>().map(|n| (1..=12).contains(&n))
                    .unwrap_or(false) => {
                if !c.key.is_empty() { return Err("two keys".into()); }
                c.key = other.to_string();
            }
            other => return Err(format!("unknown key {other:?}")),
        }
    }
    if !(c.ctrl || c.alt || c.shift || c.win) {
        return Err("combo needs a modifier".into());
    }
    if c.key.is_empty() {
        return Err("combo has no key".into());
    }
    Ok(c)
}

impl Combo {
    pub fn label(&self) -> String {
        let mut parts = Vec::new();
        if self.ctrl { parts.push("Ctrl".to_string()); }
        if self.alt { parts.push("Alt".to_string()); }
        if self.shift { parts.push("Shift".to_string()); }
        if self.win { parts.push("Win".to_string()); }
        let key = match self.key.as_str() {
            "space" => "Space".to_string(),
            k if k.len() == 1 => k.to_ascii_uppercase(),
            k => k.to_ascii_uppercase(),
        };
        parts.push(key);
        parts.join("+")
    }

    /// (RegisterHotKey modifier mask, virtual-key) — host hotkey.py values.
    pub fn windows_codes(&self) -> (u32, u32) {
        let mut mask = 0;
        if self.alt { mask |= 0x0001; }
        if self.ctrl { mask |= 0x0002; }
        if self.shift { mask |= 0x0004; }
        if self.win { mask |= 0x0008; }
        let vk = match self.key.as_str() {
            "space" => 0x20, "grave" => 0xC0, "tab" => 0x09,
            "enter" => 0x0D, "escape" => 0x1B,
            k if k.starts_with('f') && k.len() > 1 =>
                0x70 + k[1..].parse::<u32>().unwrap_or(1) - 1,
            k => k.chars().next().unwrap_or(' ').to_ascii_uppercase() as u32,
        };
        (mask, vk)
    }

    /// (XGrabKey modifier mask, keysym) — host hotkey.py values.
    pub fn x11_codes(&self) -> (u16, u32) {
        let mut mask = 0u16;
        if self.shift { mask |= 1; }
        if self.ctrl { mask |= 4; }
        if self.alt { mask |= 8; }
        if self.win { mask |= 64; }
        let keysym = match self.key.as_str() {
            "space" => 0x20, "grave" => 0x60, "tab" => 0xFF09,
            "enter" => 0xFF0D, "escape" => 0xFF1B,
            k if k.starts_with('f') && k.len() > 1 =>
                0xFFBE + k[1..].parse::<u32>().unwrap_or(1) - 1,
            k => k.chars().next().unwrap_or(' ') as u32,
        };
        (mask, keysym)
    }
}

pub struct HotkeyListener {
    pub presses: Receiver<()>,
    pub status: Receiver<String>,
}

/// Spawn the platform listener thread. Never panics: failures arrive on
/// the status channel ("registered", "failed: ...", "fallback: ...").
pub fn spawn(combo: Combo) -> HotkeyListener {
    let (press_tx, presses) = channel();
    let (status_tx, status) = channel();
    std::thread::spawn(move || run(combo, press_tx, status_tx));
    HotkeyListener { presses, status }
}

#[cfg(target_os = "linux")]
fn run(combo: Combo, press_tx: Sender<()>, status_tx: Sender<String>) {
    if std::env::var_os("WAYLAND_DISPLAY").is_some()
        || std::env::var("XDG_SESSION_TYPE").as_deref() == Ok("wayland") {
        let _ = status_tx.send(
            "fallback: Wayland does not allow global hotkeys; \
             bind a compositor shortcut to cf-native --palette".into());
        return;
    }
    match x11_loop(&combo, &press_tx, &status_tx) {
        Ok(()) => {}
        Err(e) => { let _ = status_tx.send(format!("failed: {e}")); }
    }
}

#[cfg(target_os = "linux")]
fn x11_loop(combo: &Combo, press_tx: &Sender<()>,
            status_tx: &Sender<String>) -> Result<(), String> {
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::{ConnectionExt, GrabMode, ModMask};
    use x11rb::protocol::Event;

    let (conn, screen_num) = x11rb::connect(None)
        .map_err(|e| format!("X11 connect: {e}"))?;
    let root = conn.setup().roots[screen_num].root;
    let (mask, keysym) = combo.x11_codes();

    // keysym -> keycode through the server keyboard mapping.
    let setup = conn.setup().clone();
    let mapping = conn.get_keyboard_mapping(setup.min_keycode,
        setup.max_keycode - setup.min_keycode + 1)
        .map_err(|e| e.to_string())?
        .reply().map_err(|e| e.to_string())?;
    let per = mapping.keysyms_per_keycode as usize;
    let mut keycode = None;
    for (i, chunk) in mapping.keysyms.chunks(per).enumerate() {
        if chunk.first() == Some(&keysym) {
            keycode = Some(setup.min_keycode + i as u8);
            break;
        }
    }
    let keycode = keycode.ok_or_else(|| format!("no keycode for {keysym:#x}"))?;

    // Grab with CapsLock/NumLock variants, like the host, or the hotkey
    // dies while they are on. A BadAccess means another app owns it.
    let variants = [0u16, 2, 16, 18];
    for extra in variants {
        conn.grab_key(true, root, ModMask::from(mask | extra), keycode,
                      GrabMode::ASYNC, GrabMode::ASYNC)
            .map_err(|e| e.to_string())?
            .check()
            .map_err(|_| "combo already grabbed by another app".to_string())?;
    }
    conn.flush().map_err(|e| e.to_string())?;
    eprintln!("HOTKEY_REGISTERED={}", combo.label());
    let _ = status_tx.send("registered".into());

    let relevant: u16 = 1 | 4 | 8 | 64;
    loop {
        match conn.wait_for_event() {
            Ok(Event::KeyPress(ev)) => {
                let state: u16 = ev.state.into();
                if ev.detail == keycode && state & relevant == mask {
                    eprintln!("HOTKEY_PRESS");
                    if press_tx.send(()).is_err() { break; }
                }
            }
            Ok(_) => {}
            Err(_) => break,
        }
    }
    Ok(())
}

#[cfg(windows)]
fn run(combo: Combo, press_tx: Sender<()>, status_tx: Sender<String>) {
    // RegisterHotKey + GetMessageW loop, mirroring host hotkey.py.
    // NOTE: not compiled or run on Windows in this session; see report.
    #[repr(C)]
    struct Msg {
        hwnd: *mut std::ffi::c_void,
        message: u32,
        wparam: usize,
        lparam: isize,
        time: u32,
        pt: [i32; 2],
    }
    extern "system" {
        fn RegisterHotKey(hwnd: *mut std::ffi::c_void, id: i32,
                          modifiers: u32, vk: u32) -> i32;
        fn UnregisterHotKey(hwnd: *mut std::ffi::c_void, id: i32) -> i32;
        fn GetMessageW(msg: *mut Msg, hwnd: *mut std::ffi::c_void,
                       min: u32, max: u32) -> i32;
    }
    let (mask, vk) = combo.windows_codes();
    unsafe {
        // MOD_NOREPEAT = 0x4000
        if RegisterHotKey(std::ptr::null_mut(), 1, mask | 0x4000, vk) == 0 {
            let _ = status_tx.send(
                "failed: RegisterHotKey refused (combo taken?)".into());
            return;
        }
        eprintln!("HOTKEY_REGISTERED={}", combo.label());
        let _ = status_tx.send("registered".into());
        let mut msg = Msg { hwnd: std::ptr::null_mut(), message: 0,
                            wparam: 0, lparam: 0, time: 0, pt: [0, 0] };
        loop {
            let r = GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0);
            if r <= 0 { break; }
            if msg.message == 0x0312 { // WM_HOTKEY
                eprintln!("HOTKEY_PRESS");
                if press_tx.send(()).is_err() { break; }
            }
        }
        UnregisterHotKey(std::ptr::null_mut(), 1);
    }
}

#[cfg(not(any(target_os = "linux", windows)))]
fn run(_combo: Combo, _press_tx: Sender<()>, status_tx: Sender<String>) {
    let _ = status_tx.send("fallback: no global hotkey on this platform".into());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_host_combos() {
        let c = parse_combo("alt+space").unwrap();
        assert!(c.alt && c.key == "space");
        assert_eq!(c.label(), "Alt+Space");
        assert_eq!(c.windows_codes(), (0x0001, 0x20));
        assert_eq!(c.x11_codes(), (8, 0x20));
        let c = parse_combo("Ctrl+K").unwrap();
        assert_eq!(c.label(), "Ctrl+K");
        assert_eq!(c.windows_codes(), (0x0002, b'K' as u32));
        assert_eq!(c.x11_codes(), (4, b'k' as u32));
        let c = parse_combo("ctrl+shift+f5").unwrap();
        assert_eq!(c.windows_codes().1, 0x74);
        assert_eq!(c.x11_codes().1, 0xFFC2);
    }

    #[test]
    fn rejects_bad_combos() {
        assert!(parse_combo("space").is_err());      // no modifier
        assert!(parse_combo("alt").is_err());        // no key
        assert!(parse_combo("alt+space+k").is_err()); // two keys
        assert!(parse_combo("alt+banana").is_err());
        assert!(parse_combo("").is_err());
    }
}
