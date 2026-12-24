//! Local process icons on Linux.
//!
//! The process_manager backend only extracts exe icons on Windows
//! (SHGetFileInfoW); on Linux `get_process_icon` returns null and the
//! native table painted an empty cell. The web shell has the same
//! hole, but cf-native runs on the same machine as the processes, so
//! it can resolve the freedesktop icon itself: /proc/<pid>/exe ->
//! matching .desktop entry (Exec/Name/StartupWMClass) -> Icon= ->
//! PNG in the icon theme / pixmaps. Anything unresolved returns None
//! and the caller paints an initial-letter tile, never a blank.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// Keys a .desktop entry answers to (exec basename, name, WM class,
/// desktop file stem), lowercased -> its Icon= value.
fn desktop_index() -> &'static HashMap<String, String> {
    static INDEX: OnceLock<HashMap<String, String>> = OnceLock::new();
    INDEX.get_or_init(|| {
        let mut dirs = vec![
            PathBuf::from("/usr/share/applications"),
            PathBuf::from("/usr/local/share/applications"),
            PathBuf::from("/var/lib/flatpak/exports/share/applications"),
            PathBuf::from("/var/lib/snapd/desktop/applications"),
        ];
        if let Some(home) = std::env::var_os("HOME") {
            dirs.push(PathBuf::from(&home).join(".local/share/applications"));
            dirs.push(PathBuf::from(&home)
                .join(".local/share/flatpak/exports/share/applications"));
        }
        if let Some(xdg) = std::env::var_os("XDG_DATA_DIRS") {
            for part in std::env::split_paths(&xdg) {
                dirs.push(part.join("applications"));
            }
        }
        let mut index = HashMap::new();
        for dir in dirs {
            let Ok(entries) = std::fs::read_dir(&dir) else { continue };
            for entry in entries.flatten() {
                let path = entry.path();
                if path.extension().and_then(|e| e.to_str()) != Some("desktop") {
                    continue;
                }
                let Ok(text) = std::fs::read_to_string(&path) else { continue };
                let Some((keys, icon)) = parse_desktop(&text) else { continue };
                if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
                    index.entry(stem.to_ascii_lowercase())
                        .or_insert_with(|| icon.clone());
                }
                for key in keys {
                    index.entry(key).or_insert_with(|| icon.clone());
                }
            }
        }
        index
    })
}

/// Parse the [Desktop Entry] group: lookup keys + Icon= value.
fn parse_desktop(text: &str) -> Option<(Vec<String>, String)> {
    let mut in_entry = false;
    let (mut icon, mut keys) = (String::new(), Vec::new());
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_entry = line == "[Desktop Entry]";
            continue;
        }
        if !in_entry { continue; }
        let Some((k, v)) = line.split_once('=') else { continue };
        let v = v.trim();
        match k.trim() {
            "Icon" => icon = v.to_string(),
            "Exec" => {
                if let Some(base) = exec_basename(v) {
                    keys.push(base.to_ascii_lowercase());
                }
            }
            "Name" | "StartupWMClass" => {
                if !v.is_empty() { keys.push(v.to_ascii_lowercase()); }
            }
            _ => {}
        }
    }
    (!icon.is_empty()).then_some((keys, icon))
}

/// Executable basename from a desktop Exec line, skipping env
/// assignments/wrappers and field codes (%U, %f, ...).
fn exec_basename(exec: &str) -> Option<String> {
    // Split respecting double quotes ("/opt/My App/run" %F).
    let mut tokens: Vec<String> = Vec::new();
    let (mut cur, mut quoted) = (String::new(), false);
    for ch in exec.chars() {
        match ch {
            '"' => quoted = !quoted,
            c if c.is_whitespace() && !quoted => {
                if !cur.is_empty() { tokens.push(std::mem::take(&mut cur)); }
            }
            c => cur.push(c),
        }
    }
    if !cur.is_empty() { tokens.push(cur); }
    for tok in &tokens {
        let tok = tok.as_str();
        if tok.is_empty() || tok.starts_with('%') { continue; }
        if tok.contains('=') && !tok.contains('/') { continue; } // VAR=val
        let base = Path::new(tok).file_name()?.to_str()?;
        if matches!(base, "env" | "sh" | "bash" | "flatpak" | "snap") {
            continue;
        }
        return Some(base.to_string());
    }
    None
}

/// Icon theme roots, most specific first.
fn icon_roots() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    if let Some(home) = std::env::var_os("HOME") {
        roots.push(PathBuf::from(&home).join(".local/share/icons"));
        roots.push(PathBuf::from(&home).join(".icons"));
    }
    roots.push(PathBuf::from("/usr/local/share/icons"));
    roots.push(PathBuf::from("/usr/share/icons"));
    roots
}

/// Find a PNG for an icon name (or absolute path) in the themes.
/// SVG-only icons return None: no rasterizer in the binary.
fn find_icon_png(icon: &str) -> Option<PathBuf> {
    let icon = icon.trim();
    if icon.is_empty() { return None; }
    let direct = Path::new(icon);
    if direct.is_absolute() {
        return (direct.extension().and_then(|e| e.to_str()) == Some("png")
            && direct.is_file()).then(|| direct.to_path_buf());
    }
    let name = icon.strip_suffix(".png").unwrap_or(icon);
    // Sizes nearest the 16-20px cell first; @2x variants included.
    let sizes = ["32x32", "48x48", "24x24", "64x64", "16x16", "22x22",
                 "96x96", "128x128", "256x256", "512x512", "scalable"];
    for root in icon_roots() {
        // hicolor first, then any other installed theme.
        let mut themes = vec![root.join("hicolor")];
        if let Ok(entries) = std::fs::read_dir(&root) {
            let mut others: Vec<PathBuf> = entries.flatten()
                .map(|e| e.path()).filter(|p| p.is_dir())
                .filter(|p| p.file_name().and_then(|n| n.to_str())
                    != Some("hicolor"))
                .collect();
            others.sort();
            themes.extend(others);
        }
        for theme in themes {
            for size in sizes {
                for ctx in ["apps", "devices", "places", "categories"] {
                    for suffix in ["", "@2x"] {
                        let cand = theme.join(format!("{size}{suffix}"))
                            .join(ctx).join(format!("{name}.png"));
                        if cand.is_file() { return Some(cand); }
                    }
                }
            }
        }
    }
    for dir in ["/usr/share/pixmaps", "/usr/local/share/pixmaps"] {
        let cand = Path::new(dir).join(format!("{name}.png"));
        if cand.is_file() { return Some(cand); }
    }
    None
}

fn read_png(path: &Path) -> Option<Vec<u8>> {
    let bytes = std::fs::read(path).ok()?;
    // PNG magic; a mislabelled file must not reach the decoder as-is.
    bytes.starts_with(&[0x89, b'P', b'N', b'G']).then_some(bytes)
}

/// PNG bytes for a process icon on Linux, by pid (exe) and/or name.
#[cfg(target_os = "linux")]
pub fn process_icon_png(pid: Option<u64>, name: &str) -> Option<Vec<u8>> {
    let mut candidates: Vec<String> = Vec::new();
    if let Some(pid) = pid {
        if let Ok(exe) = std::fs::read_link(format!("/proc/{pid}/exe")) {
            if let Some(base) = exe.file_name().and_then(|s| s.to_str()) {
                candidates.push(base.trim_end_matches(" (deleted)")
                    .to_ascii_lowercase());
            }
        }
        if let Ok(comm) = std::fs::read_to_string(format!("/proc/{pid}/comm")) {
            candidates.push(comm.trim().to_ascii_lowercase());
        }
    }
    let clean = name.trim().trim_end_matches(".exe").to_ascii_lowercase();
    if !clean.is_empty() { candidates.push(clean); }
    let index = desktop_index();
    for cand in &candidates {
        if let Some(icon) = index.get(cand) {
            if let Some(bytes) = find_icon_png(icon)
                .and_then(|p| read_png(&p)) {
                return Some(bytes);
            }
        }
    }
    // No desktop entry: an icon named exactly like the binary.
    for cand in &candidates {
        if let Some(bytes) = find_icon_png(cand).and_then(|p| read_png(&p)) {
            return Some(bytes);
        }
    }
    None
}

#[cfg(not(target_os = "linux"))]
pub fn process_icon_png(_pid: Option<u64>, _name: &str) -> Option<Vec<u8>> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktop_entry_keys_and_icon() {
        let text = "[Desktop Entry]\nName=Firefox\nExec=/usr/lib/firefox/firefox %u\n\
                    Icon=firefox\nStartupWMClass=firefox\n\
                    [Desktop Action new]\nExec=firefox -new-window\nIcon=other\n";
        let (keys, icon) = parse_desktop(text).unwrap();
        assert_eq!(icon, "firefox");
        assert!(keys.contains(&"firefox".to_string()));
        assert!(!keys.contains(&"other".to_string()));
    }

    #[test]
    fn exec_basename_skips_env_and_codes() {
        assert_eq!(exec_basename("env MOZ_ENABLE_WAYLAND=1 /usr/bin/firefox %u")
            .as_deref(), Some("firefox"));
        assert_eq!(exec_basename("\"/opt/My App/run\" %F").as_deref(),
                   Some("run"));
        assert_eq!(exec_basename("%u"), None);
    }

    #[test]
    fn own_process_icon_lookup_does_not_panic() {
        // Whatever the test host has installed, this must answer
        // (Some or None) without scanning forever or panicking.
        let _ = process_icon_png(Some(std::process::id() as u64), "cargo");
        let _ = process_icon_png(None, "");
        let _ = process_icon_png(Some(999_999_999), "no-such-process-xyz");
    }
}
