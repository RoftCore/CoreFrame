//! Colour emoji from the system emoji font (CBDT/CBLC bitmap strikes,
//! as in Noto Color Emoji and Segoe UI Emoji). egui's text stack only
//! paints monochrome glyphs, so pictographs are extracted as PNG
//! bitmaps and drawn as images, like the web shell shows them.

use std::sync::OnceLock;

fn font_bytes() -> Option<&'static [u8]> {
    static FONT: OnceLock<Option<Vec<u8>>> = OnceLock::new();
    FONT.get_or_init(|| {
        for path in [
            r"C:\Windows\Fonts\seguiemj.ttf",
            "/usr/share/fonts/truetype/noto/NotoColorEmoji.ttf",
            "/usr/share/fonts/noto/NotoColorEmoji.ttf",
            "/usr/share/fonts/truetype/NotoColorEmoji.ttf",
        ] {
            if let Ok(bytes) = std::fs::read(path) {
                return Some(bytes);
            }
        }
        None
    }).as_deref()
}

struct Reader<'a> { data: &'a [u8] }

impl Reader<'_> {
    fn u16(&self, off: usize) -> Option<u16> {
        self.data.get(off..off + 2)
            .map(|b| u16::from_be_bytes([b[0], b[1]]))
    }
    fn u32(&self, off: usize) -> Option<u32> {
        self.data.get(off..off + 4)
            .map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    }
    fn table(&self, tag: &[u8; 4]) -> Option<usize> {
        let count = self.u16(4)? as usize;
        for i in 0..count {
            let rec = 12 + i * 16;
            if self.data.get(rec..rec + 4) == Some(tag.as_slice()) {
                return self.u32(rec + 8).map(|o| o as usize);
            }
        }
        None
    }
    fn glyph_id(&self, cp: u32) -> Option<u32> {
        let cmap = self.table(b"cmap")?;
        let count = self.u16(cmap + 2)? as usize;
        let mut best: Option<usize> = None;
        for i in 0..count {
            let rec = cmap + 4 + i * 8;
            let off = cmap + self.u32(rec + 4)? as usize;
            match self.u16(off)? {
                12 => best = Some(off),
                4 if best.is_none() => best = Some(off),
                _ => {}
            }
        }
        let base = best?;
        match self.u16(base)? {
            12 => {
                let groups = self.u32(base + 12)? as usize;
                for i in 0..groups {
                    let rec = base + 16 + i * 12;
                    let (start, end, glyph) = (
                        self.u32(rec)?, self.u32(rec + 4)?, self.u32(rec + 8)?);
                    if (start..=end).contains(&cp) {
                        return Some(glyph + cp - start);
                    }
                }
                None
            }
            4 if cp <= 0xFFFF => {
                let seg_count = (self.u16(base + 6)? / 2) as usize;
                let end_off = base + 14;
                let start_off = end_off + 2 * seg_count + 2;
                let delta_off = start_off + 2 * seg_count;
                let range_off = delta_off + 2 * seg_count;
                for i in 0..seg_count {
                    let end = self.u16(end_off + i * 2)? as u32;
                    if cp > end { continue; }
                    let start = self.u16(start_off + i * 2)? as u32;
                    if cp < start { return None; }
                    let delta = self.u16(delta_off + i * 2)? as i16 as i32;
                    let range = self.u16(range_off + i * 2)? as usize;
                    if range == 0 {
                        return Some(((cp as i32 + delta) & 0xFFFF) as u32);
                    }
                    let at = range_off + i * 2 + range + (cp - start) as usize * 2;
                    let glyph = self.u16(at)? as u32;
                    return if glyph == 0 { None }
                        else { Some(((glyph as i32 + delta) & 0xFFFF) as u32) };
                }
                None
            }
            _ => None,
        }
    }
}

/// PNG bitmap for one pictograph, if the system emoji font has it.
pub fn emoji_png(ch: char) -> Option<Vec<u8>> {
    let data = font_bytes()?;
    let r = Reader { data };
    let glyph = r.glyph_id(ch as u32)?;
    if glyph == 0 { return None; }
    let cblc = r.table(b"CBLC")?;
    let cbdt = r.table(b"CBDT")?;
    let strikes = r.u32(cblc + 4)? as usize;
    for s in 0..strikes {
        let size = cblc + 8 + s * 48;
        let array_off = r.u32(size)? as usize;
        let sub_count = r.u32(size + 8)? as usize;
        let start = r.u16(size + 40)? as u32;
        let end = r.u16(size + 42)? as u32;
        if glyph < start || glyph > end { continue; }
        let array = cblc + array_off;
        for i in 0..sub_count {
            let rec = array + i * 8;
            let first = r.u16(rec)? as u32;
            let last = r.u16(rec + 2)? as u32;
            if glyph < first || glyph > last { continue; }
            let sub = array + r.u32(rec + 4)? as usize;
            let index_format = r.u16(sub)?;
            let image_format = r.u16(sub + 2)?;
            let image_data = r.u32(sub + 4)? as usize;
            let at = (glyph - first) as usize;
            let (offset, len) = match index_format {
                1 => {
                    let a = r.u32(sub + 8 + at * 4)? as usize;
                    let b = r.u32(sub + 8 + (at + 1) * 4)? as usize;
                    (a, b.checked_sub(a)?)
                }
                2 => {
                    let image_size = r.u32(sub + 8)? as usize;
                    (at * image_size, image_size)
                }
                _ => return None,
            };
            if len == 0 { return None; }
            let glyph_at = cbdt + image_data + offset;
            let header = match image_format {
                17 => 5, // small metrics, then PNG length
                18 => 8, // big metrics, then PNG length
                19 => 0, // PNG length only
                _ => return None,
            };
            let png_len = r.u32(glyph_at + header)? as usize;
            let png_at = glyph_at + header + 4;
            let png = data.get(png_at..png_at + png_len)?;
            if png.starts_with(b"\x89PNG") {
                return Some(png.to_vec());
            }
            return None;
        }
    }
    None
}

/// Unicode `Emoji` property: characters that can take emoji
/// presentation when followed by VS16 (U+FE0F).
pub fn is_emoji(ch: char) -> bool {
    matches!(ch as u32, 0x23 | 0x2A | 0x30..=0x39 | 0xA9 | 0xAE | 0x203C | 0x2049 | 0x2122 | 0x2139 | 0x2194..=0x2199 | 0x21A9..=0x21AA | 0x231A..=0x231B | 0x2328 | 0x23CF | 0x23E9..=0x23F3 | 0x23F8..=0x23FA | 0x24C2 | 0x25AA..=0x25AB | 0x25B6 | 0x25C0 | 0x25FB..=0x25FE | 0x2600..=0x2604 | 0x260E | 0x2611 | 0x2614..=0x2615 | 0x2618 | 0x261D | 0x2620 | 0x2622..=0x2623 | 0x2626 | 0x262A | 0x262E..=0x262F | 0x2638..=0x263A | 0x2640 | 0x2642 | 0x2648..=0x2653 | 0x265F..=0x2660 | 0x2663 | 0x2665..=0x2666 | 0x2668 | 0x267B | 0x267E..=0x267F | 0x2692..=0x2697 | 0x2699 | 0x269B..=0x269C | 0x26A0..=0x26A1 | 0x26A7 | 0x26AA..=0x26AB | 0x26B0..=0x26B1 | 0x26BD..=0x26BE | 0x26C4..=0x26C5 | 0x26C8 | 0x26CE..=0x26CF | 0x26D1 | 0x26D3..=0x26D4 | 0x26E9..=0x26EA | 0x26F0..=0x26F5 | 0x26F7..=0x26FA | 0x26FD | 0x2702 | 0x2705 | 0x2708..=0x270D | 0x270F | 0x2712 | 0x2714 | 0x2716 | 0x271D | 0x2721 | 0x2728 | 0x2733..=0x2734 | 0x2744 | 0x2747 | 0x274C | 0x274E | 0x2753..=0x2755 | 0x2757 | 0x2763..=0x2764 | 0x2795..=0x2797 | 0x27A1 | 0x27B0 | 0x27BF | 0x2934..=0x2935 | 0x2B05..=0x2B07 | 0x2B1B..=0x2B1C | 0x2B50 | 0x2B55 | 0x3030 | 0x303D | 0x3297 | 0x3299 | 0x1F004 | 0x1F0CF | 0x1F170..=0x1F171 | 0x1F17E..=0x1F17F | 0x1F18E | 0x1F191..=0x1F19A | 0x1F1E6..=0x1F1FF | 0x1F201..=0x1F202 | 0x1F21A | 0x1F22F | 0x1F232..=0x1F23A | 0x1F250..=0x1F251 | 0x1F300..=0x1F321 | 0x1F324..=0x1F393 | 0x1F396..=0x1F397 | 0x1F399..=0x1F39B | 0x1F39E..=0x1F3F0 | 0x1F3F3..=0x1F3F5 | 0x1F3F7..=0x1F4FD | 0x1F4FF..=0x1F53D | 0x1F549..=0x1F54E | 0x1F550..=0x1F567 | 0x1F56F..=0x1F570 | 0x1F573..=0x1F57A | 0x1F587 | 0x1F58A..=0x1F58D | 0x1F590 | 0x1F595..=0x1F596 | 0x1F5A4..=0x1F5A5 | 0x1F5A8 | 0x1F5B1..=0x1F5B2 | 0x1F5BC | 0x1F5C2..=0x1F5C4 | 0x1F5D1..=0x1F5D3 | 0x1F5DC..=0x1F5DE | 0x1F5E1 | 0x1F5E3 | 0x1F5E8 | 0x1F5EF | 0x1F5F3 | 0x1F5FA..=0x1F64F | 0x1F680..=0x1F6C5 | 0x1F6CB..=0x1F6D2 | 0x1F6D5..=0x1F6D7 | 0x1F6DC..=0x1F6E5 | 0x1F6E9 | 0x1F6EB..=0x1F6EC | 0x1F6F0 | 0x1F6F3..=0x1F6FC | 0x1F7E0..=0x1F7EB | 0x1F7F0 | 0x1F90C..=0x1F93A | 0x1F93C..=0x1F945 | 0x1F947..=0x1F9FF | 0x1FA70..=0x1FA7C | 0x1FA80..=0x1FA88 | 0x1FA90..=0x1FABD | 0x1FABF..=0x1FAC5 | 0x1FACE..=0x1FADB | 0x1FAE0..=0x1FAE8 | 0x1FAF0..=0x1FAF8)
}

/// Unicode `Emoji_Presentation` property: characters the web
/// renders as colour emoji by default. The rest of the emoji set
/// (☀ U+2600, 🌤 U+1F324, 🗓 U+1F5D3, 🗑 U+1F5D1, ⚙ U+2699...)
/// defaults to TEXT presentation: monochrome glyphs in the text
/// colour at font size, unless VS16 asks for emoji. Colouring
/// every pictograph made morning_brief's ☀/🌤/🗓 paint as big
/// bright bitmaps where the web shows small monochrome symbols.
pub fn has_emoji_presentation(ch: char) -> bool {
    matches!(ch as u32, 0x231A..=0x231B | 0x23E9..=0x23EC | 0x23F0 | 0x23F3 | 0x25FD..=0x25FE | 0x2614..=0x2615 | 0x2648..=0x2653 | 0x267F | 0x2693 | 0x26A1 | 0x26AA..=0x26AB | 0x26BD..=0x26BE | 0x26C4..=0x26C5 | 0x26CE | 0x26D4 | 0x26EA | 0x26F2..=0x26F3 | 0x26F5 | 0x26FA | 0x26FD | 0x2705 | 0x270A..=0x270B | 0x2728 | 0x274C | 0x274E | 0x2753..=0x2755 | 0x2757 | 0x2795..=0x2797 | 0x27B0 | 0x27BF | 0x2B1B..=0x2B1C | 0x2B50 | 0x2B55 | 0x1F004 | 0x1F0CF | 0x1F18E | 0x1F191..=0x1F19A | 0x1F1E6..=0x1F1FF | 0x1F201 | 0x1F21A | 0x1F22F | 0x1F232..=0x1F236 | 0x1F238..=0x1F23A | 0x1F250..=0x1F251 | 0x1F300..=0x1F320 | 0x1F32D..=0x1F335 | 0x1F337..=0x1F37C | 0x1F37E..=0x1F393 | 0x1F3A0..=0x1F3CA | 0x1F3CF..=0x1F3D3 | 0x1F3E0..=0x1F3F0 | 0x1F3F4 | 0x1F3F8..=0x1F43E | 0x1F440 | 0x1F442..=0x1F4FC | 0x1F4FF..=0x1F53D | 0x1F54B..=0x1F54E | 0x1F550..=0x1F567 | 0x1F57A | 0x1F595..=0x1F596 | 0x1F5A4 | 0x1F5FB..=0x1F64F | 0x1F680..=0x1F6C5 | 0x1F6CC | 0x1F6D0..=0x1F6D2 | 0x1F6D5..=0x1F6D7 | 0x1F6DC..=0x1F6DF | 0x1F6EB..=0x1F6EC | 0x1F6F4..=0x1F6FC | 0x1F7E0..=0x1F7EB | 0x1F7F0 | 0x1F90C..=0x1F93A | 0x1F93C..=0x1F945 | 0x1F947..=0x1F9FF | 0x1FA70..=0x1FA7C | 0x1FA80..=0x1FA88 | 0x1FA90..=0x1FABD | 0x1FABF..=0x1FAC5 | 0x1FACE..=0x1FADB | 0x1FAE0..=0x1FAE8 | 0x1FAF0..=0x1FAF8)
}

/// Back-compat name: default colour-emoji characters only.
pub fn is_pictograph(ch: char) -> bool {
    has_emoji_presentation(ch)
}

/// One run of inline text: plain glyphs or a colour emoji.
#[derive(Clone, Debug, PartialEq)]
pub enum Segment {
    Text(String),
    Emoji(char),
}

/// Split text the way the web presents it: emoji-presentation
/// characters and `Emoji` + VS16 are colour emoji; VS15 forces
/// text presentation; everything else is plain text (variation
/// selectors consumed).
pub fn split_color_emoji(text: &str) -> Vec<Segment> {
    let mut out: Vec<Segment> = Vec::new();
    let mut plain = String::new();
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        let vs = match chars.peek() {
            Some('\u{fe0f}') => Some(true),
            Some('\u{fe0e}') => Some(false),
            _ => None,
        };
        let color = match vs {
            Some(true) => is_emoji(ch),
            Some(false) => false,
            None => has_emoji_presentation(ch),
        };
        if vs.is_some() { chars.next(); }
        if color {
            if !plain.is_empty() {
                out.push(Segment::Text(std::mem::take(&mut plain)));
            }
            out.push(Segment::Emoji(ch));
        } else if ch != '\u{fe0f}' && ch != '\u{fe0e}' {
            plain.push(ch);
        }
    }
    if !plain.is_empty() { out.push(Segment::Text(plain)); }
    out
}

/// True when the text carries at least one colour emoji.
pub fn has_color_emoji(text: &str) -> bool {
    split_color_emoji(text).iter()
        .any(|s| matches!(s, Segment::Emoji(_)))
}

#[cfg(test)]
mod tests {
    #[test]
    fn system_emoji_font_yields_png() {
        if super::font_bytes().is_none() { return; }
        // Segoe UI Emoji is COLR/CPAL vector layers (no CBDT strikes
        // to extract): bitmap extraction only applies where the
        // system emoji font carries them (Noto Color Emoji on Linux).
        if super::emoji_png('🌍').is_none() { return; }
        for ch in ['🌍', '🗑', '📤'] {
            let png = super::emoji_png(ch).expect("emoji bitmap");
            assert!(png.starts_with(b"\x89PNG"), "{ch}");
        }
    }

    #[test]
    fn text_presentation_defaults_stay_monochrome() {
        use super::{has_color_emoji, has_emoji_presentation,
                     split_color_emoji, Segment};
        // morning_brief header/rows: no VS16, web paints mono.
        for ch in ['☀', '🌤', '🗓', '🗑', '⚙', '✎', '☰', '▶'] {
            assert!(!has_emoji_presentation(ch), "{ch}");
        }
        for ch in ['🎯', '📄', '📞', '⚡', '📌', '🍅'] {
            assert!(has_emoji_presentation(ch), "{ch}");
        }
        assert!(!has_color_emoji("☀ 2026-12-24"));
        assert!(!has_color_emoji("🌤 Clima desactivado"));
        assert!(!has_color_emoji("🗓 Sin agenda"));
        // VS16 opts into colour, VS15 opts out.
        assert_eq!(split_color_emoji("⚙\u{fe0f} x"),
                   vec![Segment::Emoji('⚙'),
                        Segment::Text(" x".into())]);
        assert_eq!(split_color_emoji("🎯\u{fe0e} x"),
                   vec![Segment::Text("🎯 x".into())]);
        assert!(has_color_emoji("🎯 No projects yet"));
    }
}
