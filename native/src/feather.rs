//! Feather icons, drawn as strokes exactly like the web shell.
//!
//! The name -> SVG table is generated from static/js/feather.min.js
//! (native/tools/gen_feather.py) so every name the web icon picker offers
//! (287 in the bundled build) renders natively instead of falling back to
//! a generic file glyph. Feather defaults: viewBox 24, fill none, stroke
//! currentColor, stroke-width 2, round caps/joins; the caller passes the
//! CSS `color` of the site being painted.

use eframe::egui;

use crate::feather_table::FEATHER;

/// SVG inner markup for a feather name, if the bundled feather has it.
pub fn svg(name: &str) -> Option<&'static str> {
    FEATHER.binary_search_by(|(n, _)| (*n).cmp(name))
        .ok().map(|i| FEATHER[i].1)
}

/// Every feather name, sorted (the icon picker grid).
pub fn names() -> impl Iterator<Item = &'static str> {
    FEATHER.iter().map(|(n, _)| *n)
}

/// Manifest/scene icon strings are not always kebab-case feather names:
/// extension.json icons in the wild use camelCase ("alertCircle", "edit2",
/// see _featherIconNames in static/js/widget-control/02-layout.js) and a
/// few aliases the shell itself invented (menu.js getIcon: vault -> lock,
/// chart -> bar-chart-2...). Normalize to the feather name, or None when
/// the string is not an icon at all (emoji label, image path, empty).
pub fn normalize(raw: &str) -> Option<String> {
    let raw = raw.trim();
    if raw.is_empty() || raw.starts_with('/') {
        return None;
    }
    if svg(raw).is_some() {
        return Some(raw.to_string());
    }
    let alias = match raw {
        "gear" => Some("settings"),
        "bolt" => Some("zap"),
        "vault" => Some("lock"),
        "chart" => Some("bar-chart-2"),
        "network" => Some("globe"),
        "disk" => Some("hard-drive"),
        "extension" => Some("box"),
        _ => None,
    };
    if let Some(a) = alias {
        return Some(a.to_string());
    }
    // camelCase / trailing digit -> kebab-case: alertCircle, edit2,
    // barChart2, volume1, share2.
    let mut kebab = String::new();
    for ch in raw.chars() {
        if ch.is_ascii_uppercase() {
            kebab.push('-');
            kebab.push(ch.to_ascii_lowercase());
        } else if ch.is_ascii_digit()
            && kebab.chars().last().is_some_and(|c| c.is_ascii_alphabetic()) {
            kebab.push('-');
            kebab.push(ch);
        } else {
            kebab.push(ch);
        }
    }
    if svg(&kebab).is_some() {
        Some(kebab)
    } else {
        None
    }
}

/// Category fallback, mirroring renderExtIconHtml (02-layout.js).
pub fn category_fallback(category: &str) -> &'static str {
    match category {
        "system" => "monitor",
        "cybersecurity" => "shield",
        "security" => "lock",
        "fun" => "smile",
        "ui" => "layout",
        "media" => "play",
        "ai" => "cpu",
        "processes" => "list",
        "network" => "wifi",
        "disk" => "hard-drive",
        _ => "box",
    }
}

/// Draw a feather icon by name centred at `c`. Returns false (drawing
/// nothing) when the name is unknown, so callers can fall back.
pub fn draw(p: &egui::Painter, name: &str, c: egui::Pos2, size: f32,
            color: egui::Color32) -> bool {
    match svg(name) {
        Some(markup) => { draw_svg(p, markup, c, size, color); true }
        None => false,
    }
}

/// Draw a feather icon rotated `angle` radians clockwise around its
/// centre (the web reload button spins its glyph the same way).
pub fn draw_rotated(p: &egui::Painter, name: &str, c: egui::Pos2, size: f32,
                    color: egui::Color32, angle: f32) -> bool {
    match svg(name) {
        Some(markup) => {
            draw_svg_rot(p, markup, c, size, size, color, angle);
            true
        }
        None => false,
    }
}

/// Draw a feather icon squeezed into a w×h box: a flex item svg
/// shrinks to the button content box on the web (30px button with
/// 10px side padding paints a 10×16 glyph), never overflowing it.
pub fn draw_wh(p: &egui::Painter, name: &str, c: egui::Pos2,
               w: f32, h: f32, color: egui::Color32) -> bool {
    match svg(name) {
        Some(markup) => { draw_svg_wh(p, markup, c, w, h, color); true }
        None => false,
    }
}

/// Draw raw feather SVG inner markup centred at `c`.
pub fn draw_svg(p: &egui::Painter, markup: &str, c: egui::Pos2, size: f32,
                color: egui::Color32) {
    draw_svg_wh(p, markup, c, size, size, color);
}

/// Stroke width for a glyph scaled by `s` (size/24): feather's
/// stroke-width 2, less egui's feathering excess, floored so tiny
/// glyphs stay visible.
fn feather_stroke_width(s: f32) -> f32 {
    (2.0 * s - 0.12).max(0.55)
}

pub fn draw_svg_wh(p: &egui::Painter, markup: &str, c: egui::Pos2,
                   w: f32, h: f32, color: egui::Color32) {
    draw_svg_rot(p, markup, c, w, h, color, 0.0);
}

fn draw_svg_rot(p: &egui::Painter, markup: &str, c: egui::Pos2,
                w: f32, h: f32, color: egui::Color32, angle: f32) {
    let (sx, sy) = (w / 24.0, h / 24.0);
    let s = sx.min(sy);
    let (sin, cos) = angle.sin_cos();
    let pt = |x: f32, y: f32| {
        let (dx, dy) = ((x - 12.0) * sx, (y - 12.0) * sy);
        c + egui::vec2(dx * cos - dy * sin, dx * sin + dy * cos)
    };
    // feather stroke-width 2 in viewBox units, round caps and joins,
    // minus the AA excess egui's 1px feathering adds around every
    // stroke: at a 15px glyph the geometric 1.25px stroke measured
    // 14-25% more ink than Chrome's coverage-accurate SVG stroke
    // (spotzero topbar music/maximize-2), so icons read brighter at
    // the same colour and size. The compensation is a fixed pixel
    // amount, not a ratio: feathering does not scale with the glyph.
    let stroke_w = feather_stroke_width(s);
    let st = egui::Stroke::new(stroke_w, color);
    let stroke_line = |pts: &[(f32, f32)]| {
        // ONE stroked path per polyline, never a segment + filled
        // circle per point: flattened arcs are dense (24 steps over a
        // couple of viewBox units), so at a 12px glyph hundreds of
        // overlapping AA fringes saturate opaque and a thin outline
        // (settings gear) paints as a solid blob ~3px thick where the
        // web stroke is 1px. Round caps are two endpoint circles.
        let mut points: Vec<egui::Pos2> =
            pts.iter().map(|q| pt(q.0, q.1)).collect();
        if points.len() < 2 {
            if let Some(c) = points.first() {
                p.circle_filled(*c, stroke_w / 2.0, color);
            }
            return;
        }
        let closed = points.len() > 2
            && points.first().zip(points.last())
                .is_some_and(|(a, b)| a.distance(*b) < 0.01);
        if closed {
            points.pop();
            p.add(egui::Shape::closed_line(points, st));
        } else {
            let (a, b) = (points[0], points[points.len() - 1]);
            p.add(egui::Shape::line(points, st));
            p.circle_filled(a, stroke_w / 2.0, color);
            p.circle_filled(b, stroke_w / 2.0, color);
        }
    };
    for tag in markup.split('<').skip(1) {
        let name = tag.split_whitespace().next().unwrap_or("");
        match name {
            "line" => stroke_line(&[(attr(tag, "x1"), attr(tag, "y1")),
                                     (attr(tag, "x2"), attr(tag, "y2"))]),
            "polyline" | "polygon" => {
                let v = nums(tag.split("points=\"").nth(1)
                    .and_then(|t| t.split('"').next()).unwrap_or(""));
                let mut pts: Vec<(f32, f32)> =
                    v.chunks(2).filter(|c| c.len() == 2)
                     .map(|c| (c[0], c[1])).collect();
                if name == "polygon" && !pts.is_empty() {
                    pts.push(pts[0]);
                }
                stroke_line(&pts);
            }
            "circle" => {
                p.circle_stroke(pt(attr(tag, "cx"), attr(tag, "cy")),
                                attr(tag, "r") * s, st);
            }
            "ellipse" => {
                // Only `database` uses it in the bundled feather.
                let (cx, cy) = (attr(tag, "cx"), attr(tag, "cy"));
                let (rx, ry) = (attr(tag, "rx"), attr(tag, "ry"));
                let pts: Vec<(f32, f32)> = (0..=32).map(|k| {
                    let a = k as f32 / 32.0 * std::f32::consts::TAU;
                    (cx + rx * a.cos(), cy + ry * a.sin())
                }).collect();
                stroke_line(&pts);
            }
            "rect" => {
                let (x, y) = (attr(tag, "x"), attr(tag, "y"));
                let (w, h, r) = (attr(tag, "width"), attr(tag, "height"),
                                 attr(tag, "rx"));
                let mut pts = Vec::new();
                for (cx, cy, a0) in [(x + w - r, y + r, -90.0f32),
                                     (x + w - r, y + h - r, 0.0),
                                     (x + r, y + h - r, 90.0),
                                     (x + r, y + r, 180.0)] {
                    for k in 0..=6 {
                        let a = (a0 + k as f32 * 15.0).to_radians();
                        pts.push((cx + r * a.cos(), cy + r * a.sin()));
                    }
                }
                if !pts.is_empty() { pts.push(pts[0]); }
                stroke_line(&pts);
            }
            "path" => {
                let d = tag.split("d=\"").nth(1)
                    .and_then(|t| t.split('"').next()).unwrap_or("");
                for line in flatten_path(d) { stroke_line(&line); }
            }
            _ => {}
        }
    }
}

fn attr(tag: &str, name: &str) -> f32 {
    let pat = format!("{name}=\"");
    tag.split(&pat).nth(1)
        .and_then(|s| s.split('"').next())
        .and_then(|s| s.parse().ok()).unwrap_or(0.0)
}

fn nums(s: &str) -> Vec<f32> {
    s.replace(',', " ").split_whitespace()
        .filter_map(|v| v.parse().ok()).collect()
}

/// Flatten one SVG path `d` (M/L/H/V/C/S/A/Z, absolute and relative, the
/// subset feather uses) into polylines in 24x24 space.
fn flatten_path(d: &str) -> Vec<Vec<(f32, f32)>> {
    // SVG number tokeniser: feather packs numbers without separators
    // ("a5 5 0 0 0 7.54.54", "l3-3", ".84.84"), so whitespace splitting
    // silently drops path segments. Scan [+-]?digits[.digits] / .digits
    // with an optional exponent, exactly like an SVG parser.
    #[derive(Clone, Copy, PartialEq)]
    enum Tok { Cmd(char), Num(f32) }
    let chars: Vec<char> = d.chars().collect();
    let mut toks: Vec<Tok> = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let ch = chars[i];
        if ch.is_ascii_alphabetic() {
            toks.push(Tok::Cmd(ch));
            i += 1;
        } else if ch.is_ascii_digit() || ch == '.' || ch == '+' || ch == '-' {
            let start = i;
            if ch == '+' || ch == '-' { i += 1; }
            let mut seen_dot = false;
            while i < chars.len() {
                let c = chars[i];
                if c.is_ascii_digit() {
                    i += 1;
                } else if c == '.' && !seen_dot {
                    seen_dot = true;
                    i += 1;
                } else {
                    break;
                }
            }
            // Exponent, only when it really is one (e/E [+-] digit).
            if i < chars.len() && (chars[i] == 'e' || chars[i] == 'E') {
                let mut j = i + 1;
                if j < chars.len() && (chars[j] == '+' || chars[j] == '-') {
                    j += 1;
                }
                if j < chars.len() && chars[j].is_ascii_digit() {
                    i = j;
                    while i < chars.len() && chars[i].is_ascii_digit() {
                        i += 1;
                    }
                }
            }
            let text: String = chars[start..i].iter().collect();
            if let Ok(n) = text.parse::<f32>() {
                toks.push(Tok::Num(n));
            }
        } else {
            i += 1; // whitespace / comma separator
        }
    }

    let mut lines: Vec<Vec<(f32, f32)>> = Vec::new();
    let mut line: Vec<(f32, f32)> = Vec::new();
    let (mut x, mut y) = (0.0f32, 0.0f32);
    let (mut sx, mut sy) = (0.0f32, 0.0f32);
    let mut prev_c2: Option<(f32, f32)> = None;
    let mut cmd = 'M';
    let mut i = 0;
    while i < toks.len() {
        if let Tok::Cmd(c) = toks[i] {
            cmd = c;
            i += 1;
            if cmd == 'Z' || cmd == 'z' {
                if !line.is_empty() {
                    line.push((sx, sy));
                    lines.push(std::mem::take(&mut line));
                }
                x = sx; y = sy;
                continue;
            }
            if i >= toks.len() { break; }
        }
        let rel = cmd.is_ascii_lowercase();
        let take = |i: &mut usize, n: usize| -> Vec<f32> {
            let mut v = Vec::new();
            while v.len() < n && *i < toks.len() {
                match toks[*i] {
                    Tok::Num(x) => { v.push(x); *i += 1; }
                    Tok::Cmd(_) => break,
                }
            }
            v
        };
        match cmd.to_ascii_uppercase() {
            'M' => {
                let v = take(&mut i, 2);
                if v.len() < 2 { break; }
                if !line.is_empty() { lines.push(std::mem::take(&mut line)); }
                x = if rel { x + v[0] } else { v[0] };
                y = if rel { y + v[1] } else { v[1] };
                sx = x; sy = y;
                line.push((x, y));
                cmd = if rel { 'l' } else { 'L' };
            }
            'L' => {
                let v = take(&mut i, 2);
                if v.len() < 2 { break; }
                x = if rel { x + v[0] } else { v[0] };
                y = if rel { y + v[1] } else { v[1] };
                line.push((x, y));
            }
            'H' => {
                let v = take(&mut i, 1);
                if v.is_empty() { break; }
                x = if rel { x + v[0] } else { v[0] };
                line.push((x, y));
            }
            'V' => {
                let v = take(&mut i, 1);
                if v.is_empty() { break; }
                y = if rel { y + v[0] } else { v[0] };
                line.push((x, y));
            }
            'C' | 'S' => {
                let (c1, v) = if cmd.to_ascii_uppercase() == 'C' {
                    let v = take(&mut i, 6);
                    if v.len() < 6 { break; }
                    let c1 = if rel { (x + v[0], y + v[1]) } else { (v[0], v[1]) };
                    (c1, v[2..].to_vec())
                } else {
                    let v = take(&mut i, 4);
                    if v.len() < 4 { break; }
                    let c1 = match prev_c2 {
                        Some((px, py)) => (2.0 * x - px, 2.0 * y - py),
                        None => (x, y),
                    };
                    (c1, v)
                };
                let c2 = if rel { (x + v[0], y + v[1]) } else { (v[0], v[1]) };
                let end = if rel { (x + v[2], y + v[3]) } else { (v[2], v[3]) };
                for k in 1..=16 {
                    let t = k as f32 / 16.0;
                    let u = 1.0 - t;
                    line.push((
                        u*u*u*x + 3.0*u*u*t*c1.0 + 3.0*u*t*t*c2.0 + t*t*t*end.0,
                        u*u*u*y + 3.0*u*u*t*c1.1 + 3.0*u*t*t*c2.1 + t*t*t*end.1));
                }
                prev_c2 = Some(c2);
                x = end.0; y = end.1;
                continue;
            }
            'A' => {
                let v = take(&mut i, 7);
                if v.len() < 7 { break; }
                let (rx, ry) = (v[0].abs().max(0.01), v[1].abs().max(0.01));
                let (large, sweep) = (v[3] != 0.0, v[4] != 0.0);
                let end = if rel { (x + v[5], y + v[6]) } else { (v[5], v[6]) };
                // Endpoint to centre parametrisation (SVG spec F.6.5),
                // x-axis-rotation is 0 in every feather icon.
                let (dx, dy) = ((x - end.0) / 2.0, (y - end.1) / 2.0);
                let lam = dx*dx/(rx*rx) + dy*dy/(ry*ry);
                let (rx, ry) = if lam > 1.0 {
                    (rx * lam.sqrt(), ry * lam.sqrt()) } else { (rx, ry) };
                let num = (rx*rx*ry*ry - rx*rx*dy*dy - ry*ry*dx*dx).max(0.0);
                let den = rx*rx*dy*dy + ry*ry*dx*dx;
                let co = if den > 0.0 { (num / den).sqrt() } else { 0.0 };
                let sign = if large != sweep { 1.0 } else { -1.0 };
                let cx = sign * co * rx * dy / ry + (x + end.0) / 2.0;
                let cy = -sign * co * ry * dx / rx + (y + end.1) / 2.0;
                let ang = |ux: f32, uy: f32, vx: f32, vy: f32| {
                    let d = ((ux*vx + uy*vy)
                        / ((ux*ux+uy*uy).sqrt() * (vx*vx+vy*vy).sqrt()))
                        .clamp(-1.0, 1.0).acos();
                    if ux*vy - uy*vx < 0.0 { -d } else { d }
                };
                let th1 = ang(1.0, 0.0, (x - cx) / rx, (y - cy) / ry);
                let mut dth = ang((x - cx) / rx, (y - cy) / ry,
                                  (end.0 - cx) / rx, (end.1 - cy) / ry);
                if !sweep && dth > 0.0 { dth -= std::f32::consts::TAU; }
                if sweep && dth < 0.0 { dth += std::f32::consts::TAU; }
                for k in 1..=24 {
                    let t = th1 + dth * k as f32 / 24.0;
                    line.push((cx + rx * t.cos(), cy + ry * t.sin()));
                }
                x = end.0; y = end.1;
            }
            _ => break,
        }
        prev_c2 = None;
    }
    if !line.is_empty() { lines.push(line); }
    lines
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_covers_the_whole_bundled_feather() {
        // 287 icons in static/js/feather.min.js at generation time; the
        // picker list in 03-menus-styles.js must resolve end to end.
        assert_eq!(FEATHER.len(), 287);
        for name in ["home", "cpu", "bar-chart-2", "trash-2", "camera",
                     "maximize-2", "database", "zap-off", "git-pull-request"] {
            assert!(svg(name).is_some(), "missing {name}");
        }
        // Sorted + unique, or binary_search lies.
        assert!(FEATHER.windows(2).all(|w| w[0].0 < w[1].0));
    }

    #[test]
    fn every_icon_flattens_to_something_drawable() {
        for (name, markup) in FEATHER {
            let mut drawable = false;
            for tag in markup.split('<').skip(1) {
                match tag.split_whitespace().next().unwrap_or("") {
                    "line" | "polyline" | "polygon" | "circle" | "ellipse"
                    | "rect" => drawable = true,
                    "path" => {
                        let d = tag.split("d=\"").nth(1)
                            .and_then(|t| t.split('"').next()).unwrap_or("");
                        let lines = flatten_path(d);
                        assert!(lines.iter().all(|l| l.len() >= 2),
                                "{name}: degenerate path {d}");
                        drawable |= !lines.is_empty();
                    }
                    // Closing tags (</polyline>) draw nothing.
                    other if other.starts_with('/') => {}
                    other => panic!("{name}: unhandled tag {other}"),
                }
            }
            assert!(drawable, "{name} draws nothing");
        }
    }

    #[test]
    fn stroke_width_compensates_egui_feathering() {
        // 15px glyph: 1.25px geometric stroke paints ~1.03px wide,
        // the AA fringe makes up the rest like Chrome's coverage.
        assert!((feather_stroke_width(15.0 / 24.0) - 1.13).abs() < 0.01);
        // Large glyphs keep most of their stroke; tiny ones floor.
        assert!(feather_stroke_width(28.0 / 24.0) > 2.0);
        assert_eq!(feather_stroke_width(6.0 / 24.0), 0.55);
    }

    #[test]
    fn normalize_accepts_kebab_camel_and_aliases() {
        assert_eq!(normalize("cpu").as_deref(), Some("cpu"));
        assert_eq!(normalize("alertCircle").as_deref(), Some("alert-circle"));
        assert_eq!(normalize("edit2").as_deref(), Some("edit-2"));
        assert_eq!(normalize("barChart2").as_deref(), Some("bar-chart-2"));
        assert_eq!(normalize("volume1").as_deref(), Some("volume-1"));
        assert_eq!(normalize("gear").as_deref(), Some("settings"));
        assert_eq!(normalize("vault").as_deref(), Some("lock"));
        // Emoji scene labels and image paths are not feather names; the
        // web shell falls back to `file` for them, and so do we.
        assert_eq!(normalize("\u{1f3ae}"), None);
        assert_eq!(normalize("/api/scenes/image/x.png"), None);
        assert_eq!(normalize(""), None);
        assert_eq!(normalize("not-an-icon"), None);
    }
}
