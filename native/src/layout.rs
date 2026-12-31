//! Scene/layout model shared by the host API and the offline fallback.
//!
//! The wire format is the host's own widget_state.json shape
//! (coreframe/routes/scenes.py + widgets.py):
//!   {"scenes": {id: {"name","label","cols","rows",
//!                     "widgets": {ext: {"col","row","w","h","hidden"}}}},
//!    "activeScene": id}
//! with 1-based col/row. Offline, cf-native keeps the same shape in its
//! own state file so a layout made offline can be dropped into the real
//! widget_state.json unchanged; online it persists through
//! PUT /api/scenes/<id>/widgets + POST /api/scenes/activate instead.

use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WidgetPos {
    pub col: usize,
    pub row: usize,
    pub w: usize,
    pub h: usize,
    pub hidden: bool,
}

#[derive(Clone, Debug)]
pub struct Scene {
    pub id: String,
    pub name: String,
    pub label: String,
    /// Scene button image path (/api/scenes/image/...) when the user
    /// uploaded one; wins over the feather `label` like renderSceneBar.
    pub image: Option<String>,
    pub cols: usize,
    pub rows: usize,
    /// (extension id, position), sorted by row then col.
    pub widgets: Vec<(String, WidgetPos)>,
}

impl Scene {
    pub fn pos_of(&self, ext_id: &str) -> Option<WidgetPos> {
        self.widgets.iter().find(|(id, _)| id == ext_id).map(|(_, p)| *p)
    }
}

fn wp(col: usize, row: usize, w: usize, h: usize) -> WidgetPos {
    WidgetPos { col, row, w, h, hidden: false }
}

/// Empty default scene for offline/first-run state. The native shell must
/// not know any extension: the host supplies the real installed layout,
/// and a fresh offline state simply has no cards yet.
pub fn default_scene() -> Scene {
    Scene {
        id: "default".into(), name: "Main".into(), label: "home".into(),
        image: None,
        cols: 12, rows: 6,
        widgets: Vec::new(),
    }
}

fn overlaps(a: &WidgetPos, b: &WidgetPos) -> bool {
    a.col < b.col + b.w && b.col < a.col + a.w
        && a.row < b.row + b.h && b.row < a.row + a.h
}

/// First free spot for a card, shrinking it only when needed (web
/// findFreeSpot: width first, then height, then top-left scan).
/// Hidden widgets and overlayable extensions do not occupy cells.
pub fn find_free_spot<F: Fn(&str) -> bool>(
    scene: &Scene, w: usize, h: usize, overlayable: F,
) -> Option<WidgetPos> {
    if scene.cols == 0 || scene.rows == 0 {
        return None;
    }
    let max_w = w.max(1).min(scene.cols);
    let max_h = h.max(1).min(scene.rows);
    for w2 in (1..=max_w).rev() {
        for h2 in (1..=max_h).rev() {
            for row in 0..=scene.rows - h2 {
                for col in 0..=scene.cols - w2 {
                    let cand = WidgetPos {
                        col, row, w: w2, h: h2, hidden: false,
                    };
                    let blocked = scene.widgets.iter().any(|(id, p)| {
                        !p.hidden && !overlayable(id) && overlaps(&cand, p)
                    });
                    if !blocked {
                        return Some(cand);
                    }
                }
            }
        }
    }
    None
}

/// Try to move `ext_id` so its top-left lands on (col,row), clamped to the
/// grid. Free target: move. Target occupied by exactly one card of the
/// same size: swap. Anything else: refuse (caller snaps the card back).
/// Returns true when the layout changed.
pub fn try_move(scene: &mut Scene, ext_id: &str, col: usize, row: usize) -> bool {
    let Some(cur) = scene.pos_of(ext_id) else { return false };
    let target = WidgetPos {
        col: col.min(scene.cols.saturating_sub(cur.w)),
        row: row.min(scene.rows.saturating_sub(cur.h)),
        ..cur
    };
    if target == cur {
        return false;
    }
    let blockers: Vec<String> = scene.widgets.iter()
        .filter(|(id, p)| id != ext_id && !p.hidden && overlaps(&target, p))
        .map(|(id, _)| id.clone()).collect();
    if blockers.is_empty() {
        set_pos(scene, ext_id, target);
        return true;
    }
    if blockers.len() == 1 {
        if let Some(other) = scene.pos_of(&blockers[0]) {
            if other.w == cur.w && other.h == cur.h {
                set_pos(scene, &blockers[0], WidgetPos {
                    col: cur.col, row: cur.row, ..other });
                set_pos(scene, ext_id, target);
                return true;
            }
        }
    }
    false
}

fn set_pos(scene: &mut Scene, ext_id: &str, pos: WidgetPos) {
    if let Some(slot) = scene.widgets.iter_mut().find(|(id, _)| id == ext_id) {
        slot.1 = pos;
    }
    scene.widgets.sort_by(|a, b| (a.1.row, a.1.col).cmp(&(b.1.row, b.1.col)));
}

/// Offline state file: CF_NATIVE_STATE, else the per-user data dir.
/// Never the host's own widget_state.json: the host owns that file.
pub fn state_path() -> PathBuf {
    if let Ok(p) = std::env::var("CF_NATIVE_STATE") {
        if !p.is_empty() {
            return PathBuf::from(p);
        }
    }
    #[cfg(windows)]
    let base = std::env::var("APPDATA").unwrap_or_else(|_| ".".into());
    #[cfg(not(windows))]
    let base = std::env::var("XDG_DATA_HOME").unwrap_or_else(|_| {
        format!("{}/.local/share", std::env::var("HOME").unwrap_or_default())
    });
    PathBuf::from(base).join("CoreFrame").join("cf-native-state.json")
}

/// Serialize scenes in the host's widget_state.json shape (1-based).
pub fn to_widget_state(scenes: &[Scene], active: &str) -> Value {
    let mut scene_map = serde_json::Map::new();
    for sc in scenes {
        let mut widgets = serde_json::Map::new();
        for (id, w) in &sc.widgets {
            widgets.insert(id.clone(), json!({
                "col": w.col + 1, "row": w.row + 1, "w": w.w, "h": w.h,
                "hidden": w.hidden,
            }));
        }
        scene_map.insert(sc.id.clone(), json!({
            "name": sc.name, "label": sc.label,
            "image": sc.image,
            "cols": sc.cols, "rows": sc.rows, "widgets": Value::Object(widgets),
        }));
    }
    json!({ "scenes": Value::Object(scene_map), "activeScene": active })
}

/// Parse the widget_state.json shape (also accepts the /api/scenes shape,
/// where the active key is "active" instead of "activeScene").
pub fn from_widget_state(v: &Value) -> Option<(Vec<Scene>, String)> {
    let (scenes, _) = crate::host::parse_scenes(v);
    if scenes.is_empty() {
        return None;
    }
    let active = v.get("activeScene").and_then(|a| a.as_str())
        .map(|s| s.to_string())
        .filter(|a| scenes.iter().any(|s| &s.id == a))
        .unwrap_or_else(|| scenes[0].id.clone());
    Some((scenes, active))
}

pub fn load_local() -> Option<(Vec<Scene>, String)> {
    let text = std::fs::read_to_string(state_path()).ok()?;
    from_widget_state(&serde_json::from_str(&text).ok()?)
}

pub fn save_local(scenes: &[Scene], active: &str) -> std::io::Result<()> {
    let path = state_path();
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, to_widget_state(scenes, active).to_string())?;
    std::fs::rename(&tmp, &path)
}

/// Chart history lives beside the native state file, mirroring the web
/// shell's localStorage copy so a restart does not empty every chart.
pub fn chart_history_path() -> PathBuf {
    state_path().with_file_name("cf-native-chart-history.json")
}

pub fn sanitize_chart_history(
    raw: HashMap<String, Vec<f32>>,
) -> HashMap<String, Vec<f32>> {
    raw.into_iter()
        .filter_map(|(key, values)| {
            let mut clean: Vec<f32> = values.into_iter()
                .filter(|v| v.is_finite())
                .map(|v| v.clamp(0.0, 100.0))
                .collect();
            if clean.len() > 30 {
                clean.drain(..clean.len() - 30);
            }
            (!key.is_empty() && !clean.is_empty()).then_some((key, clean))
        })
        .collect()
}

pub fn load_chart_history() -> HashMap<String, Vec<f32>> {
    let Ok(text) = std::fs::read_to_string(chart_history_path()) else {
        return HashMap::new();
    };
    serde_json::from_str(&text)
        .map(sanitize_chart_history)
        .unwrap_or_default()
}

pub fn save_chart_history(
    history: &HashMap<String, Vec<f32>>,
) -> std::io::Result<()> {
    let path = chart_history_path();
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let clean = sanitize_chart_history(history.clone());
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_string(&clean).unwrap_or_default())?;
    std::fs::rename(&tmp, &path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scene_with(widgets: &[(&str, usize, usize, usize, usize)]) -> Scene {
        Scene {
            id: "t".into(), name: "T".into(), label: "home".into(),
            image: None, cols: 12, rows: 6,
            widgets: widgets.iter()
                .map(|(id, c, r, w, h)| (id.to_string(), wp(*c, *r, *w, *h)))
                .collect(),
        }
    }

    #[test]
    fn default_scene_has_no_extension_knowledge() {
        let sc = default_scene();
        assert!(sc.widgets.is_empty());
        assert_eq!((sc.cols, sc.rows), (12, 6));
    }

    #[test]
    fn move_to_free_cell_and_clamp() {
        let mut sc = scene_with(&[("a", 0, 0, 2, 1)]);
        assert!(try_move(&mut sc, "a", 8, 5));
        assert_eq!(sc.pos_of("a").unwrap().col, 8);
        // Clamped inside the 12x6 grid (a is 2x1).
        assert!(try_move(&mut sc, "a", 99, 99));
        let p = sc.pos_of("a").unwrap();
        assert_eq!((p.col, p.row), (10, 5));
    }

    #[test]
    fn swap_same_size_cards() {
        let mut sc = scene_with(&[("left", 0, 5, 2, 1), ("right", 4, 5, 2, 1)]);
        assert!(try_move(&mut sc, "left", 4, 5));
        assert_eq!(sc.pos_of("left").unwrap().col, 4);
        assert_eq!(sc.pos_of("right").unwrap().col, 0);
    }

    #[test]
    fn refuse_overlap_with_different_size() {
        let mut sc = scene_with(&[("small", 10, 3, 2, 1), ("big", 0, 0, 5, 4)]);
        // small (2x1) onto big (5x4): refused, layout untouched.
        assert!(!try_move(&mut sc, "small", 1, 1));
        assert_eq!(sc.pos_of("small").unwrap(), wp(10, 3, 2, 1));
        // No-op move is not a change.
        assert!(!try_move(&mut sc, "small", 10, 3));
    }

    #[test]
    fn widget_state_round_trip_is_host_shaped() {
        let mut scene = scene_with(&[("a", 0, 0, 5, 4), ("b", 6, 5, 2, 1)]);
        scene.id = "default".into();
        scene.image = Some("/api/scenes/image/scene_img_1.png".into());
        let scenes = vec![scene];
        let v = to_widget_state(&scenes, "default");
        // 1-based on disk, like the real widget_state.json.
        assert_eq!(v["scenes"]["default"]["widgets"]["a"]["col"], 1);
        assert_eq!(v["activeScene"], "default");
        let (back, active) = from_widget_state(&v).unwrap();
        assert_eq!(active, "default");
        assert_eq!(back[0].widgets.len(), 2);
        assert_eq!(back[0].pos_of("b").unwrap(), wp(6, 5, 2, 1));
        // The uploaded button image survives an offline save (it used to
        // be rewritten as null).
        assert_eq!(back[0].image.as_deref(),
                   Some("/api/scenes/image/scene_img_1.png"));
    }

    #[test]
    fn free_spot_shrinks_to_fit_like_web() {
        // 3x2 grid, right column fully occupied: 3x2 -> 2x2.
        let mut sc = scene_with(&[("block", 2, 0, 1, 2)]);
        sc.cols = 3; sc.rows = 2;
        let spot = find_free_spot(&sc, 3, 2, |_| false).unwrap();
        assert_eq!(spot, wp(0, 0, 2, 2));
        // 4x3 grid, left 2x2 occupied: full-width stays, height shrinks.
        let mut sc = scene_with(&[("block", 0, 0, 2, 2)]);
        sc.cols = 4; sc.rows = 3;
        let spot = find_free_spot(&sc, 4, 3, |_| false).unwrap();
        assert_eq!(spot, wp(0, 2, 4, 1));
        // Completely full grid: no spot even at 1x1.
        let mut sc = scene_with(&[("all", 0, 0, 2, 1)]);
        sc.cols = 2; sc.rows = 1;
        assert!(find_free_spot(&sc, 2, 1, |_| false).is_none());
    }

    #[test]
    fn free_spot_ignores_hidden_and_overlayable() {
        let mut sc = scene_with(&[
            ("hidden", 0, 0, 2, 2),
            ("overlay", 2, 0, 2, 2),
        ]);
        sc.widgets[0].1.hidden = true;
        sc.cols = 4; sc.rows = 2;
        let spot = find_free_spot(&sc, 2, 2, |id| id == "overlay").unwrap();
        assert_eq!(spot, wp(0, 0, 2, 2));
    }

    #[test]
    fn chart_history_is_sanitized_and_capped_like_web() {
        let mut raw = HashMap::new();
        raw.insert("ext\0cpu".to_string(),
                   (0..35).map(|i| i as f32).collect::<Vec<_>>());
        raw.insert("ext\0ram".to_string(),
                   vec![-5.0, f32::NAN, 50.0, f32::INFINITY, 125.0]);
        raw.insert("".to_string(), vec![1.0]);
        let clean = sanitize_chart_history(raw);
        assert_eq!(clean["ext\0cpu"].len(), 30);
        assert_eq!(clean["ext\0cpu"][0], 5.0);
        assert_eq!(clean["ext\0ram"], vec![0.0, 50.0, 100.0]);
        assert!(!clean.contains_key(""));
    }
}
