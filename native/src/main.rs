//! CoreFrame native shell (egui). No web engine: one process, dashboard
//! painted natively with visual parity against the web shell.
//!
//! Every colour, radius, size and spacing below is taken from the real CSS
//! of the `development` branch (static/css/palette.css, layout.css,
//! components.css, core-effects.css), not approximated:
//!   --bg-primary #08080f, --bg-secondary #0d0d1a, --bg-tertiary #141428,
//!   --bg-widget rgba(8,12,30,0.88), --border-color #1a1a3e,
//!   --text-primary #c8d6e5, --text-secondary #7a8ba8, --text-muted #c3c3c3,
//!   --accent-cyan #00d4ff, --accent-blue #0088ff, --accent-green #00ff88,
//!   --accent-red #ff3355, --accent-yellow #ffbb00, --accent-orange #ff6600,
//!   --radius-sm 2px, --radius-md 4px, --header-height 40px,
//!   widget border rgba(0,212,255,0.1), hover 0.25 + shadow-md,
//!   scanline overlay rgba(0,212,255,0.015) every 4px, corner glows.
//! Layout mirrors the web grid: 12 columns, gap 8px, main padding 8px 24px,
//! scene cards placed on the same spans as the reference dashboard.
//! Icons are the exact feather SVG contents from the web shell (the full
//! 287-icon table generated from static/js/feather.min.js, feather.rs),
//! flattened to strokes in the CSS colour of each site; the logo is the
//! real static/logo.png, downscaled and embedded. Right-click menus
//! (scene / card / empty), the icon picker and declarative generic cards
//! mirror widget-control/*.js and docs/EXTENSIONS.md widget types.

// GUI subsystem on Windows: without this, cf-native.exe is a console
// binary and Windows opens a cmd window next to the dashboard (the
// launcher's CREATE_NO_WINDOW only covers the spawn, not the subsystem).
#![cfg_attr(windows, windows_subsystem = "windows")]

mod feather;
mod feather_table;
mod host;
mod toolmenu;
mod hotkey;
mod layout;
mod audio;
mod emoji;
mod procicon;

use eframe::egui;
use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::{Duration, Instant};

use host::{Extension, HostClient, MarketItem, Snapshot, WidgetDef};
use layout::{Scene, WidgetPos};

// ---- palette.css, verbatim ----
const BG_PRIMARY: egui::Color32 = egui::Color32::from_rgb(0x08, 0x08, 0x0f);
const BG_SECONDARY: egui::Color32 = egui::Color32::from_rgb(0x0d, 0x0d, 0x1a);
const BG_TERTIARY: egui::Color32 = egui::Color32::from_rgb(0x14, 0x14, 0x28);
// --bg-widget rgba(8,12,30,0.88) composited over --bg-primary
const BG_WIDGET: egui::Color32 = egui::Color32::from_rgb(8, 12, 28);
const BORDER_COLOR: egui::Color32 = egui::Color32::from_rgb(0x1a, 0x1a, 0x3e);
const TEXT_PRIMARY: egui::Color32 = egui::Color32::from_rgb(0xc8, 0xd6, 0xe5);
const TEXT_SECONDARY: egui::Color32 = egui::Color32::from_rgb(0x7a, 0x8b, 0xa8);
const TEXT_MUTED: egui::Color32 = egui::Color32::from_rgb(0xc3, 0xc3, 0xc3);
const ACCENT_BLUE: egui::Color32 = egui::Color32::from_rgb(0x00, 0x88, 0xff);
const ACCENT_CYAN: egui::Color32 = egui::Color32::from_rgb(0x00, 0xd4, 0xff);
const ACCENT_GREEN: egui::Color32 = egui::Color32::from_rgb(0x00, 0xff, 0x88);
const ACCENT_RED: egui::Color32 = egui::Color32::from_rgb(0xff, 0x33, 0x55);
const ACCENT_YELLOW: egui::Color32 = egui::Color32::from_rgb(0xff, 0xbb, 0x00);
const ACCENT_ORANGE: egui::Color32 = egui::Color32::from_rgb(0xff, 0x66, 0x00);
const ACCENT_PURPLE: egui::Color32 = egui::Color32::from_rgb(0x66, 0x44, 0xff);

fn alpha(c: egui::Color32, a: u8) -> egui::Color32 {
    egui::Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), a)
}

/// CSS opacity: scale the colour's own alpha (disabled icon buttons).
/// Paint opacity for a button: the declared `:disabled` opacity
/// while disabled (1.0 when the web declares no dimming, so a plain
/// disabled button stays full white like the host reset), else the
/// base opacity. Hand-written declarative widgets carry no
/// disabled_opacity and keep the host .widget-btn:disabled 0.5.
fn button_opacity(st: &BoxStyle, disabled: bool) -> f32 {
    if disabled {
        st.disabled_opacity.unwrap_or_else(|| st.opacity.min(0.5))
    } else { st.opacity }
}

/// Button label face: CSS font-weight 600 paints bold in the web;
/// the button path must use the bold face like headings do, and
/// measure with it too.
fn button_font(st: &BoxStyle, fs: f32) -> egui::FontId {
    if st.bold {
        egui::FontId::new(fs, egui::FontFamily::Name("bold".into()))
    } else if st.mono.unwrap_or(true) { mono(fs) } else { sans(fs) }
}

fn dim(c: egui::Color32, opacity: f32) -> egui::Color32 {
    if opacity >= 1.0 { return c; }
    // Color32 channels are premultiplied: rgba(255,255,255,0.1)
    // stores r=25, a=25. Rebuilding via from_rgba_unmultiplied(r,g,b,
    // a*opacity) premultiplies a second time (r -> ~1), so a disabled
    // translucent box vanished instead of dimming (metadata download
    // button: web box +10 over the card, native +1). Scale every
    // premultiplied channel by the opacity instead.
    let o = opacity.clamp(0.0, 1.0);
    egui::Color32::from_rgba_premultiplied(
        (c.r() as f32 * o) as u8,
        (c.g() as f32 * o) as u8,
        (c.b() as f32 * o) as u8,
        (c.a() as f32 * o) as u8)
}
// rgba(0,212,255,0.1) widget border, 0.25 on hover (components.css)
fn widget_border(hovered: bool) -> egui::Color32 {
    if hovered { alpha(ACCENT_CYAN, 64) } else { alpha(ACCENT_CYAN, 26) }
}

/// The dashboard is the only full-screen view; Settings, Marketplace
/// and friends are toolmenus over it (toolmenu.rs), like the web shell.
#[derive(PartialEq, Clone, Copy)]
enum View { Dashboard }

#[derive(Clone, Debug)]
struct FloatingWindow {
    ext_id: String,
    pos: egui::Pos2,
    size: egui::Vec2,
}

/// An escalated action the host refused (403): ask the user, then retry.
#[derive(Clone, Debug)]
struct EscalationReq {
    ext_id: String,
    action: String,
    body: Option<serde_json::Value>,
    label: String,
}

/// One destructive action waiting for an explicit "Sí".
#[derive(Clone, Debug)]
struct ConfirmRun {    ext_id: String,
    action: String,
    body: serde_json::Value,
    label: String,
    prompt: String,
}

/// One fetched widget action value, keyed "ext_id\0action".
struct WidgetValue {
    value: Option<serde_json::Value>,
    /// Full host response, for `value_path: "$response.<path>"` (metadata
    /// returned next to `value`, e.g. process_manager's `system`).
    response: Option<serde_json::Value>,
    error: Option<String>,
    fetched: Instant,
    inflight: bool,
}

/// `Instant::now() - secs` clamped to the clock origin: Windows `Instant`
/// can start after boot, so subtracting an hour panics on a fresh machine.
pub(crate) fn backdate(secs: u64) -> Instant {
    let now = Instant::now();
    if secs == 0 {
        return now;
    }
    if let Some(t) = now.checked_sub(Duration::from_secs(secs)) {
        return t;
    }
    let mut lo = 0u64;
    let mut hi = secs;
    while lo < hi {
        let mid = lo + (hi - lo + 1) / 2;
        if now.checked_sub(Duration::from_secs(mid)).is_some() {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    now.checked_sub(Duration::from_secs(lo)).unwrap_or(now)
}

/// Right-click menu (widget-control ctx-menu): scene button, card,
/// empty dashboard, or a dropdown sub-widget's items.
/// One item rendered inside a `repeat` container: its id scopes UI state
/// and its value resolves `$item:` paths and `{field}` labels.
#[derive(Clone)]
struct ItemCtx {
    id: String,
    value: serde_json::Value,
}

struct CtxMenu {
    pos: egui::Pos2,
    kind: MenuKind,
}

#[derive(Clone)]
enum MenuKind {
    Scene(String),
    Card(String),
    Empty,
    Dropdown(String, Vec<host::DropdownItem>),
}

/// One QA synthetic step, injected in argument order.
#[derive(Clone)]
enum SimStep {
    /// Click at a client point; `when` holds it until that widget painted.
    Click { pos: egui::Pos2, when: Option<String> },
    /// Press, move in steps and release.
    Drag { a: egui::Pos2, b: egui::Pos2 },
    /// Wheel event at a client point.
    Wheel { pos: egui::Pos2, dy: f32 },
    /// Typed text (goes to the focused field).
    Text(String),
    /// Key press + release with modifiers (`ctrl+a`, `backspace`, `enter`).
    Key { key: egui::Key, mods: egui::Modifiers },
    /// OS file drop at a client point (path).
    Drop { pos: egui::Pos2, path: String },
}

struct App {
    view: View,
    palette: bool,
    palette_query: String,
    started: Instant,
    clock_base_secs: u64,
    last_poll: Instant,
    screenshot_path: Option<String>,
    frame_hash: u64,
    last_hash: u64,
    stable_frames: u32,
    frames: u32,
    first_frame_ms: Option<u128>,
    logo: Option<egui::TextureHandle>,
    // Host connection + real data (offline = local scenes, same shape).
    host_addr: String,
    host_port: u16,
    connected: bool,
    host_checked: bool,
    host_version: String,
    scenes: Vec<Scene>,
    active_scene: String,
    extensions: Vec<Extension>,
    cmd_tx: Sender<Cmd>,
    msg_rx: Receiver<Msg>,
    last_snapshot: Instant,
    last_local_edit: Instant,
    status_line: String,
    status_until: Instant,
    drag: Option<Drag>,
    edit_mode: bool,
    marketplace: Option<Vec<MarketItem>>,
    marketplace_error: Option<String>,
    marketplace_loading: bool,
    confirm_install: Option<MarketItem>,
    hotkey: hotkey::HotkeyListener,
    hotkey_combo: hotkey::Combo,
    hotkey_status: String,
    simulate_drag: Option<(String, usize, usize)>,
    simulate_drag_done: bool,
    /// QA hook steps (--click/--drag/--wheel/--type), injected in order.
    sim_steps: Vec<SimStep>,
    sim_i: usize,
    sim_phase: usize,
    sim_due: u32,
    /// QA hook (--drag-when ext:id): hold a drag until that widget has
    /// painted its interactive content at least once.
    drag_when: Option<String>,
    /// Scroll offset per scrollable layout container (`ext/scroll/id`).
    scroll_off: HashMap<String, f32>,
    /// One OS file drop per frame: a container and its children would both
    /// see the same drop otherwise.
    drop_handled: bool,
    /// Last frame each widget ran its action: egui paints a frame twice
    /// when sizes settle, and a click would run twice.
    click_guard: HashMap<String, u32>,
    /// QA hook (--wait-widget ext:id): hold the screenshot until that
    /// widget has been painted at least once.
    wait_widget: Option<String>,
    seen_widgets: HashSet<String>,
    /// `autofocus` controls already focused since they appeared, and
    /// those painted last frame: a control that disappears (dialog
    /// closed) is forgotten, so reopening focuses it again like the
    /// web, while a visible one never steals focus back.
    autofocus_seen: HashSet<String>,
    autofocus_painted: HashSet<String>,
    autofocus_painted_prev: HashSet<String>,
    autofocus_last: Option<(String, u32)>,
    // Context menus + panels (scene/card/empty right-click, icon picker,
    // size editor, delete confirmation, hidden widgets, action result).
    ctx_menu: Option<CtxMenu>,
    icon_picker: Option<String>,
    picker_query: String,
    picker_scroll: f32,
    size_editor: Option<(String, usize, usize)>,
    confirm_delete_scene: Option<String>,
    hidden_panel: bool,
    result_panel: Option<(String, String, bool)>,
    // Declarative generic cards: fetched values, input/form state, chart
    // history, and host images (scene buttons, extension icon paths).
    values: HashMap<String, WidgetValue>,
    inputs: HashMap<String, String>,
    /// Last POST body sent by a `query_inputs` data widget (ext/widget -> body).
    query_sent: HashMap<String, String>,
    input_results: HashMap<String, String>,
    form_values: HashMap<String, serde_json::Value>,
    /// Shared action result slots (`ext/slot` -> value) used by tiles/fields
    /// and rendered by generic `media_list` widgets.
    slots: HashMap<String, serde_json::Value>,
    /// Multi-select sets from clickable tiles (`ext/select_key` -> items).
    selected: HashMap<String, Vec<serde_json::Value>>,
    /// Item scope while rendering a `repeat`: id + value, innermost last.
    item_stack: Vec<ItemCtx>,
    /// Container path while painting, for the layout diagnostics.
    path_stack: Vec<String>,
    /// Cached measured content height per repeat (`ext/widget`), kept across
    /// frames because the action value arrives after the first layout.
    repeat_heights: HashMap<String, f32>,
    /// Per-item icon URLs from a column `icon_action` (cache key ->
    /// data URL/path, `None` while loading or after an error, so a
    /// missing icon is requested once, not every frame).
    item_images: HashMap<String, Option<String>>,
    /// Manifest dialog/toolmenu currently open: (ext_id, dialog_id).
    dialog_open: Option<(String, String)>,
    /// Destructive action waiting for the user's confirmation.
    confirm_run: Option<ConfirmRun>,
    /// Action refused by the host's escalation gate, waiting for the answer.
    escalation: Option<EscalationReq>,
    /// Generic floating card window (widget at large size).
    floating: Option<FloatingWindow>,
    /// Last frame screen size (logical points) for centering floating cards.
    screen_size: (f32, f32),
    /// Native audio playback worker + shared state.
    audio: audio::AudioHandle,
    /// Scroll offset for media_list rows.
    media_scroll: f32,
    /// Live terminal scrollback (`ext/widget` -> text) and the last
    /// (seq, gen) already appended from a PTY poll.
    term_buf: HashMap<String, String>,
    term_last: HashMap<String, (i64, u64, usize)>,
    /// VT screen per live terminal (`ext/widget`).
    vt: HashMap<String, VtScreen>,
    /// Raw bytes of host images (needed by the image editor, which works on
    /// pixels, not just the GPU texture).
    image_bytes: HashMap<String, Vec<u8>>,
    /// Decoded editor sources (`url` -> pixels + texture).
    img_edit_cache: HashMap<String, ImgEditSrc>,
    /// Annotation strokes per editor widget.
    img_edit: HashMap<String, ImgEdit>,
    /// Cell a drag started on, per `image_grid` widget (for `drag_action`).
    grid_drag: HashMap<String, usize>,
    /// Press-and-hold buttons currently held (`ext/widget` -> state),
    /// so pointerdown fires once and pointerup/leave fires the release.
    hold_state: HashMap<String, HoldState>,
    /// Editable rows per `array_editor` widget.
    array_edit: HashMap<String, ArrayState>,
    /// Debounced autosave state per `auto_run` button
    /// (`id` -> (last seen input signature, frame it changed, last run signature)).
    autorun: HashMap<String, (String, u32, String)>,
    /// Scroll offset per `array_editor`.
    arr_scroll: HashMap<String, f32>,
    /// Zoom/pan per `image_viewer` widget.
    img_view: HashMap<String, (f32, egui::Vec2)>,
    /// Working canvas per `canvas` widget.
    canvas_state: HashMap<String, CanvasState>,
    /// Open `keys` multi-select popup (one at a time).
    key_popup: Option<KeyPopup>,
    /// Last raw-bytes request per image URL (the editor must not flood).
    img_byte_req: HashMap<String, Instant>,
    /// Last POST-poll time per `ext\0action` (invalidate_values must not
    /// turn a terminal poll into a per-frame request).
    term_polled: HashMap<String, Instant>,
    /// Terminals whose xterm cursor has been initialised by a first
    /// focus (or alternate-buffer switch): before that the web paints
    /// no cursor at all, not even the inactive outline.
    term_cursor_initialized: HashSet<String>,
    /// A terminal_live held keyboard focus last frame: global
    /// shortcuts (Ctrl+K palette) must not steal its keystrokes.
    term_focused: bool,
    // Per-extension "Keep active" (scene_freeze) state for the widget menu.
    keep_active: HashMap<String, bool>,
    /// In-flight button actions (`ext\0action` -> started), painted as a
    /// busy state so a slow action never looks like a dead button.
    pending: HashMap<String, Instant>,
    chart_hist: HashMap<String, Vec<f32>>,
    chart_hist_dirty_since: Option<Instant>,
    images: HashMap<String, Option<egui::TextureHandle>>,
    act_tx: Sender<ActCmd>,
    act_rx: Receiver<ActMsg>,
    // Toolmenus (settings dropdown + panels over the dashboard).
    toolmenu: Option<toolmenu::ToolMenu>,
    tool_anchor: egui::Pos2,
    tool_scroll: f32,
    tool_query: String,
    tool_input: String,
    tool_pending: bool,
    engine_info: Option<serde_json::Value>,
    autostart_info: Option<serde_json::Value>,
    window_mode: String,
    providers: Option<Vec<(String, String)>>,
    provider_items: Option<Vec<MarketItem>>,
    provider_error: Option<String>,
    confirm_provider_install: Option<(String, MarketItem)>,
    confirm_ext: Option<(String, String)>,
    label_editor: Option<(String, String)>,
    restarting: bool,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Edges {
    top: bool,
    bottom: bool,
    left: bool,
    right: bool,
}

impl Edges {
    fn any(&self) -> bool {
        self.top || self.bottom || self.left || self.right
    }
    /// 02-layout.js detectEdges: BORDER = 12px inside the card.
    fn at(rect: egui::Rect, p: egui::Pos2) -> Self {
        const B: f32 = 12.0;
        Edges {
            top: (p.y - rect.min.y).abs() < B,
            bottom: (p.y - rect.max.y).abs() < B,
            left: (p.x - rect.min.x).abs() < B,
            right: (p.x - rect.max.x).abs() < B,
        }
    }
    fn cursor(&self) -> egui::CursorIcon {
        match (self.top || self.bottom, self.left || self.right) {
            (true, true) => {
                if self.top == self.left {
                    egui::CursorIcon::ResizeNwSe
                } else {
                    egui::CursorIcon::ResizeNeSw
                }
            }
            (true, false) => egui::CursorIcon::ResizeVertical,
            (false, true) => egui::CursorIcon::ResizeHorizontal,
            (false, false) => egui::CursorIcon::Grab,
        }
    }
}

#[derive(Clone)]
struct Drag {
    ext_id: String,
    from: WidgetPos,
    pointer: egui::Pos2,
    grab: egui::Vec2,
    /// Empty = move the whole card; otherwise resize from these edges.
    edges: Edges,
    /// Last valid live geometry while resizing.
    current: WidgetPos,
}

fn grid_metrics(main: egui::Rect, cols: usize, rows: usize)
                -> (f32, f32, f32, f32) {
    let cols = cols.clamp(1, 24);
    let rows = rows.clamp(1, 24);
    let gx = main.min.x + 24.0;
    let gy = main.min.y + 8.0;
    let gw = main.width() - 48.0;
    let gh = main.height() - 16.0;
    let col = (gw - (cols - 1) as f32 * 8.0) / cols as f32;
    let row = (gh - (rows - 1) as f32 * 8.0) / rows as f32;
    (gx, gy, col, row)
}

fn grid_cell_rect(main: egui::Rect, cols: usize, rows: usize,
                  c: usize, r: usize, cs: usize, rs: usize) -> egui::Rect {
    let (gx, gy, col, row) = grid_metrics(main, cols, rows);
    egui::Rect::from_min_size(
        egui::pos2(gx + c as f32 * (col + 8.0), gy + r as f32 * (row + 8.0)),
        egui::vec2(cs as f32 * col + (cs - 1) as f32 * 8.0,
                   rs as f32 * row + (rs - 1) as f32 * 8.0))
}

fn grid_pointer_cell(main: egui::Rect, cols: usize, rows: usize,
                     pointer: egui::Pos2) -> (usize, usize) {
    let cols = cols.clamp(1, 24);
    let rows = rows.clamp(1, 24);
    let (gx, gy, col_w, row_h) = grid_metrics(main, cols, rows);
    let col = (((pointer.x - gx) / (col_w + 8.0)).floor() as i32)
        .clamp(0, cols as i32 - 1) as usize;
    let row = (((pointer.y - gy) / (row_h + 8.0)).floor() as i32)
        .clamp(0, rows as i32 - 1) as usize;
    (col, row)
}

fn drag_target_for(main: egui::Rect, scene: &Scene, drag: &Drag)
                   -> Option<(usize, usize)> {
    let (gx, gy, col_w, row_h) = grid_metrics(main, scene.cols, scene.rows);
    let top_left = drag.pointer - drag.grab;
    let col = ((top_left.x - gx) / (col_w + 8.0)).round() as i32;
    let row = ((top_left.y - gy) / (row_h + 8.0)).round() as i32;
    let col = col.clamp(0, (scene.cols - drag.from.w.min(scene.cols)) as i32);
    let row = row.clamp(0, (scene.rows - drag.from.h.min(scene.rows)) as i32);
    Some((col as usize, row as usize))
}

/// 02-layout.js onResizeDrag geometry, clamped to the grid and refused
/// when the live rectangle would overlap another visible card.
fn resize_target_for(main: egui::Rect, scene: &Scene, drag: &Drag,
                     pointer: egui::Pos2) -> WidgetPos {
    let cols = scene.cols.clamp(1, 24);
    let rows = scene.rows.clamp(1, 24);
    let (pcol, prow) = grid_pointer_cell(main, cols, rows, pointer);
    let s = drag.from;
    let mut t = s;
    if drag.edges.right {
        let max_w = cols.saturating_sub(s.col).max(1) as i32;
        t.w = ((pcol as i32 + 1 - s.col as i32).clamp(1, max_w)) as usize;
    }
    if drag.edges.left {
        let max_col = (s.col + s.w.saturating_sub(1)) as i32;
        let delta = s.col as i32 - pcol as i32;
        t.col = (s.col as i32 - delta).clamp(0, max_col) as usize;
        let max_w = cols.saturating_sub(t.col).max(1) as i32;
        t.w = ((s.w as i32 + delta).clamp(1, max_w)) as usize;
    }
    if drag.edges.bottom {
        let max_h = rows.saturating_sub(s.row).max(1) as i32;
        t.h = ((prow as i32 + 1 - s.row as i32).clamp(1, max_h)) as usize;
    }
    if drag.edges.top {
        let max_row = (s.row + s.h.saturating_sub(1)) as i32;
        let delta = s.row as i32 - prow as i32;
        t.row = (s.row as i32 - delta).clamp(0, max_row) as usize;
        let max_h = rows.saturating_sub(t.row).max(1) as i32;
        t.h = ((s.h as i32 + delta).clamp(1, max_h)) as usize;
    }
    t.col = t.col.min(cols.saturating_sub(t.w));
    t.row = t.row.min(rows.saturating_sub(t.h));
    let collides = scene.widgets.iter().any(|(id, p)| {
        id != &drag.ext_id && !p.hidden
            && t.col < p.col + p.w && p.col < t.col + t.w
            && t.row < p.row + p.h && p.row < t.row + t.h
    });
    if collides { drag.current } else { t }
}

enum Cmd {
    Snapshot,
    Activate(String),
    CreateScene,
    SaveWidgets(String, Vec<(String, WidgetPos)>),
    UpdateScene(String, serde_json::Value, String),
    DeleteScene(String),
    Unload(String),
    Marketplace,
    Install(String),
    Tool(toolmenu::ToolCmd),
}

enum Msg {
    Snapshot(Result<Snapshot, String>),
    Activated(Result<(), String>),
    SceneCreated(Result<String, String>),
    Saved(Result<(), String>),
    SceneUpdated(Result<(), String>, String),
    SceneDeleted(String, Result<(), String>),
    Marketplace(Result<Vec<MarketItem>, String>),
    Installed(Result<String, String>),
    Tool(toolmenu::ToolMsg),
}

/// Extension-action worker: a second HostClient so a slow action (30 s
/// host timeout for non-data methods) never blocks snapshots or menus.
enum ActCmd {
    Fetch { key: String, ext: String, action: String },
    Run { ext: String, action: String, body: Option<serde_json::Value>,
          label: String, show_result: bool, input_key: Option<String> },
    ActiveGet { ext: String },
    ActiveSet { ext: String, pinned: bool },
    Image { path: String },
    /// Grant (or deny) an escalated permission, then retry.
    GrantEscalation { ext: String, method: String, once: bool },
}

enum ActMsg {
    Fetched { key: String, ext: String, action: String,
              result: Result<serde_json::Value, String> },
    Ran { ext: String, action: String, body: Option<serde_json::Value>,
          label: String, show_result: bool,
          input_key: Option<String>,
          result: Result<serde_json::Value, String> },
    Granted { ext: String, method: String, once: bool,
              result: Result<serde_json::Value, String> },
    Active { ext: String, pinned: Option<bool>,
             result: Result<bool, String> },
    Image { path: String, result: Result<Vec<u8>, String> },
}

fn spawn_action_worker(host: String, port: u16)
                       -> (Sender<ActCmd>, Receiver<ActMsg>) {
    let (cmd_tx, cmd_rx) = channel::<ActCmd>();
    let (msg_tx, msg_rx) = channel::<ActMsg>();
    // A small pool keeps slow actions (autoruns scan, process list) from
    // blocking every other card's fetch in the single queue, while a
    // per-extension lock keeps each extension's actions ordered (the host
    // starts a lazy extension on its first call and dislikes races).
    let cmd_rx = std::sync::Arc::new(std::sync::Mutex::new(cmd_rx));
    let ext_locks: std::sync::Arc<std::sync::Mutex<
        HashMap<String, std::sync::Arc<std::sync::Mutex<()>>>>> =
        std::sync::Arc::new(std::sync::Mutex::new(HashMap::new()));
    for _ in 0..4 {
        let rx = cmd_rx.clone();
        let msg_tx = msg_tx.clone();
        let host = host.clone();
        let ext_locks = ext_locks.clone();
        std::thread::spawn(move || {
            let mut client = HostClient::new(host, port);
            // Some read-only actions (autoruns scan) take longer than the
            // snapshot client's default; actions have their own worker.
            client.set_timeout(45);
            loop {
                let cmd = {
                    let guard = rx.lock().unwrap_or_else(|e| e.into_inner());
                    guard.recv()
                };
                let Ok(cmd) = cmd else { break };
                let lock_ext = match &cmd {
                    ActCmd::Fetch { ext, .. } | ActCmd::Run { ext, .. } |
                    ActCmd::ActiveGet { ext } | ActCmd::ActiveSet { ext, .. } =>
                        Some(ext.clone()),
                    ActCmd::Image { path } => Some(format!("img\0{path}")),
                    ActCmd::GrantEscalation { ext, .. } => Some(ext.clone()),
                };
                let ext_arc: Option<std::sync::Arc<std::sync::Mutex<()>>> =
                    lock_ext.map(|e| {
                        let mut map = ext_locks.lock()
                            .unwrap_or_else(|err| err.into_inner());
                        map.entry(e).or_insert_with(|| std::sync::Arc::new(
                            std::sync::Mutex::new(()))).clone()
                    });
                let _ext_guard = ext_arc.as_ref().map(|l| {
                    l.lock().unwrap_or_else(|err| err.into_inner())
                });
                let msg = match cmd {
                    ActCmd::Fetch { key, ext, action } => {
                        let result = client.action(&ext, &action, None);
                        ActMsg::Fetched { key, ext, action, result }
                    }
                    ActCmd::Run { ext, action, body, label, show_result,
                                  input_key } => {
                        // Wake a scene-frozen extension first (e.g. a click
                        // right after a scene switch), like menu.js does.
                        client.wake(&ext);
                        let result = client.action(&ext, &action, body.as_ref());
                        ActMsg::Ran { ext, action, body, label, show_result,
                                      input_key, result }
                    }
                    ActCmd::GrantEscalation { ext, method, once } => {
                        let result = client.grant_escalation(&ext, &method, once);
                        ActMsg::Granted { ext, method, once, result }
                    }
                    ActCmd::ActiveGet { ext } => {
                        let result = client.extension_active(&ext).map(|v| {
                            v.get("active").and_then(|a| a.as_bool()).unwrap_or(false)
                        });
                        ActMsg::Active { ext, pinned: None, result }
                    }
                    ActCmd::ActiveSet { ext, pinned } => {
                        let result = client.set_extension_active(&ext, pinned).map(|v| {
                            v.get("active").and_then(|a| a.as_bool()).unwrap_or(pinned)
                        });
                        ActMsg::Active { ext, pinned: Some(pinned), result }
                    }
                    ActCmd::Image { path } => {
                        let result = client.fetch_bytes(&path);
                        ActMsg::Image { path, result }
                    }
                };
                if msg_tx.send(msg).is_err() { break; }
            }
        });
    }
    (cmd_tx, msg_rx)
}

/// Worker thread owning the HostClient: the UI never blocks on HTTP.
fn spawn_host_worker(host: String, port: u16) -> (Sender<Cmd>, Receiver<Msg>) {
    let (cmd_tx, cmd_rx) = channel::<Cmd>();
    let (msg_tx, msg_rx) = channel::<Msg>();
    std::thread::spawn(move || {
        let mut client = HostClient::new(host, port);
        while let Ok(cmd) = cmd_rx.recv() {
            let msg = match cmd {
                Cmd::Snapshot => {
                    let debug = std::env::var("CF_DEBUG_SHOT").is_ok();
                    if debug { eprintln!("snapshot start"); }
                    let started = std::time::Instant::now();
                    let result = client.snapshot();
                    if debug {
                        eprintln!("snapshot end ok={} in {}ms", result.is_ok(),
                                  started.elapsed().as_millis());
                    }
                    Msg::Snapshot(result)
                }
                Cmd::Activate(id) => Msg::Activated(client.activate_scene(&id)),
                Cmd::CreateScene => Msg::SceneCreated(client.create_scene()),
                Cmd::SaveWidgets(id, w) =>
                    Msg::Saved(client.save_widgets(&id, &w)),
                Cmd::UpdateScene(id, fields, what) =>
                    Msg::SceneUpdated(client.update_scene(&id, &fields), what),
                Cmd::DeleteScene(id) => {
                    let r = client.delete_scene(&id);
                    Msg::SceneDeleted(id, r)
                }
                Cmd::Unload(id) => {
                    client.unload(&id);
                    Msg::Saved(Ok(()))
                }
                Cmd::Marketplace => Msg::Marketplace(client.marketplace()),
                Cmd::Install(id) => Msg::Installed(client.install(&id)),
                Cmd::Tool(cmd) => Msg::Tool(cmd.execute(&mut client)),
            };
            if msg_tx.send(msg).is_err() { break; }
        }
    });
    (cmd_tx, msg_rx)
}

impl App {
    fn new(screenshot_path: Option<String>, host_addr: String, host_port: u16,
           hotkey_combo: hotkey::Combo,
           simulate_drag: Option<(String, usize, usize)>,
           drag_when: Option<String>,
           wait_widget: Option<String>,
           sim_steps: Vec<SimStep>) -> Self {
        // Local clock base, read once; then ticked by elapsed time.
        let clock_base_secs = std::process::Command::new("date")
            .arg("+%H:%M:%S").output().ok()
            .and_then(|o| String::from_utf8(o.stdout).ok())
            .and_then(|s| {
                let p: Vec<u64> = s.trim().split(':')
                    .filter_map(|v| v.parse().ok()).collect();
                if p.len() == 3 { Some(p[0] * 3600 + p[1] * 60 + p[2]) } else { None }
            }).unwrap_or(0);
        let mut app = App {
            view: View::Dashboard, palette: false, palette_query: String::new(),
            started: Instant::now(), clock_base_secs,
            last_poll: backdate(2),
            screenshot_path, frames: 0, first_frame_ms: None, logo: None,
            frame_hash: 0, last_hash: 0, stable_frames: 0,
            host_addr: host_addr.clone(), host_port,
            connected: false, host_checked: false, host_version: String::new(),
            scenes: Vec::new(), active_scene: String::new(),
            extensions: Vec::new(),
            cmd_tx: channel().0, msg_rx: channel().1,
            last_snapshot: backdate(60),
            last_local_edit: backdate(60),
            status_line: String::new(), status_until: Instant::now(),
            drag: None, edit_mode: false, marketplace: None, marketplace_error: None,
            marketplace_loading: false, confirm_install: None,
            hotkey: hotkey::spawn(hotkey_combo.clone()),
            hotkey_combo, hotkey_status: "registering".into(),
            simulate_drag, simulate_drag_done: false,
            drag_when, seen_widgets: HashSet::new(),
            autofocus_seen: HashSet::new(), autofocus_painted: HashSet::new(),
            autofocus_painted_prev: HashSet::new(), autofocus_last: None,
            wait_widget,
            sim_steps, sim_i: 0, sim_phase: 0, sim_due: 220,
            scroll_off: HashMap::new(),
            drop_handled: false,
            click_guard: HashMap::new(),
            ctx_menu: None, icon_picker: None, picker_query: String::new(),
            picker_scroll: 0.0, size_editor: None,
            confirm_delete_scene: None, hidden_panel: false,
            result_panel: None, values: HashMap::new(),
            inputs: HashMap::new(), query_sent: HashMap::new(),
            input_results: HashMap::new(),
            form_values: HashMap::new(),
            slots: HashMap::new(),
            selected: HashMap::new(),
            item_stack: Vec::new(),
            path_stack: Vec::new(),
            repeat_heights: HashMap::new(),
            item_images: HashMap::new(),
            dialog_open: None,
            confirm_run: None,
            escalation: None,
            floating: None,
            screen_size: (1600.0, 1000.0),
            audio: audio::spawn(host_addr.clone(), host_port),
            media_scroll: 0.0,
            term_buf: HashMap::new(),
            term_last: HashMap::new(),
            vt: HashMap::new(),
            image_bytes: HashMap::new(),
            img_edit_cache: HashMap::new(),
            img_edit: HashMap::new(),
            grid_drag: HashMap::new(),
            hold_state: HashMap::new(),
            array_edit: HashMap::new(),
            autorun: HashMap::new(),
            arr_scroll: HashMap::new(),
            img_view: HashMap::new(),
            canvas_state: HashMap::new(),
            key_popup: None,
            img_byte_req: HashMap::new(),
            term_polled: HashMap::new(),
            term_cursor_initialized: HashSet::new(),
            term_focused: false,
            keep_active: HashMap::new(),
            pending: HashMap::new(),
            chart_hist: layout::load_chart_history(),
            chart_hist_dirty_since: None,
            images: HashMap::new(),
            act_tx: channel().0, act_rx: channel().1,
            toolmenu: None, tool_anchor: egui::pos2(1560.0, 40.0),
            tool_scroll: 0.0, tool_query: String::new(),
            tool_input: String::new(), tool_pending: false,
            engine_info: None, autostart_info: None,
            window_mode: "windowed".into(), providers: None,
            provider_items: None, provider_error: None,
            confirm_provider_install: None, confirm_ext: None,
            label_editor: None, restarting: false,
        };
        // Offline first paint: local state file (host widget_state shape)
        // or the reference layout. The host snapshot replaces it on connect.
        let (scenes, active) = layout::load_local()
            .unwrap_or_else(|| (vec![layout::default_scene()], "default".into()));
        app.scenes = scenes;
        app.active_scene = active;
        let (cmd_tx, msg_rx) = spawn_host_worker(host_addr.clone(), host_port);
        app.cmd_tx = cmd_tx;
        app.msg_rx = msg_rx;
        let (act_tx, act_rx) = spawn_action_worker(host_addr, host_port);
        app.act_tx = act_tx;
        app.act_rx = act_rx;
        let _ = app.cmd_tx.send(Cmd::Snapshot);
        app.last_snapshot = Instant::now();
        app.poll();
        app
    }

    fn clock(&self) -> String {
        let s = (self.clock_base_secs + self.started.elapsed().as_secs()) % 86400;
        format!("{:02}:{:02}:{:02}", s / 3600, (s / 60) % 60, s % 60)
    }

    fn toast(&mut self, text: String) {
        self.status_line = text;
        self.status_until = Instant::now() + Duration::from_secs(6);
    }

    /// A button action in flight (worker still running, < 60 s).
    fn is_pending(&self, ext_id: &str, action: &str) -> bool {
        if action.is_empty() { return false; }
        self.pending.get(&format!("{ext_id}\0{action}"))
            .map(|t| t.elapsed() < Duration::from_secs(60))
            .unwrap_or(false)
    }

    fn active(&self) -> Option<&Scene> {
        self.scenes.iter().find(|s| s.id == self.active_scene)
            .or_else(|| self.scenes.first())
    }

    fn ext(&self, id: &str) -> Option<&Extension> {
        self.extensions.iter().find(|e| e.id == id)
    }

    /// Persist current layout: host API when connected, local state file
    /// (same widget_state.json shape) when offline.
    fn persist_layout(&mut self) {
        self.last_local_edit = Instant::now();
        if self.connected {
            if let Some(sc) = self.active().cloned() {
                let _ = self.cmd_tx.send(
                    Cmd::SaveWidgets(sc.id.clone(), sc.widgets.clone()));
            }
        } else {
            match layout::save_local(&self.scenes, &self.active_scene) {
                Ok(()) => self.toast(format!(
                    "offline: layout saved to {}", layout::state_path().display())),
                Err(e) => self.toast(format!("could not save layout: {e}")),
            }
        }
    }

    fn switch_scene(&mut self, id: &str) {
        if !self.scenes.iter().any(|s| s.id == id) {
            return;
        }
        // Clicking the active scene still returns to the dashboard and
        // closes any toolmenu: Settings opened from a non-default scene
        // used to trap the user there (only another scene responded).
        self.close_toolmenu();
        if id == self.active_scene {
            self.view = View::Dashboard;
            return;
        }
        self.edit_mode = false;
        self.drag = None;
        self.active_scene = id.to_string();
        self.view = View::Dashboard;
        self.last_local_edit = Instant::now();
        if self.connected {
            let _ = self.cmd_tx.send(Cmd::Activate(id.to_string()));
        } else {
            let _ = layout::save_local(&self.scenes, &self.active_scene);
        }
    }

    fn add_scene(&mut self) {
        if self.connected {
            let _ = self.cmd_tx.send(Cmd::CreateScene);
        } else {
            let mut n = self.scenes.len() + 1;
            let mut id = format!("scene_{n}");
            while self.scenes.iter().any(|s| s.id == id) {
                n += 1; id = format!("scene_{n}");
            }
            self.scenes.push(Scene {
                id: id.clone(), name: format!("Scene {n}"),
                label: "home".into(), image: None, cols: 12, rows: 6,
                widgets: Vec::new(),
            });
            self.switch_scene(&id);
        }
    }

    fn request_marketplace(&mut self) {
        if !self.connected {
            self.marketplace_error = Some(format!(
                "host offline ({}:{}): marketplace needs the CoreFrame host",
                self.host_addr, self.host_port));
            return;
        }
        self.marketplace_loading = true;
        self.marketplace_error = None;
        let _ = self.cmd_tx.send(Cmd::Marketplace);
    }

    /// Drain host-worker messages and the global-hotkey channel.
    fn pump(&mut self, ctx: &egui::Context) {
        while let Ok(status) = self.hotkey.status.try_recv() {
            self.hotkey_status = status;
        }
        while self.hotkey.presses.try_recv().is_ok() {
            self.palette = !self.palette;
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        }
        // Re-check the host every 5 s: connect late, notice it going away.
        if self.last_snapshot.elapsed() > Duration::from_secs(5) {
            self.last_snapshot = Instant::now();
            let _ = self.cmd_tx.send(Cmd::Snapshot);
        }
        while let Ok(msg) = self.msg_rx.try_recv() {
            match msg {
                Msg::Snapshot(Ok(snap)) => {
                    let first = !self.connected;
                    self.connected = true;
                    self.host_checked = true;
                    self.host_version = snap.version;
                    self.extensions = snap.extensions;
                    // Adopt host scenes on connect; afterwards only when
                    // the user is not mid-edit, so a poll never undoes a drag.
                    let idle = self.drag.is_none()
                        && self.last_local_edit.elapsed() > Duration::from_secs(10);
                    if first || idle {
                        if !snap.scenes.is_empty() {
                            self.scenes = snap.scenes;
                            // Adopt the host active scene only on first
                            // connect (or if ours vanished): a 5 s poll
                            // must never yank the user to another scene.
                            if first
                                || !self.scenes.iter()
                                    .any(|s| s.id == self.active_scene) {
                                self.active_scene = snap.active;
                            }
                        }
                    }
                    if first {
                        self.toast(format!(
                            "connected to CoreFrame host {}:{} (v{})",
                            self.host_addr, self.host_port, self.host_version));
                        if self.toolmenu
                            == Some(toolmenu::ToolMenu::Marketplace)
                            && self.marketplace.is_none() {
                            self.request_marketplace();
                        }
                        self.maybe_simulate_drag();
                    }
                }
                Msg::Snapshot(Err(e)) => {
                    self.host_checked = true;
                    if self.connected {
                        self.toast(format!("host lost: {e} (offline mode)"));
                    }
                    self.connected = false;
                    self.maybe_simulate_drag();
                }
                Msg::Activated(Ok(())) => {}
                Msg::Activated(Err(e)) =>
                    self.toast(format!("scene switch not saved: {e}")),
                Msg::SceneCreated(Ok(id)) => {
                    self.last_snapshot = backdate(60);
                    self.active_scene = id;
                    self.view = View::Dashboard;
                }
                Msg::SceneCreated(Err(e)) =>
                    self.toast(format!("could not create scene: {e}")),
                Msg::Saved(Ok(())) =>
                    self.toast("layout saved on host".into()),
                Msg::Saved(Err(e)) =>
                    self.toast(format!("layout not saved: {e}")),
                Msg::Marketplace(Ok(items)) => {
                    self.marketplace_loading = false;
                    self.marketplace = Some(items);
                }
                Msg::Marketplace(Err(e)) => {
                    self.marketplace_loading = false;
                    self.marketplace_error = Some(e);
                }
                Msg::Installed(Ok(text)) => {
                    self.toast(text);
                    self.last_snapshot = backdate(60);
                }
                Msg::Installed(Err(e)) =>
                    self.toast(format!("install failed: {e}")),
                Msg::SceneUpdated(Ok(()), what) => {
                    self.toast(what);
                    self.last_snapshot = backdate(60);
                }
                Msg::SceneUpdated(Err(e), _) =>
                    self.toast(format!("scene not updated: {e}")),
                Msg::SceneDeleted(id, Ok(())) => {
                    self.scenes.retain(|sc| sc.id != id);
                    if self.active_scene == id {
                        self.active_scene = self.scenes.first()
                            .map(|sc| sc.id.clone()).unwrap_or_default();
                    }
                    self.toast(format!("scene {id} deleted"));
                    self.last_snapshot = backdate(60);
                }
                Msg::SceneDeleted(_, Err(e)) =>
                    self.toast(format!("scene not deleted: {e}")),
                Msg::Tool(msg) => self.handle_tool_msg(msg),
            }
        }
        self.pump_actions(ctx);
    }

    fn flush_chart_history(&mut self) {
        if self.chart_hist_dirty_since.take().is_some() {
            let _ = layout::save_chart_history(&self.chart_hist);
        }
    }

    /// Drain the extension-action worker: widget values, button/menu
    /// results, host images.
    fn pump_actions(&mut self, ctx: &egui::Context) {
        while let Ok(msg) = self.act_rx.try_recv() {
            match msg {
                ActMsg::Fetched { key, result, .. } => {
                    let entry = self.values.entry(key.clone())
                        .or_insert(WidgetValue {
                            value: None, response: None, error: None,
                            fetched: Instant::now(), inflight: false });
                    entry.inflight = false;
                    entry.fetched = Instant::now();
                    match result {
                        Ok(full) => {
                            let v = full.get("value").cloned()
                                .unwrap_or_else(|| full.clone());
                            entry.response = Some(full);
                            entry.error = None;
                            // Chart history (web keeps 30 points).
                            if let Some(n) = parse_percent_value(&v) {
                                let hist = self.chart_hist
                                    .entry(key.clone()).or_default();
                                hist.push(n);
                                if hist.len() > 30 { hist.remove(0); }
                                if self.chart_hist_dirty_since.is_none() {
                                    self.chart_hist_dirty_since =
                                        Some(Instant::now());
                                }
                            }
                            entry.value = Some(v);
                        }
                        Err(e) => entry.error = Some(e),
                    }
                }
                ActMsg::Ran { ext, action, body, label, show_result, input_key, result } => {
                    self.pending.remove(&format!("{ext}\0{action}"));
                    if std::env::var("CF_DEBUG_TEXT").is_ok() {
                        let txt = match &result {
                            Ok(v) => {
                                let s = v.to_string();
                                format!("ok {}", &s[..s.len().min(90)])
                            }
                            Err(e) => format!("err {e}"),
                        };
                        eprintln!("action {ext} {action} body={:?} -> {txt}", body);
                    }
                    match result {
                        Ok(v) => {
                            let value = v.get("value").cloned()
                                .unwrap_or_else(|| v.clone());
                            let mut handled = false;
                            if let Some(key) = &input_key {
                                if let Some(cache_key) =
                                    key.strip_prefix("itemimg:") {
                                    // Per-item icon URL: cache it, no
                                    // toast and no value invalidation
                                    // (that would refetch the table
                                    // once per icon).
                                    let url = value.as_str()
                                        .map(|s| s.to_string())
                                        .filter(|s| !s.is_empty());
                                    self.item_images.insert(
                                        cache_key.to_string(), url);
                                    handled = true;
                                } else if let Some(slot) = key.strip_prefix("slot:") {
                                    // `slot:name|append` accumulates results
                                    // into an array (multi-file drops).
                                    let (slot, mode) = slot.split_once('|')
                                        .map(|(a, b)| (a, b))
                                        .unwrap_or((slot, ""));
                                    let sk = format!("{}/{}", ext, slot);
                                    if mode == "append" || mode == "prepend" {
                                        let mut arr = self.slots.get(&sk)
                                            .and_then(|v| v.as_array()).cloned()
                                            .unwrap_or_default();
                                        // Web insertBefore(firstChild):
                                        // newest result first.
                                        if mode == "prepend" {
                                            arr.insert(0, value.clone());
                                        } else {
                                            arr.push(value.clone());
                                        }
                                        self.slots.insert(sk,
                                            serde_json::Value::Array(arr));
                                    } else {
                                        self.slots.insert(sk, value.clone());
                                    }
                                    handled = true;
                                } else if let Some(fill) = key.strip_prefix("fill:") {
                                    let (target, path) = fill.split_once('|')
                                        .unwrap_or((fill, ""));
                                    let src = if path.is_empty() { value.clone() } else {
                                        resolve_path(&value, path).cloned()
                                            .unwrap_or(serde_json::Value::Null)
                                    };
                                    let txt = src.as_str().map(|s| s.to_string())
                                        .unwrap_or_else(|| format_action_value(&src));
                                    self.inputs.insert(target.to_string(), txt);
                                    handled = true;
                                } else if let Some(act) = key.strip_prefix("value:") {
                                    let full = format!("{ext}\0{act}");
                                    let entry = self.values.entry(full).or_insert(
                                        WidgetValue { value: None, response: None, error: None,
                                                      fetched: Instant::now(),
                                                      inflight: false });
                                    entry.inflight = false;
                                    entry.fetched = Instant::now();
                                    entry.error = None;
                                    entry.value = Some(value.clone());
                                    entry.response = Some(v.clone());
                                    handled = true;
                                }
                            }
                            if !handled {
                                if show_result
                                    && value.get("saved").is_some()
                                    && value.get("total").is_some() {
                                    // Batch save: web toasts
                                    // `Saved 3/3 to <folder>`, not a
                                    // raw JSON result panel.
                                    if let Some(summary) =
                                        result_summary(&value) {
                                        self.toast(summary);
                                    }
                                } else if show_result {
                                    self.tool_scroll = 0.0;
                                    self.result_panel = Some((
                                        label.clone(),
                                        format_action_value(&value), false));
                                } else if let Some(key) = &input_key {
                                    self.input_results.insert(
                                        key.clone(), format_action_value(&value));
                                } else if let Some(text) = value.as_str() {
                                    if !text.is_empty() {
                                        self.toast(text.to_string());
                                    }
                                } else if let Some(msg) = value.get("message")
                                    .and_then(|m| m.as_str()) {
                                    if !msg.is_empty() {
                                        self.toast(msg.to_string());
                                    }
                                } else if let Some(summary) = result_summary(&value) {
                                    // Object results used to be silent: a
                                    // successful button looked dead.
                                    self.toast(format!("{label}: {summary}"));
                                }
                            }
                        }
                        Err(e) => {
                            if e.contains("Escalation required") {
                                self.escalation = Some(EscalationReq {
                                    ext_id: ext.clone(),
                                    action: action.clone(),
                                    body: body.clone(),
                                    label: label.clone(),
                                });
                                continue;
                            }
                            let is_value = input_key.as_ref()
                                .map(|k| k.starts_with("value:")).unwrap_or(false);
                            if is_value {
                                if let Some(act) = input_key.as_ref()
                                    .and_then(|k| k.strip_prefix("value:")) {
                                    let full = format!("{ext}\0{act}");
                                    let entry = self.values.entry(full).or_insert(
                                        WidgetValue { value: None, response: None, error: None,
                                                      fetched: Instant::now(),
                                                      inflight: false });
                                    entry.inflight = false;
                                    entry.fetched = Instant::now();
                                    entry.value = None;
                                    entry.error = Some(e.clone());
                                }
                            }
                            let is_itemimg = input_key.as_ref()
                                .map(|k| k.starts_with("itemimg:"))
                                .unwrap_or(false);
                            let special = is_value || input_key.as_ref().map(|k| {
                                k.starts_with("slot:") || k.starts_with("fill:")
                            }).unwrap_or(false);
                            if is_itemimg {
                                // Icon stays blank; the cache entry
                                // already prevents a retry loop.
                            } else if special {
                                self.toast(format!("{label}: {e}"));
                            } else if show_result {
                                self.tool_scroll = 0.0;
                                self.result_panel =
                                    Some((label.clone(), e, true));
                            } else if let Some(key) = &input_key {
                                self.input_results.insert(key.clone(), e);
                            } else {
                                self.toast(format!("{label}: {e}"));
                            }
                        }
                    }
                    // Whatever the action changed, the card re-reads it
                    // (icon fetches changed nothing). A `value:` run is
                    // a data fetch (query_inputs POST), not a mutation:
                    // invalidating cleared query_sent, so the widget
                    // re-POSTed on the response, forever.
                    if !input_key.as_ref()
                        .map(|k| k.starts_with("itemimg:")
                             || k.starts_with("value:"))
                        .unwrap_or(false) {
                        self.invalidate_values(&ext);
                    }
                }
                ActMsg::Active { ext, pinned, result } => {
                    match result {
                        Ok(active) => {
                            self.keep_active.insert(ext, active);
                            if let Some(want) = pinned {
                                self.toast(if want {
                                    "Kept active until CoreFrame closes".into()
                                } else {
                                    "Can freeze again when its scene is inactive".into()
                                });
                            }
                        }
                        Err(e) => {
                            if pinned.is_some() {
                                self.toast(format!("Keep active: {e}"));
                            }
                        }
                    }
                }
                ActMsg::Granted { ext, method, once, result } => {
                    let _ = once;
                    match result {
                        Ok(_) => {
                            if let Some(run) = self.escalation.take() {
                                self.toast(format!("Permiso concedido para {}",
                                                   run.action));
                                self.run_action(&run.ext_id, &run.action,
                                                run.body, &run.label, false, None);
                            }
                        }
                        Err(e) => self.toast(format!("Escalación {method}: {e}")),
                    }
                }
                ActMsg::Image { path, result } => {
                    if std::env::var("CF_DEBUG_EDIT").is_ok() {
                        eprintln!("img msg path_len={} sum={} ok={}",
                                  path.len(), path.bytes().map(|b| b as u32).sum::<u32>() % 100000, result.is_ok());
                    }
                    let texture = result.ok().and_then(|bytes| {
                        self.image_bytes.insert(path.clone(), bytes.clone());
                        if self.image_bytes.len() > 48 {
                            if let Some(old) = self.image_bytes.keys()
                                .find(|k| *k != &path).cloned() {
                                self.image_bytes.remove(&old);
                            }
                        }
                        let img = image::load_from_memory(&bytes).ok()?;
                        let rgba = img.to_rgba8();
                        let size = [rgba.width() as usize,
                                    rgba.height() as usize];
                        let color = egui::ColorImage::from_rgba_unmultiplied(
                            size, rgba.as_raw());
                        Some(ctx.load_texture(
                            format!("host-img-{path}"), color,
                            egui::TextureOptions::LINEAR))
                    });
                    self.images.insert(path, texture);
                }
            }
        }
    }

    /// Mark one extension's fetched values stale so the next paint
    /// re-reads them (manual refresh, after a button/menu action).
    fn invalidate_values(&mut self, ext_id: &str) {
        let prefix = format!("{ext_id}\0");
        for (key, entry) in self.values.iter_mut() {
            if key.starts_with(&prefix) {
                entry.fetched = backdate(3600);
            }
        }
        // Query-driven widgets re-POST their current inputs after any action.
        let qp = format!("{ext_id}/");
        self.query_sent.retain(|k, _| !k.starts_with(&qp));
    }

    fn refresh_extension(&mut self, ext_id: &str) {
        self.invalidate_values(ext_id);
        self.last_snapshot = backdate(60);
        self.toast(format!("refreshing {ext_id}\u{2026}"));
    }

    /// Run an extension action from a button / click_action / menu item /
    /// dropdown / input / form. show_result = menu.js result panel.
    fn run_action(&mut self, ext: &str, action: &str,
                  body: Option<serde_json::Value>, label: &str,
                  show_result: bool, input_key: Option<String>) {
        if !self.connected {
            self.toast("host offline: action needs the CoreFrame host".into());
            return;
        }
        let _ = self.act_tx.send(ActCmd::Run {
            ext: ext.to_string(), action: action.to_string(), body,
            label: label.to_string(), show_result, input_key });
        self.pending.insert(format!("{ext}\0{action}"), Instant::now());
    }

    /// OS file drops on a widget that declares `file_action` (runs it with
    /// `{name, data_url, path}`) or `file_field` (stores the path).
    fn handle_file_drop(&mut self, ui: &egui::Ui, rect: egui::Rect,
                        ext: &Extension, w: &WidgetDef) {
        if w.file_action.is_empty() && w.file_field.is_empty() { return; }
        if self.drop_handled { return; }
        let (dropped, hovering, pos) = ui.ctx().input(|i| (
            i.raw.dropped_files.clone(),
            !i.raw.hovered_files.is_empty(),
            i.pointer.hover_pos()));
        let Some(pos) = pos else { return };
        if !rect.contains(pos) { return; }
        if !dropped.is_empty() { self.drop_handled = true; }
        if hovering {
            ui.painter().rect_stroke(rect, 4.0,
                egui::Stroke::new(1.5_f32, alpha(ACCENT_CYAN, 200)),
                egui::StrokeKind::Inside);
        }
        let Some(f) = dropped.first() else { return };
        let name = if !f.name.is_empty() { f.name.clone() }
            else { f.path.as_ref().and_then(|p| p.file_name())
                .map(|n| n.to_string_lossy().into_owned()).unwrap_or_default() };
        let path = f.path.as_ref().map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default();
        let bytes: Option<Vec<u8>> = f.bytes.as_ref().map(|b| b.to_vec())
            .or_else(|| f.path.as_ref().and_then(|p| std::fs::read(p).ok()));
        if !w.file_field.is_empty() {
            self.inputs.insert(format!("{}/{}", ext.id, w.file_field),
                               if path.is_empty() { name.clone() } else { path.clone() });
        }
        // Every dropped file is processed, not just the first (multi-file
        // drops on an upload zone).
        if !w.file_action.is_empty() {
            for f in dropped {
                let name = if !f.name.is_empty() { f.name.clone() }
                    else { f.path.as_ref().and_then(|p| p.file_name())
                        .map(|n| n.to_string_lossy().into_owned()).unwrap_or_default() };
                let path = f.path.as_ref().map(|p| p.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let bytes: Option<Vec<u8>> = f.bytes.as_ref().map(|b| b.to_vec())
                    .or_else(|| f.path.as_ref().and_then(|p| std::fs::read(p).ok()));
                if let Some(bytes) = bytes {
                    let data_url = format!("data:{};base64,{}",
                                           mime_for_name(&name), encode_base64(&bytes));
                    let body = serde_json::json!({
                        "name": name, "data_url": data_url, "path": path });
                    let slot_key = if w.slot.is_empty() { None }
                        else if w.slot_append {
                            Some(format!("slot:{}|append", w.slot))
                        } else { Some(format!("slot:{}", w.slot)) };
                    if std::env::var("CF_DEBUG_RECTS").is_ok() {
                        eprintln!("file drop {} -> {} ({} bytes)", path,
                                  w.file_action, bytes.len());
                    }
                    self.run_action(&ext.id, &w.file_action, Some(body),
                                    &w.file_action, w.show_result, slot_key);
                }
            }
        }
    }

    /// Visibility of a layout node: CSS-like `visible` plus declarative
    /// `visible_when` / `hide_when` conditions over the bound action value
    /// or local UI state (`"$state:key"`). Widgets hidden this way take no
    /// space, like `display:none`.
    fn node_visible(&mut self, ext: &Extension, w: &WidgetDef) -> bool {
        if let Some(false) = sty_val(&w.style, &["visible"]).and_then(|v| v.as_bool()) {
            return false;
        }
        let vis = sty_val(&w.style, &["visible_when", "visibleWhen"]).cloned();
        let vis_any = sty_val(&w.style, &["visible_when_any", "visibleWhenAny"])
            .cloned();
        let hide = sty_val(&w.style, &["hide_when", "hideWhen"]).cloned();
        if vis.is_none() && vis_any.is_none() && hide.is_none() {
            return true;
        }
        let cond_action = {
            let a = if !w.watch_action.is_empty() {
                w.watch_action.as_str()
            } else {
                w.action.as_str()
            };
            a.to_string()
        };
        let needs_value = [&vis, &hide].iter().any(|c| {
            c.as_ref().and_then(|o| o.as_object()).map(|obj| {
                obj.keys().any(|k| !k.starts_with("$state:") && !k.starts_with("$item:")
                               && !k.starts_with("$data:") && !k.starts_with("$slot:"))
            }).unwrap_or(false)
        });
        // `$data:<action>.<path>`: fetch the action and keep the resolved value.
        // `{widget-id}` segments resolve from sibling inputs, like value_path.
        let mut data_values: HashMap<String, serde_json::Value> = HashMap::new();
        let vis_any_conds: Vec<serde_json::Value> = vis_any.as_ref()
            .and_then(|v| v.as_array()).cloned().unwrap_or_default();
        for cond in [&vis, &hide].into_iter().flatten()
            .chain(vis_any_conds.iter()) {
            let Some(obj) = cond.as_object() else { continue };
            for key in obj.keys() {
                let Some(rest) = key.strip_prefix("$data:") else { continue };
                let (action, path) = rest.split_once('.').unwrap_or((rest, ""));
                self.ensure_value(ext, action, w.poll_interval_ms.or(Some(800)));
                let value = self.value_of(&ext.id, action)
                    .and_then(|s| s.value.clone())
                    .and_then(|v| {
                        resolve_path_templated(&v, path, &self.inputs, &ext.id)
                            .cloned()
                    })
                    .unwrap_or(serde_json::Value::Null);
                data_values.insert(key.clone(), value);
            }
        }
        let mut val: Option<serde_json::Value> = None;
        if needs_value && !cond_action.is_empty() {
            let poll = w.poll_interval_ms.or(Some(800));
            self.ensure_value(ext, &cond_action, poll);
            val = self.value_of(&ext.id, &cond_action)
                .and_then(|s| s.value.clone());
        }
        let check = |cond: &serde_json::Value, visible_default: bool| -> bool {
            let Some(obj) = cond.as_object() else { return visible_default; };
            if obj.is_empty() { return true; }
            for (key, expected) in obj {
                if let Some(state_key) = key.strip_prefix("$state:") {
                    let k = format!("{}/state/{}", ext.id, state_key);
                    let cur = self.inputs.get(&k).cloned().unwrap_or_else(|| "0".into());
                    if !condition_match(expected, &serde_json::json!(cur)) {
                        return false;
                    }
                    continue;
                }
                if let Some(field) = key.strip_prefix("$item:") {
                    let Some(ctx) = self.item_stack.last() else { return false; };
                    let actual = resolve_path(&ctx.value, field)
                        .cloned().unwrap_or(serde_json::Value::Null);
                    if !condition_match(expected, &actual) {
                        return false;
                    }
                    continue;
                }
                if key.starts_with("$data:") {
                    let actual = data_values.get(key)
                        .cloned().unwrap_or(serde_json::Value::Null);
                    if !condition_match(expected, &actual) {
                        return false;
                    }
                    continue;
                }
                if let Some(rest) = key.strip_prefix("$slot:") {
                    let (slot, path) = rest.split_once('.').unwrap_or((rest, ""));
                    let actual = self.slots.get(&format!("{}/{}", ext.id, slot))
                        .map(|value| condition_data_value(value, path))
                        .unwrap_or(serde_json::Value::Null);
                    if !condition_match(expected, &actual) {
                        return false;
                    }
                    continue;
                }
                let Some(v) = val.as_ref() else { return false; };
                let actual = if key == "$value" { v.clone() }
                    else { resolve_path(v, key).cloned().unwrap_or(serde_json::Value::Null) };
                if !condition_match(expected, &actual) {
                    return false;
                }
            }
            true
        };
        if let Some(c) = &vis {
            if !check(c, true) { return false; }
        }
        if let Some(list) = vis_any.as_ref().and_then(|v| v.as_array()) {
            // OR of conditions: a panel the web unhides both from its
            // toggle button and when file results arrive.
            if !list.iter().any(|c| check(c, false)) { return false; }
        }
        if let Some(c) = &hide {
            if check(c, false) { return false; }
        }
        true
    }

    /// Live disabled state: static flag plus `disabled_when` data
    /// conditions (`undo.disabled = !state.undoable` in the web init).
    fn widget_disabled(&mut self, ext: &Extension, w: &WidgetDef) -> bool {
        if w.disabled { return true; }
        let Some(cond) = sty_val(&w.style, &["disabled_when"]).cloned()
        else { return false };
        let Some(obj) = cond.as_object() else { return false };
        for (key, expected) in obj {
            // `$slot:results` (`dl.disabled = results.length === 0`)
            // and `$state:key` gate on local state, like node_visible.
            if let Some(rest) = key.strip_prefix("$slot:") {
                let (slot, path) = rest.split_once('.').unwrap_or((rest, ""));
                let actual = self.slots.get(&format!("{}/{slot}", ext.id))
                    .map(|value| condition_data_value(value, path))
                    .unwrap_or(serde_json::Value::Null);
                if !condition_match(expected, &actual) { return false; }
                continue;
            }
            if let Some(state_key) = key.strip_prefix("$state:") {
                let cur = self.inputs
                    .get(&format!("{}/state/{state_key}", ext.id))
                    .cloned().unwrap_or_else(|| "0".into());
                if !condition_match(expected, &serde_json::json!(cur)) {
                    return false;
                }
                continue;
            }
            let Some(rest) = key.strip_prefix("$data:") else { continue };
            let (action, path) = rest.split_once('.').unwrap_or((rest, ""));
            self.ensure_value(ext, action, w.poll_interval_ms.or(Some(800)));
            let actual = self.value_of(&ext.id, action)
                .and_then(|sv| sv.value.clone())
                .and_then(|v| resolve_path(&v, path).cloned())
                .unwrap_or(serde_json::Value::Null);
            if !condition_match(expected, &actual) { return false; }
        }
        !obj.is_empty()
    }

    /// Shared click handler for declarative buttons/controls/tiles: local
    /// toggle state, payload from a sibling field (`from_input`), static
    /// `data`, explicit POST or GET.
    /// Press-and-hold phase for a button declaring
    /// `press_action`/`release_action`: run that phase's action with
    /// the button's usual payload (`inputs`/`data`, phase data wins).
    /// Returns true while the button counts as held (for painting).
    fn hold_button(&mut self, ext_id: &str, w: &WidgetDef,
                   resp: &egui::Response, label: &str) -> bool {
        if w.press_action.is_empty() && w.release_action.is_empty() {
            return false;
        }
        let key = format!("{ext_id}/{}", w.id);
        let state = self.hold_state.get(&key).copied()
            .unwrap_or(HoldState::Idle);
        let down_on = resp.is_pointer_button_down_on() && !w.disabled;
        let (next, phase) = hold_transition(state, down_on, resp.hovered());
        if next == HoldState::Idle {
            self.hold_state.remove(&key);
        } else {
            self.hold_state.insert(key, next);
        }
        if let Some(phase) = phase {
            let (action, data) = match phase {
                HoldPhase::Press => (&w.press_action, &w.press_data),
                HoldPhase::Release => (&w.release_action, &w.release_data),
            };
            if !action.is_empty() {
                let mut phase_w = w.clone();
                phase_w.action = action.clone();
                if !data.is_null() { phase_w.data = data.clone(); }
                if phase_w.method.is_empty() && !phase_w.input_map.is_empty() {
                    phase_w.method = "POST".into();
                }
                if let Some((act, body)) = build_widget_action_payload(
                        ext_id, &phase_w, &self.inputs, None) {
                    self.run_action(ext_id, &act, body, label,
                                    w.show_result, None);
                }
            }
        }
        next == HoldState::Held
    }

    fn trigger_widget_action(&mut self, ext_id: &str, w: &WidgetDef,
                             label: &str, body_override: Option<serde_json::Value>) {
        // egui paints a frame twice when sizes settle: a click would run its
        // action (and state toggles) twice. One action per widget per frame.
        let gk = format!("{ext_id}/{}", w.id);
        if self.click_guard.get(&gk) == Some(&self.frames) { return; }
        self.click_guard.insert(gk, self.frames);
        if !w.state_key.is_empty() {
            let key = format!("{}/state/{}", ext_id, w.state_key);
            let next = if w.state_cycle.is_empty() {
                w.state_value.clone()
            } else {
                let cur = self.inputs.get(&key).cloned().unwrap_or_default();
                let idx = w.state_cycle.iter().position(|v| *v == cur)
                    .map(|i| (i + 1) % w.state_cycle.len()).unwrap_or(0);
                w.state_cycle[idx].clone()
            };
            self.inputs.insert(key, next);
        }
        if !w.toggle_state.is_empty() {
            let key = format!("{}/state/{}", ext_id, w.toggle_state);
            let cur = self.inputs.get(&key).cloned().unwrap_or_else(|| "0".into());
            let next = if cur == "1" { "0" } else { "1" };
            self.inputs.insert(key, next.to_string());
        }
        if !w.audio_action.is_empty() {
            if w.audio_action == "play_slot" {
                self.play_slot_queue(ext_id, w, false);
            } else if w.audio_action == "play_slot_shuffle" {
                self.play_slot_queue(ext_id, w, true);
            } else {
                self.handle_audio_action(&w.audio_action);
            }
            if w.action.is_empty() { return; }
        }
        if !w.window_action.is_empty() {
            self.toggle_floating(ext_id);
            if w.action.is_empty() { return; }
        }
        if w.local_action == "remove_slot_item" {
            // Result-card ×: drop this item from the local slot
            // (web removeCard splices results and re-renders).
            if let Some(ctx) = self.item_stack.last().cloned() {
                let sk = format!("{ext_id}/{}", w.from_slot);
                if let Some(arr) = self.slots.get_mut(&sk)
                    .and_then(|v| v.as_array_mut()) {
                    if let Some(pos) = arr.iter().position(|x| *x == ctx.value) {
                        arr.remove(pos);
                    }
                }
            }
            if w.action.is_empty() { return; }
        }
        // External image-editor controls (web tool buttons beside a
        // canvas): tool / undo / export act on the editor widget.
        if let Some(rest) = w.local_action.strip_prefix("image_tool:") {
            if let Some((tool, editor)) = rest.split_once(':') {
                self.inputs.insert(
                    format!("{ext_id}/state/img_tool_{editor}"),
                    tool.to_string());
                let e = self.img_edit
                    .entry(format!("{ext_id}/{editor}")).or_default();
                e.tool = match tool {
                    "rect" => ImgTool::Rect,
                    "blur" => ImgTool::Blur,
                    "crop" => ImgTool::Crop,
                    _ => ImgTool::Pen,
                };
            }
            if w.action.is_empty() { return; }
        }
        if let Some(editor) = w.local_action.strip_prefix("image_undo:") {
            self.img_edit.entry(format!("{ext_id}/{editor}"))
                .or_default().strokes.pop();
            if w.action.is_empty() { return; }
        }
        if let Some(editor) = w.local_action.strip_prefix("image_export:") {
            // Web Guardar: POST canvas.toDataURL() + static data
            // (title) to the save action, result into the slot.
            let key = format!("{ext_id}/{editor}");
            let src = self.img_edit.get(&key)
                .map(|e| e.src.clone()).unwrap_or_default();
            let data_url = self.img_edit_cache.get(&src).and_then(|src_img| {
                let strokes = self.img_edit.get(&key)
                    .map(|e| e.strokes.clone()).unwrap_or_default();
                let (buf, cw, ch) =
                    draw_strokes(&src_img.rgba, src_img.w, src_img.h, &strokes);
                encode_png(&buf, cw as u32, ch as u32).map(|png| {
                    format!("data:image/png;base64,{}", encode_base64(&png))
                })
            });
            if let (Some(data_url), false) = (data_url, w.action.is_empty()) {
                let mut obj = serde_json::Map::new();
                if let Some(data) = w.data.as_object() {
                    for (k, v) in data { obj.insert(k.clone(), v.clone()); }
                }
                let field = if w.input_name.is_empty() { "data_url" }
                    else { &w.input_name };
                obj.insert(field.to_string(),
                           serde_json::Value::String(data_url));
                let slot_key = if w.slot.is_empty() { None }
                    else { Some(format!("slot:{}", w.slot)) };
                self.run_action(ext_id, &w.action,
                                Some(serde_json::Value::Object(obj)),
                                label, false, slot_key);
            } else {
                self.toast("Sin imagen que guardar".to_string());
            }
            return;
        }
        if w.local_action == "reset" {
            // Web reset button: clears loaded files/results locally.
            let prefix = format!("{ext_id}/");
            self.slots.retain(|k, _| !k.starts_with(&prefix));
            self.inputs.retain(|k, _| !k.starts_with(&prefix));
            self.selected.retain(|k, _| !k.starts_with(&prefix));
            if w.action.is_empty() { return; }
        }
        if w.close_dialog {
            self.dialog_open = None;
            if w.action.is_empty() { return; }
        }
        if !w.open_dialog.is_empty() {
            self.dialog_open = Some((ext_id.to_string(), w.open_dialog.clone()));
            if w.action.is_empty() { return; }
        }
        let input_key = if !w.slot.is_empty() {
            Some(format!("slot:{}", w.slot))
        } else if !w.fill_input.is_empty() {
            Some(if w.fill_value_path.is_empty() {
                format!("fill:{}/{}", ext_id, w.fill_input)
            } else {
                format!("fill:{}/{}|{}", ext_id, w.fill_input, w.fill_value_path)
            })
        } else {
            None
        };
        if !w.from_selection.is_empty() && !w.action.is_empty() {
            let sk = format!("{ext_id}/{}", w.from_selection);
            // Keep the selection while a confirmation is pending (a
            // cancelled confirm must not lose it).
            let items = if w.confirm_text.is_empty() {
                self.selected.remove(&sk).unwrap_or_default()
            } else {
                self.selected.get(&sk).cloned().unwrap_or_default()
            };
            let field = if w.input_name.is_empty() { "items" } else { &w.input_name };
            let mut obj = serde_json::Map::new();
            if let Some(m) = w.data.as_object() {
                for (k, v) in m { obj.insert(k.clone(), v.clone()); }
            }
            obj.insert(field.to_string(), serde_json::Value::Array(items));
            let body = serde_json::Value::Object(obj);
            if !w.confirm_text.is_empty() {
                self.confirm_run = Some(ConfirmRun {
                    ext_id: ext_id.to_string(),
                    action: w.action.clone(),
                    body,
                    label: label.to_string(),
                    prompt: w.confirm_text.clone(),
                });
            } else {
                self.run_action(ext_id, &w.action, Some(body),
                                label, w.show_result, None);
            }
            return;
        }
        let slot_source = if !w.from_slot.is_empty() {
            self.slots.get(&format!("{}/{}", ext_id, w.from_slot)).cloned()
        } else if !w.from_action.is_empty() {
            self.value_of(ext_id, &w.from_action)
                .and_then(|s| s.value.clone())
        } else { None };
        let slot_body = if let Some(slotv) = slot_source {
            if (!w.slot_payload.is_empty() || !w.input_map.is_empty())
                && !w.action.is_empty() {
                let mut obj = serde_json::Map::new();
                if let Some(m) = w.data.as_object() {
                    for (k, v) in m { obj.insert(k.clone(), v.clone()); }
                }
                for (k, path) in &w.slot_payload {
                    if let Some(v) = resolve_path_templated(&slotv, path,
                            &self.inputs, ext_id) {
                        insert_nested(&mut obj, k, v.clone());
                    }
                }
                // Fields typed by the user join the slot's own values;
                // `json_inputs` fields are parsed as JSON (arrays/objects).
                for (k, wid) in &w.input_map {
                    let text = self.inputs.get(&format!("{ext_id}/{wid}"))
                        .cloned().unwrap_or_default();
                    // Checkbox state lives under `check/<id>` ("1"/"0");
                    // send a real bool, not "" or the truthy "0".
                    let check = self.inputs
                        .get(&format!("{ext_id}/check/{wid}"));
                    let val = if let Some(on) = check {
                        serde_json::Value::Bool(on == "1")
                    } else if w.json_inputs.contains(k) {
                        serde_json::from_str(&text)
                            .unwrap_or(serde_json::Value::String(text))
                    } else {
                        serde_json::Value::String(text)
                    };
                    insert_nested(&mut obj, k, val);
                }
                Some(serde_json::Value::Object(obj))
            } else { None }
        } else { None };
        // `data` templates: `{path}` from the repeat item in scope
        // (repo Terminal/Abrir), `{downloads.folder}` from the data
        // action's value (delegated `data-act` dispatch).
        let body_override = body_override.or_else(|| {
            if w.input_map.is_empty() && w.from_input.is_empty()
                && w.data.to_string().contains('{') {
                let item = self.item_stack.last().map(|ctx| ctx.value.clone());
                let data_value = if w.data_from_action.is_empty() { None }
                    else {
                        self.value_of(ext_id, &w.data_from_action)
                            .and_then(|s| s.value.clone())
                    };
                Some(expand_data_templates(&w.data, item.as_ref(),
                                           data_value.as_ref()))
            } else { None }
        });
        let payload = if let Some(body) = slot_body {
            Some((w.action.clone(), Some(body)))
        } else {
            build_widget_action_payload(ext_id, w, &self.inputs, body_override)
        };
        if let Some((action, body)) = payload {
            if !w.confirm_text.is_empty() {
                self.confirm_run = Some(ConfirmRun {
                    ext_id: ext_id.to_string(),
                    action,
                    body: body.unwrap_or(serde_json::Value::Null),
                    label: label.to_string(),
                    prompt: w.confirm_text.clone(),
                });
            } else {
                self.run_action(ext_id, &action, body, label, w.show_result, input_key);
            }
        }
    }

    fn toggle_floating(&mut self, ext_id: &str) {
        if self.floating.as_ref().map(|f| f.ext_id.as_str()) == Some(ext_id) {
            self.floating = None;
            return;
        }
        let (sw, sh) = self.screen_size;
        let size = egui::vec2((sw * 0.84).clamp(380.0, 1240.0),
                              (sh * 0.84).clamp(300.0, 860.0));
        let pos = egui::pos2(((sw - size.x) / 2.0).max(12.0),
                             ((sh - size.y) / 2.0).max(52.0));
        self.floating = Some(FloatingWindow {
            ext_id: ext_id.to_string(), pos, size,
        });
    }

    fn handle_audio_action(&mut self, action: &str) {
        match action {
            "toggle_pause" => self.audio.toggle_pause(),
            "next" => self.audio.next(),
            "prev" => self.audio.prev(),
            "mute" => self.audio.toggle_mute(),
            "stop" => self.audio.stop(),
            other if other.starts_with("seek:") => {
                if let Ok(v) = other[5..].parse::<f32>() { self.audio.seek(v); }
            }
            _ => {}
        }
    }

    /// Play a whole slot list ("Play all" / "Shuffle all" header buttons):
    /// the slot named by the widget (default `tracks`), streamed through
    /// the widget's `play_action`, optionally shuffled (Fisher-Yates).
    fn play_slot_queue(&mut self, ext_id: &str, w: &WidgetDef, shuffle: bool) {
        let slot = if w.slot.is_empty() { "tracks" } else { &w.slot };
        let val = self.slots.get(&format!("{ext_id}/{slot}")).cloned();
        let mut tracks: Vec<serde_json::Value> = match &val {
            Some(serde_json::Value::Array(a)) => a.clone(),
            Some(serde_json::Value::Object(o)) => o.get("tracks")
                .and_then(|t| t.as_array()).cloned().unwrap_or_default(),
            _ => Vec::new(),
        };
        if tracks.is_empty() { return; }
        if shuffle && tracks.len() > 1 {
            let mut seed = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos() as u64)
                .unwrap_or(0x9E3779B97F4A7C15) | 1;
            let mut rnd = move || {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                seed
            };
            for i in (1..tracks.len()).rev() {
                let j = (rnd() % (i as u64 + 1)) as usize;
                tracks.swap(i, j);
            }
        }
        let action = if w.play_action.is_empty() { "stream" }
                     else { &w.play_action };
        if std::env::var("CF_DEBUG_RECTS").is_ok() {
            let first = tracks.first()
                .and_then(|t| t.get("title"))
                .map(scalar_text).unwrap_or_default();
            eprintln!("play_slot {ext_id} slot={slot} shuffle={shuffle} tracks={} first={first}", tracks.len());
        }
        self.audio.play_queue(ext_id, action, tracks, 0);
    }

    /// Measured height of a data-bound `tiles`/`cards` block once its action
    /// value is known, so a column allocates room for every row (e.g. a local
    /// playlist collection with 5 entries across two grid rows).
    fn tiles_measured_height(&self, ext: &Extension, ch: &WidgetDef,
                             parent_w: f32) -> Option<f32> {
        if !matches!(ch.kind.as_str(), "tiles" | "cards") { return None; }
        let st = BoxStyle::parse(&ch.style);
        let tile_h = st.tile_height?.max(14.0);
        let val = self.value_of(&ext.id, &ch.action)
            .and_then(|s| s.value.as_ref())?;
        let arr = data_array(val, &ch.data_key, &ch.style)?;
        if arr.is_empty() { return None; }
        let gap = st.gap.unwrap_or(6.0);
        let inner_w = (parent_w - st.pad_l - st.pad_r).max(1.0);
        let cols = if let Some(c) = st.columns {
            c.clamp(1, 8)
        } else if let Some(minw) = sty_val(&ch.style,
                &["tile_min_width", "tileMinWidth", "min_tile_width", "minTileWidth"])
            .and_then(parse_f32_value) {
            (((inner_w + gap) / (minw.max(20.0) + gap)).floor() as usize)
                .clamp(1, 8)
        } else { 2 };
        let rows = st.rows.unwrap_or_else(|| (arr.len() + cols - 1) / cols).max(1);
        let tile_gap = sty_val(&ch.style, &["tile_gap", "tileGap", "item_gap"])
            .and_then(parse_f32_value).unwrap_or(6.0);
        Some(st.pad_t + st.pad_b + rows as f32 * tile_h
             + tile_gap * rows.saturating_sub(1) as f32)
    }

    /// Real content height of a repeat, cached across frames.
    fn repeat_measured_height(&mut self, ext: &Extension, ch: &WidgetDef,
                              parent_w: f32) -> Option<f32> {
        if ch.kind != "repeat" {
            return None;
        }
        let key = format!("{}/{}", ext.id, ch.id);
        let st = BoxStyle::parse(&ch.style);
        // A repeat fed from a local slot (e.g. file_action results) is
        // empty until the slot fills: it must take no space, not the
        // generic 60%-of-parent estimate, or it pushes siblings (the
        // centred icon row) away from where the web puts them.
        if !ch.from_slot.is_empty() {
            // A click-result slot holds the whole response object;
            // `data_key` picks its list (`ops`), like an action value.
            let arr = match self.slots.get(&format!("{}/{}", ext.id, ch.from_slot)) {
                Some(v) if !ch.data_key.is_empty() =>
                    data_array(v, &ch.data_key, &ch.style).unwrap_or_default(),
                Some(serde_json::Value::Array(a)) => a.clone(),
                Some(v) => vec![v.clone()],
                None => Vec::new(),
            };
            if arr.is_empty() {
                let empty = sty_val(&ch.style, &["empty_text", "emptyText"])
                    .and_then(|x| x.as_str()).unwrap_or("");
                return Some(if empty.is_empty() { 0.0 } else { 18.0 });
            }
            let gap = st.gap.unwrap_or(4.0);
            let inner = (parent_w - st.pad_l - st.pad_r).max(1.0);
            let mut total = 0.0f32;
            for _item in &arr {
                let item_h: f32 = ch.children.iter()
                    .map(|child| estimate_node_height(child, inner)).sum();
                total += item_h.max(20.0) + gap;
            }
            return Some(st.pad_t + st.pad_b + total);
        }
        self.ensure_value(ext, &ch.action, ch.poll_interval_ms);
        let value = self.value_of(&ext.id, &ch.action)
            .and_then(|s| s.value.clone());
        if let Some(value) = value {
            let arr = data_array(&value, &ch.data_key, &ch.style).unwrap_or_default();
            let gap = st.gap.unwrap_or(4.0);
            let max_items = sty_val(&ch.style, &["max_items", "maxItems"])
                .and_then(parse_f32_value).unwrap_or(50.0) as usize;
            let inner = (parent_w - st.pad_l - st.pad_r).max(1.0);
            let mut total = 0.0f32;
            for _item in arr.iter().take(max_items) {
                let item_h: f32 = ch.children.iter()
                    .map(|child| estimate_node_height(child, inner)).sum();
                total += item_h.max(20.0) + gap;
            }
            // An empty chunk repeat (no agenda today) takes no space
            // unless it declares an empty text; a 20px floor left a
            // visible gap between its siblings.
            let empty = sty_val(&ch.style, &["empty_text", "emptyText"])
                .and_then(|x| x.as_str()).unwrap_or("");
            let measured = if arr.is_empty() {
                if empty.is_empty() { 0.0 } else { 18.0 }
            } else {
                (st.pad_t + st.pad_b + total).max(20.0)
            };
            self.repeat_heights.insert(key.clone(), measured);
            return Some(measured);
        }
        self.repeat_heights.get(&key).copied()
    }

    /// Fetch (or refetch when due) one widget action value. Cadence:
    /// widget poll_interval, else manifest refresh_interval; 0 = once.
    /// Fetch an action value with POST (methods that require a data
    /// argument, e.g. `get_status(self, data)` or a PTY poll): throttled per
    /// action, the response is stored under the action key like a GET.
    fn ensure_value_post(&mut self, ext: &Extension, action: &str,
                         body: serde_json::Value, poll_interval_ms: Option<u64>) {
        if !self.connected || action.is_empty() { return; }
        let key = format!("{}\0{}", ext.id, action);
        let interval = poll_interval_ms.unwrap_or(ext.refresh_interval_ms).max(100);
        let due = self.term_polled.get(&key)
            .map(|t| t.elapsed() > Duration::from_millis(interval))
            .unwrap_or(true);
        if !due { return; }
        self.term_polled.insert(key.clone(), Instant::now());
        let entry = self.values.entry(key).or_insert(WidgetValue {
            value: None, response: None, error: None, fetched: Instant::now(), inflight: false });
        entry.inflight = true;
        let _ = self.act_tx.send(ActCmd::Run {
            ext: ext.id.clone(), action: action.to_string(),
            body: Some(body), label: action.to_string(),
            show_result: false,
            input_key: Some(format!("value:{action}")),
        });
        self.pending.insert(format!("{}\0{}", ext.id, action), Instant::now());
    }

    fn ensure_value(&mut self, ext: &Extension, action: &str,
                    poll_interval_ms: Option<u64>) {
        if !self.connected || action.is_empty() {
            return;
        }
        let key = format!("{}\0{}", ext.id, action);
        let mut interval = poll_interval_ms.unwrap_or(ext.refresh_interval_ms);
        if ext.realtime {
            // The web shell gets socket pushes; natively, poll realtime
            // extensions at most every 2 s instead of their manifest
            // cadence (which may be 0 = "push only").
            interval = if interval == 0 { 2000 } else { interval.min(2000) };
        }
        let due = match self.values.get(&key) {
            None => true,
            Some(entry) => {
                if entry.inflight {
                    false
                } else if interval == 0 {
                    // Once, unless invalidated (fetched pushed to the past
                    // by invalidate_values) or the first fetch failed and
                    // 10 s passed (extension still booting).
                    entry.fetched.elapsed() > Duration::from_secs(1800)
                        || (entry.value.is_none()
                            && entry.fetched.elapsed()
                                > Duration::from_secs(10))
                } else {
                    entry.fetched.elapsed()
                        > Duration::from_millis(interval.max(500))
                }
            }
        };
        if due {
            let entry = self.values.entry(key.clone())
                .or_insert(WidgetValue {
                    value: None, response: None, error: None,
                    fetched: Instant::now(), inflight: false });
            entry.inflight = true;
            let _ = self.act_tx.send(ActCmd::Fetch {
                key, ext: ext.id.clone(), action: action.to_string() });
        }
    }

    fn value_of(&self, ext_id: &str, action: &str)
                -> Option<&WidgetValue> {
        self.values.get(&format!("{ext_id}\0{action}"))
    }

    /// Intrinsic row width for data-bound text leaves: uses the fetched
    /// text rather than the static label (e.g. `label: "—"`), so dynamic
    /// values are not clipped to the placeholder's width in rows.
    fn natural_node_width(&self, p: &egui::Painter, ext: &Extension,
                          ch: &WidgetDef, avail_w: f32) -> f32 {
        if !matches!(ch.kind.as_str(), "heading" | "title" | "paragraph" |
                     "subtitle" | "muted" | "caption" | "count" | "status_text") {
            let st = BoxStyle::parse(&ch.style);
            // Containers measure their resolved content, not the raw
            // template labels estimate_node_width sums: the dev_deck
            // pid span lives in a nested row, so `pid {pid}` (9 chars)
            // sized the box and a 5-digit pid truncated to `pid......`
            // while the web flex row gave it its real width. Hidden
            // descendants were already pruned by the layout caller.
            let kind = if is_layout_kind(&ch.kind) || !ch.children.is_empty() {
                effective_layout_kind(ch)
            } else { ch.kind.as_str() };
            if st.width.is_none() && st.basis.is_none()
                && matches!(kind, "row" | "column" | "section" | "card"
                            | "center" | "details")
                && !ch.children.is_empty() {
                let inner = (avail_w - st.pad_l - st.pad_r).max(0.0);
                let widths: Vec<f32> = ch.children.iter()
                    .filter(|c| !is_absolute(c))
                    .map(|c| self.natural_node_width(p, ext, c, inner))
                    .collect();
                let body = if kind == "row" {
                    let gap = st.gap.unwrap_or(6.0);
                    widths.iter().sum::<f32>()
                        + gap * widths.len().saturating_sub(1) as f32
                } else {
                    widths.into_iter().fold(0.0f32, f32::max)
                };
                let mut out = (body + st.pad_l + st.pad_r).max(0.0);
                if let Some(minw) = st.min_w {
                    out = out.max(minw.resolve(avail_w));
                }
                if let Some(maxw) = st.max_w {
                    out = out.min(maxw.resolve(avail_w));
                }
                return out;
            }
            // Non-text leaves in a repeat (button/badge/field) carry
            // `{field}` templates too; measure the resolved label.
            if let Some(ctx) = self.item_stack.last() {
                if ch.label.contains('{') || ch.placeholder.contains('{')
                    || ch.label_segments.iter().any(|(t, _)| t.contains('{')) {
                    let mut resolved = ch.clone();
                    resolved.label = apply_item_template(&resolved.label,
                                                         &ctx.value);
                    resolved.placeholder =
                        apply_item_template(&resolved.placeholder, &ctx.value);
                    for (text, _) in &mut resolved.label_segments {
                        *text = apply_item_template(text, &ctx.value);
                    }
                    return estimate_node_width(p, &resolved, avail_w);
                }
            }
            return estimate_node_width(p, ch, avail_w);
        }
        let st = BoxStyle::parse(&ch.style);
        // min-width: 0 is the ellipsis shrink permission, not a size:
        // treating it as one measured the raw `{body:preview40}`
        // template and the snippet row cut ~90px before the buttons.
        if st.width.is_some()
            || st.min_w.map(|m| m.resolve(avail_w)).unwrap_or(0.0) > 0.0
            || st.basis.is_some() || st.grow > 0.0 {
            return estimate_node_width(p, ch, avail_w);
        }
        let act = if !ch.watch_action.is_empty() {
            ch.watch_action.as_str()
        } else { ch.action.as_str() };
        let mut text = ch.label.clone();
        if !ch.from_slot.is_empty() {
            if let Some(v) = self.slots
                .get(&format!("{}/{}", ext.id, ch.from_slot)) {
                if let Some(s) = leaf_value_text(ch, v) {
                    if !s.is_empty() { text = s; }
                }
            }
        }
        if let Some(ctx) = self.item_stack.last() {
            // Repeat item template ({name}): measure the resolved value,
            // not the template, or the row truncates the real text.
            text = apply_item_template(&text, &ctx.value);
        }
        if !act.is_empty() {
            if let Some(v) = self.value_of(&ext.id, act)
                .and_then(|s| s.value.as_ref()) {
                if ch.kind == "count" {
                    let mut cw = ch.clone();
                    if cw.value_path.is_empty() { cw.value_path = "$count".into(); }
                    if let Some(s) = leaf_value_text(&cw, v) { text = s; }
                } else if !ch.value_path.is_empty() || !ch.format.is_empty() {
                    if let Some(s) = leaf_value_text_ctx(
                    ch, v, Some((&self.inputs, &ext.id))) { text = s; }
                } else if ch.kind == "status_text" {
                    text = String::new();
                } else if v.is_string() {
                    text = scalar_text(v);
                } else if let Some(t) = v.get("text").or_else(|| v.get("label"))
                    .map(scalar_text) {
                    text = t;
                } else if let Some(o) = v.as_object() {
                    if o.is_empty() { text = String::new(); }
                }
            }
        }
        if text.is_empty() { return estimate_node_width(p, ch, avail_w); }
        let fs = st.font_size.unwrap_or(if matches!(ch.kind.as_str(),
            "heading" | "title") { 16.0 } else { 12.0 });
        // Measure with the face that paints: bold headings measured
        // regular came out narrow and truncated ("Pro..." for Projects).
        let mut font = if st.mono.unwrap_or(false) { mono(fs) } else { sans(fs) };
        if st.bold {
            font = egui::FontId::new(fs, egui::FontFamily::Name("bold".into()));
        }
        let w = text_width(p, &text, font, 0.0) + st.pad_l + st.pad_r;
        w.clamp(0.0, avail_w)
    }

    /// Wrapped height for a text leaf in a column: a long placeholder
    /// paragraph paints two lines on the web, not one truncated line.
    fn text_measured_height(&self, p: &egui::Painter, ext: &Extension,
                            ch: &WidgetDef, width: f32) -> Option<f32> {
        if !matches!(ch.kind.as_str(), "heading" | "title" | "paragraph" |
                     "subtitle" | "muted" | "caption") || width <= 1.0 {
            return None;
        }
        let st = BoxStyle::parse(&ch.style);
        if st.ellipsis {
            return None;
        }
        let mut text = ch.label.clone();
        if !ch.action.is_empty() {
            if let Some(v) = self.value_of(&ext.id, &ch.action)
                .and_then(|s| s.value.as_ref()) {
                if let Some(s) = leaf_value_text_ctx(
                    ch, v, Some((&self.inputs, &ext.id))) {
                    if !s.is_empty() { text = s; }
                }
            }
        }
        if text.is_empty() {
            return None;
        }
        let fs = st.font_size.unwrap_or(12.0);
        // Measure with the face that paints: bold headings measured
        // regular came out narrow and truncated ("Pro..." for Projects).
        let mut font = if st.mono.unwrap_or(false) { mono(fs) } else { sans(fs) };
        if st.bold {
            font = egui::FontId::new(fs, egui::FontFamily::Name("bold".into()));
        }
        // Paint wraps inside the padding; measuring at the outer
        // width fit the pactl banner on one line and it truncated.
        let inner_w = (width - st.pad_l - st.pad_r).max(1.0);
        let lines = wrap_text_px(p, &text, &font, inner_w, 200).len().max(1);
        let step = st.line_height.unwrap_or(fs * 1.5);
        Some(lines as f32 * step + st.pad_t + st.pad_b)
    }

    /// Height of a container whose text leaves wrap over live data:
    /// the static estimate counts one line for a warning paragraph
    /// fed by `audio.reason`, so the banner truncated instead of
    /// wrapping to two lines like the web. Only plain flow
    /// containers; grow/scroll/repeat keep the estimate.
    fn measured_container_height(&mut self, p: &egui::Painter,
                                 ext: &Extension, ch: &WidgetDef,
                                 width: f32, depth: usize) -> Option<f32> {
        if depth > 4 || width <= 1.0 { return None; }
        let kind = effective_layout_kind(ch);
        if !matches!(kind, "column" | "section" | "card" | "row") {
            return None;
        }
        let st = BoxStyle::parse(&ch.style);
        if st.height.is_some() || st.grow > 0.0 { return None; }
        let inner_w = (width - st.pad_l - st.pad_r).max(1.0);
        let mut heights: Vec<f32> = Vec::new();
        for kid in &ch.children {
            if is_absolute(kid) || !self.node_visible(ext, kid) {
                continue;
            }
            let kst = BoxStyle::parse(&kid.style);
            if kst.grow > 0.0 && kind != "row" { return None; }
            let mut h = estimate_node_height(kid, f32::INFINITY);
            if let Some(mh) = self.text_measured_height(p, ext, kid, inner_w) {
                h = h.max(mh);
            }
            if let Some(mh) = self.measured_container_height(
                    p, ext, kid, inner_w, depth + 1) {
                h = h.max(mh);
            }
            heights.push(h.max(0.0));
        }
        if heights.is_empty() { return None; }
        let gap = st.gap.unwrap_or(6.0);
        let body = if kind == "row" {
            heights.iter().cloned().fold(0.0f32, f32::max)
        } else {
            heights.iter().sum::<f32>()
                + gap * heights.len().saturating_sub(1) as f32
        };
        Some(body + st.pad_t + st.pad_b)
    }

    /// Decode/cache `data:image/...;base64,...` payloads returned by
    /// extension actions (e.g. composed LCD thumbnails).
    fn data_image(&mut self, url: &str, ctx: &egui::Context)
                  -> Option<egui::TextureHandle> {
        if !self.images.contains_key(url) {
            let tex = decode_data_url(url)
                .and_then(|bytes| image::load_from_memory(&bytes).ok())
                .map(|img| {
                    let rgba = img.to_rgba8();
                    let size = [rgba.width() as usize, rgba.height() as usize];
                    let color = egui::ColorImage::from_rgba_unmultiplied(
                        size, rgba.as_raw());
                    ctx.load_texture(
                        format!("data-img-{}", self.images.len()), color,
                        egui::TextureOptions {
                            magnification: egui::TextureFilter::Linear,
                            minification: egui::TextureFilter::Linear,
                            wrap_mode: egui::TextureWrapMode::ClampToEdge,
                            mipmap_mode: Some(egui::TextureFilter::Linear),
                        })
                });
            self.images.insert(url.to_string(), tex);
        }
        self.images.get(url).cloned().flatten()
    }

    /// Colour emoji bitmap from the system emoji font, cached like
    /// other images; None falls back to the monochrome glyph.
    fn emoji_texture(&mut self, ctx: &egui::Context, ch: char)
                     -> Option<egui::TextureHandle> {
        let key = format!("emoji:{ch}");
        if !self.images.contains_key(&key) {
            let tex = emoji::emoji_png(ch)
                .and_then(|bytes| image::load_from_memory(&bytes).ok())
                .map(|img| {
                    let rgba = img.to_rgba8();
                    let size = [rgba.width() as usize, rgba.height() as usize];
                    let color = egui::ColorImage::from_rgba_unmultiplied(
                        size, rgba.as_raw());
                    ctx.load_texture(key.clone(), color,
                        egui::TextureOptions::LINEAR)
                });
            self.images.insert(key.clone(), tex);
        }
        self.images.get(&key).cloned().flatten()
    }

    /// Text with colour pictographs inline, as the web renders emoji:
    /// segments of plain text plus emoji bitmaps at ~1.3em.
    fn draw_rich_text(&mut self, ui: &egui::Ui, p: &egui::Painter,
                      pos: egui::Pos2, align: egui::Align2, text: &str,
                      font: egui::FontId, color: egui::Color32) {
        // Presentation follows Unicode, as the web: only
        // Emoji_Presentation chars (or Emoji + VS16) are colour
        // bitmaps; ☀/🌤/🗓 without VS16 are monochrome text
        // glyphs at font size in the text colour.
        let segments = emoji::split_color_emoji(text);
        if !segments.iter().any(|s| matches!(s, emoji::Segment::Emoji(_))) {
            let plain: String = segments.iter().map(|s| match s {
                emoji::Segment::Text(t) => t.as_str(),
                emoji::Segment::Emoji(_) => "",
            }).collect();
            p.text(pos, align, plain, font, color);
            return;
        }
        let em = font.size * 1.3;
        let width: f32 = segments.iter().map(|s| match s {
            emoji::Segment::Emoji(_) => em,
            emoji::Segment::Text(t) => text_width(p, t, font.clone(), 0.0),
        }).sum();
        let mut x = match align.x() {
            egui::Align::Center => pos.x - width / 2.0,
            egui::Align::Max => pos.x - width,
            _ => pos.x,
        };
        let top = match align.y() {
            egui::Align::Center => pos.y - font.size / 2.0,
            egui::Align::Max => pos.y - font.size,
            _ => pos.y,
        };
        for seg in segments {
            if let emoji::Segment::Emoji(ch) = seg {
                if let Some(tex) = self.emoji_texture(ui.ctx(), ch) {
                    let rect = egui::Rect::from_min_size(
                        egui::pos2(x, top + (font.size - em) / 2.0),
                        egui::vec2(em, em));
                    // CSS opacity reaches text as colour alpha; the
                    // emoji bitmap must dim with it (web opacity:.3
                    // empty-state icon), not paint full bright.
                    p.image(tex.id(), rect,
                            egui::Rect::from_min_max(egui::pos2(0.0, 0.0),
                                                     egui::pos2(1.0, 1.0)),
                            alpha(egui::Color32::WHITE, color.a()));
                } else {
                    p.text(egui::pos2(x, top), egui::Align2::LEFT_TOP,
                           ch.to_string(), font.clone(), color);
                }
                x += em;
            } else if let emoji::Segment::Text(t) = seg {
                let w = text_width(p, &t, font.clone(), 0.0);
                p.text(egui::pos2(x, top), egui::Align2::LEFT_TOP,
                       &t, font.clone(), color);
                x += w;
            }
        }
    }

    /// Empty-list copy. A leading pictograph is the web empty-state
    /// icon (`<div class=x-empty-icon>📄</div><div>No notes yet</div>`
    /// in a centred flex column): paint icon over text, centred in
    /// the box. The icon is the colour emoji bitmap at its CSS
    /// font-size/opacity (`empty_icon_*` from the converter), as
    /// the web renders it; painting it as a sans text glyph gave a
    /// thin outline where the web shows the filled page dimmed.
    /// Plain copy keeps the left-top paint.
    fn paint_empty_text(&mut self, ui: &egui::Ui, p: &egui::Painter,
                        rect: egui::Rect, text: &str,
                        style: &serde_json::Value) {
        let mut chars = text.chars();
        let first = chars.next().unwrap_or(' ');
        let rest = chars.as_str().trim_start();
        if (first as u32) >= 0x2190 && !rest.is_empty()
            && rest.chars().next().is_some_and(|c| c.is_alphanumeric()) {
            let cx = rect.center().x;
            let cy = rect.center().y;
            let icon_px = sty_val(style, &["empty_icon_font_size"])
                .and_then(parse_f32_value).unwrap_or(20.0);
            let icon_opacity = sty_val(style, &["empty_icon_opacity"])
                .and_then(parse_f32_value).unwrap_or(0.43);
            let font = sty_val(style, &["empty_font_size"])
                .and_then(parse_f32_value).unwrap_or(11.0);
            let base = sty_val(style, &["empty_color"])
                .and_then(|v| v.as_str()).and_then(parse_css_color)
                .unwrap_or(TEXT_SECONDARY);
            let gap = 4.0;
            let icon_cy = cy - (font + gap) / 2.0;
            let tex = if emoji::has_emoji_presentation(first) {
                self.emoji_texture(ui.ctx(), first)
            } else { None };
            if let Some(tex) = tex {
                // The bitmap's ink fills ~0.95 of its box height;
                // the web glyph ink is ~1.1em tall at the CSS
                // font-size, so the box runs 1.2em (inline emoji
                // in draw_rich_text uses 1.3em for the same reason).
                let box_px = icon_px * 1.2;
                let r = egui::Rect::from_center_size(
                    egui::pos2(cx, icon_cy), egui::vec2(box_px, box_px));
                p.image(tex.id(), r,
                        egui::Rect::from_min_max(egui::pos2(0.0, 0.0),
                                                 egui::pos2(1.0, 1.0)),
                        alpha(egui::Color32::WHITE,
                              (icon_opacity.clamp(0.0, 1.0) * 255.0) as u8));
            } else {
                p.text(egui::pos2(cx, icon_cy), egui::Align2::CENTER_CENTER,
                       first.to_string(), sans(icon_px),
                       dim(base, icon_opacity));
            }
            p.text(egui::pos2(cx, cy + (icon_px + gap) / 2.0),
                   egui::Align2::CENTER_CENTER, rest, sans(font), base);
        } else {
            // The empty element's own paint (`.ws2-empty { opacity:.65;
            // padding:8px }`, inheriting the card font): without it the
            // copy sat flush, bright and small where the web indents
            // and dims it. No declared paint keeps the old secondary
            // 11px at the corner.
            let pad = sty_val(style, &["empty_padding"])
                .and_then(parse_padding).unwrap_or([0.0; 4]);
            let opacity = sty_val(style, &["empty_opacity"])
                .and_then(parse_f32_value);
            let font = sty_val(style, &["empty_font_size"])
                .and_then(parse_f32_value).unwrap_or(11.0);
            let base = sty_val(style, &["empty_color"])
                .and_then(|v| v.as_str()).and_then(parse_css_color)
                .unwrap_or(if opacity.is_some() {
                    TEXT_PRIMARY
                } else {
                    TEXT_SECONDARY
                });
            let color = dim(base, opacity.unwrap_or(1.0));
            p.text(egui::pos2(rect.min.x + pad[3], rect.min.y + pad[0]),
                   egui::Align2::LEFT_TOP, text, sans(font), color);
        }
    }

    /// Host image texture (scene button / extension icon path), fetched
    /// once through the action worker; None while loading or on error.
    fn host_image(&mut self, path: &str) -> Option<egui::TextureHandle> {
        if !self.images.contains_key(path) {
            self.images.insert(path.to_string(), None);
            if self.connected {
                let _ = self.act_tx.send(ActCmd::Image {
                    path: path.to_string() });
            }
        }
        self.images.get(path).cloned().flatten()
    }

    /// Local Linux process icon texture (procicon), cached per name
    /// including misses so the filesystem is scanned once per name.
    fn local_process_icon(&mut self, ctx: &egui::Context,
                          pid: Option<u64>, name: &str)
                          -> Option<egui::TextureHandle> {
        if name.is_empty() && pid.is_none() { return None; }
        let key = format!("procicon:{}", name.to_ascii_lowercase());
        if !self.images.contains_key(&key) {
            let tex = procicon::process_icon_png(pid, name)
                .and_then(|bytes| image::load_from_memory(&bytes).ok())
                .map(|img| {
                    let rgba = img.to_rgba8();
                    let size = [rgba.width() as usize,
                                rgba.height() as usize];
                    let color = egui::ColorImage::from_rgba_unmultiplied(
                        size, rgba.as_raw());
                    ctx.load_texture(key.clone(), color,
                                     egui::TextureOptions::LINEAR)
                });
            self.images.insert(key.clone(), tex);
        }
        self.images.get(&key).cloned().flatten()
    }

    /// QA hook (--simulate-drag ext:col,row): one real layout move through
    /// the same try_move + persist path a mouse drag uses.
    /// QA --drag: press at the start, move in steps, release at the end.
    /// QA steps (--click/--drag/--wheel/--type) in argument order.
    fn inject_steps(&mut self, raw: &mut egui::RawInput) {
        if self.sim_i >= self.sim_steps.len() { return; }
        if self.frames < self.sim_due || !self.host_checked { return; }
        // A previous step may have started a slow action (trimesh, OCR...):
        // wait for it so the next click sees its result.
        if self.sim_i > 0 && self.sim_phase == 0 && !self.pending.is_empty() {
            return;
        }
        let step = self.sim_steps[self.sim_i].clone();
        let dbg = std::env::var("CF_DEBUG_CELLS").is_ok();
        let button = |pos: egui::Pos2, pressed: bool| egui::Event::PointerButton {
            pos, button: egui::PointerButton::Primary, pressed,
            modifiers: egui::Modifiers::default() };
        match step {
            SimStep::Click { pos, when } => {
                if let Some(target) = &when {
                    if !self.seen_widgets.contains(target) { return; }
                }
                if dbg {
                    eprintln!("inject click phase {} at {:?}", self.sim_phase, pos);
                }
                if self.sim_phase == 0 {
                    raw.events.push(egui::Event::PointerMoved(pos));
                    raw.events.push(button(pos, true));
                    self.sim_phase = 1;
                } else {
                    raw.events.push(button(pos, false));
                    self.finish_step();
                }
            }
            SimStep::Drag { a, b } => {
                if let Some(target) = &self.drag_when {
                    if !self.seen_widgets.contains(target) { return; }
                }
                // Wait for a quiet moment (all action fetches settled, e.g.
                // MSD's LCD images) so the drag hits real cells; capped so a
                // polling extension cannot starve it.
                let quiet = !self.values.values().any(|v| v.inflight);
                if !quiet && self.frames < self.sim_due + 380 { return; }
                let f = self.sim_phase as f32 / 5.0;
                let pos = egui::pos2(a.x + (b.x - a.x) * f,
                                     a.y + (b.y - a.y) * f);
                match self.sim_phase {
                    0 => {
                        raw.events.push(egui::Event::PointerMoved(a));
                        raw.events.push(button(a, true));
                        if dbg { eprintln!("inject drag press at {a:?}"); }
                    }
                    1..=4 => {
                        raw.events.push(egui::Event::PointerMoved(pos));
                        if dbg {
                            eprintln!("inject drag move {} to {pos:?}", self.sim_phase);
                        }
                    }
                    _ => {
                        raw.events.push(egui::Event::PointerMoved(b));
                        raw.events.push(button(b, false));
                        if dbg { eprintln!("inject drag release at {b:?}"); }
                        self.finish_step();
                        return;
                    }
                }
                self.sim_phase += 1;
            }
            SimStep::Wheel { pos, dy } => {
                raw.events.push(egui::Event::PointerMoved(pos));
                raw.events.push(egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Line,
                    delta: egui::vec2(0.0, dy),
                    modifiers: egui::Modifiers::default(),
                });
                if dbg { eprintln!("inject wheel {dy} at {pos:?}"); }
                self.finish_step();
            }
            SimStep::Text(t) => {
                raw.events.push(egui::Event::Text(t.clone()));
                if dbg { eprintln!("inject text {t:?}"); }
                self.finish_step();
            }
            SimStep::Key { key, mods } => {
                let pressed = self.sim_phase == 0;
                raw.events.push(egui::Event::Key {
                    key, physical_key: Some(key), pressed, repeat: false,
                    modifiers: mods,
                });
                if dbg { eprintln!("inject key {key:?} pressed={pressed}"); }
                if pressed { self.sim_phase = 1; } else { self.finish_step(); }
            }
            SimStep::Drop { pos, path } => {
                raw.events.push(egui::Event::PointerMoved(pos));
                raw.dropped_files.push(egui::DroppedFile {
                    path: Some(std::path::PathBuf::from(&path)),
                    name: std::path::Path::new(&path).file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_else(|| path.clone()),
                    ..Default::default()
                });
                if dbg { eprintln!("inject drop {path} at {pos:?}"); }
                self.finish_step();
            }
        }
    }

    fn finish_step(&mut self) {
        self.sim_i += 1;
        self.sim_phase = 0;
        self.sim_due = self.frames + 40;
    }

    fn maybe_simulate_drag(&mut self) {        if self.simulate_drag_done { return; }
        let Some((ext_id, col, row)) = self.simulate_drag.clone() else { return };
        self.simulate_drag_done = true;
        let active_id = self.active_scene.clone();
        if let Some(sc) = self.scenes.iter_mut().find(|s| s.id == active_id) {
            if layout::try_move(sc, &ext_id, col, row) {
                self.toast(format!("moved {ext_id} to {},{}", col + 1, row + 1));
                self.persist_layout();
            } else {
                self.toast(format!("move refused for {ext_id}"));
            }
        }
    }

    fn poll(&mut self) {
        self.last_poll = Instant::now();
    }
}


/// Word-wrap to a character budget (toolmenu panels).
fn wrap_text(text: &str, max_chars: usize) -> Vec<String> {
    let mut lines = Vec::new();
    for raw in text.lines() {
        let mut line = String::new();
        for word in raw.split_whitespace() {
            if line.len() + word.len() + 1 > max_chars && !line.is_empty() {
                lines.push(std::mem::take(&mut line));
            }
            if !line.is_empty() { line.push(' '); }
            line.push_str(word);
        }
        lines.push(line);
    }
    if lines.is_empty() { lines.push(String::new()); }
    lines
}

/// Scalar action value as display text; containers summarize, not dump.
fn scalar_text(v: &serde_json::Value) -> String {
    match v {
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Number(n) => n.to_string(),
        serde_json::Value::Bool(b) => b.to_string(),
        serde_json::Value::Null => String::new(),
        // A scalar list is display text on the web (managers.join):
        // join it, never "[1 items]". Object lists still summarize.
        serde_json::Value::Array(a)
            if a.iter().all(|x| !x.is_object() && !x.is_array()) =>
            a.iter().map(scalar_text).collect::<Vec<_>>().join(" · "),
        serde_json::Value::Array(a) => format!("[{} items]", a.len()),
        serde_json::Value::Object(o) => {
            if let Some(t) = o.get("text").or_else(|| o.get("label"))
                .and_then(|t| t.as_str()) {
                t.to_string()
            } else {
                format!("{{{} fields}}", o.len())
            }
        }
    }
}

/// List widget rows: [{label|key, value}] or plain strings (05-value.js).
fn list_rows(v: Option<&serde_json::Value>) -> Vec<(String, String)> {
    let Some(serde_json::Value::Array(items)) = v else {
        return Vec::new();
    };
    items.iter().map(|item| match item {
        serde_json::Value::String(s) => (String::new(), s.clone()),
        serde_json::Value::Object(obj) => (
            obj.get("label").or_else(|| obj.get("key"))
                .or_else(|| obj.get("title"))
                .or_else(|| obj.get("name"))
                .or_else(|| obj.get("time"))
                .or_else(|| obj.get("timestamp"))
                .map(scalar_text).unwrap_or_default(),
            obj.get("value").or_else(|| obj.get("body"))
                .or_else(|| obj.get("description"))
                .or_else(|| obj.get("text"))
                .or_else(|| obj.get("subtitle"))
                .or_else(|| obj.get("status"))
                .map(scalar_text).unwrap_or_default()),
        other => (String::new(), scalar_text(other)),
    }).collect()
}

/// menu.js result panel formatting: scalar as-is, object as JSON.
fn format_action_value(v: &serde_json::Value) -> String {
    match v {
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Null => String::new(),
        other => serde_json::to_string_pretty(other)
            .unwrap_or_else(|_| other.to_string()),
    }
}

/// A percentage out of whatever an action returned: a bare number/string
/// or an object with percent/pct/value/usage keys or used/total ratio.
fn parse_percent_value(v: &serde_json::Value) -> Option<f32> {
    use serde_json::Value;
    fn as_f32(v: &Value) -> Option<f32> {
        match v {
            Value::Number(n) => n.as_f64().map(|x| x as f32),
            Value::String(s) => s.trim().trim_end_matches('%').trim()
                .parse::<f32>().ok(),
            _ => None,
        }
    }
    if let Some(n) = as_f32(v) {
        return Some(n.clamp(0.0, 100.0));
    }
    let obj = v.as_object()?;
    for key in ["percent", "percentage", "pct", "value", "usage",
                "cpu", "ram", "disk", "gpu", "load"] {
        if let Some(n) = obj.get(key).and_then(as_f32) {
            return Some(n.clamp(0.0, 100.0));
        }
    }
    let used = obj.get("used").and_then(as_f32)
        .or_else(|| obj.get("used_gb").and_then(as_f32));
    let total = obj.get("total").and_then(as_f32)
        .or_else(|| obj.get("total_gb").and_then(as_f32));
    match (used, total) {
        (Some(u), Some(t)) if t > 0.0 =>
            Some((100.0 * u / t).clamp(0.0, 100.0)),
        _ => None,
    }
}

/// Chart centre text, web `formatValue` semantics (06-format.js):
/// a backend `label` wins (RAM "91% 7.7/8.4G", GPU "N/A"), then
/// the declared format; an object with neither reads "--", not an
/// invented percent (system_monitor CPU/DISK on web).
fn chart_value_text(v: &serde_json::Value, format: &str) -> String {
    if let Some(label) = v.get("label").and_then(|l| l.as_str()) {
        if !label.is_empty() { return label.to_string(); }
    }
    match format {
        "percent" => parse_percent_value(v)
            .map(|n| format!("{n:.1}%")).unwrap_or_else(|| "--".into()),
        "bytes" => v.as_f64()
            .or_else(|| v.get("bytes").and_then(|b| b.as_f64()))
            .map(|n| fmt_bytes(n as f32)).unwrap_or_else(|| "--".into()),
        "temp" => v.as_f64()
            .or_else(|| v.get("temp").and_then(|t| t.as_f64()))
            .map(|n| format!("{n:.0}\u{00b0}C"))
            .unwrap_or_else(|| "--".into()),
        _ if v.is_object() || v.is_array() => "--".into(),
        _ => scalar_text(v),
    }
}

// ---- text helpers: CSS letter-spacing, mono headers, glow ----
fn mono(size: f32) -> egui::FontId { egui::FontId::monospace(size) }
fn sans(size: f32) -> egui::FontId { egui::FontId::proportional(size) }
fn terminal_font(size: f32) -> egui::FontId {
    egui::FontId::new(size, egui::FontFamily::Name("terminal".into()))
}

/// xterm cell height: the font's own ascent+descent (about 1.18em
/// for the faces in the web stack) times the `lineHeight` option.
/// A style value over 3 is already a px line box from CSS.
fn terminal_row_height(font_size: f32, line_height: Option<f32>) -> f32 {
    match line_height {
        Some(v) if v > 3.0 => v.max(font_size),
        Some(v) if v > 0.0 => font_size * 1.18 * v.clamp(0.5, 3.0),
        _ => font_size * 1.18,
    }
}

/// Which cursor shape xterm paints, if any. Before the first focus
/// (or alternate-buffer switch) its cursor is uninitialised and
/// paints nothing; focused it follows `cursorStyle` and disappears
/// in the blink off-phase; blurred it follows
/// `cursorInactiveStyle` (outline by default, `none` hides it).
fn terminal_cursor_paint<'a>(focused: bool, initialized: bool,
                             blink: bool, phase_on: bool,
                             style: &'a str,
                             inactive_style: &'a str) -> Option<&'a str> {
    if focused {
        if blink && !phase_on { None } else { Some(style) }
    } else if !initialized || inactive_style == "none" {
        None
    } else {
        Some(inactive_style)
    }
}

/// Use the same faces the web shell resolves from its CSS stack:
/// `'Inter', 'Segoe UI', ...` (Segoe UI on Windows) and
/// `'JetBrains Mono', 'Fira Code', 'Cascadia Code', ...` (Cascadia Code
/// or Consolas on Windows). Missing files simply keep egui's defaults.
// ---- generic declarative layout engine (no extension knowledge) ----
//
// Extension manifests may describe nested containers in `widgets[]`:
//   column / row / grid / section / card / tabs / stack / scroll
// with `children: [...]` and a CSS-like `style` object (padding, gap,
// width, height, grow, columns, rows, bg, border, radius, color,
// font_size, bold, mono, align, justify). Legacy flat widgets keep
// working unchanged; layout leaves are the same declarative widget types
// plus heading / paragraph / divider / spacer / image.

#[derive(Clone, Copy, Debug, PartialEq)]
enum Len {
    Px(f32),
    Pct(f32),
}

impl Len {
    fn resolve(self, base: f32) -> f32 {
        match self {
            Len::Px(v) => v,
            Len::Pct(p) => base * p / 100.0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Align {
    Start,
    Center,
    End,
    Stretch,
}

/// CSS margin side: fixed px or `auto` (absorbs free space in a flex
/// column/row; `margin-top: auto` is how web footers pin to the
/// bottom of a full-height card).
#[derive(Clone, Copy, Debug, PartialEq)]
enum Margin {
    Px(f32),
    Auto,
}

impl Margin {
    fn px(self) -> f32 {
        match self { Margin::Px(v) => v, Margin::Auto => 0.0 }
    }
    fn is_auto(self) -> bool { matches!(self, Margin::Auto) }
}

fn parse_margin_value(v: &serde_json::Value) -> Option<Margin> {
    if let Some(n) = v.as_f64() { return Some(Margin::Px(n as f32)); }
    let s = v.as_str()?.trim().to_ascii_lowercase();
    if s == "auto" { return Some(Margin::Auto); }
    s.trim_end_matches("px").trim().parse::<f32>().ok().map(Margin::Px)
}

/// Distribute leftover free space equally over auto margin slots
/// (CSS flex auto margins); px slots keep 0 extra.
fn auto_margin_shares(remaining: f32, autos: &[bool]) -> Vec<f32> {
    let count = autos.iter().filter(|a| **a).count();
    if count == 0 || remaining <= 0.0 {
        return vec![0.0; autos.len()];
    }
    let share = remaining / count as f32;
    autos.iter().map(|a| if *a { share } else { 0.0 }).collect()
}

/// A footer-named last child in a start-justified column with free
/// space and nothing else absorbing it pins to the bottom, like the
/// web `margin-top: auto` the converter may not have emitted.
fn footer_pin_index(ids: &[String], justify_start: bool,
                    scrollable: bool, absorbed: bool,
                    remaining: f32) -> Option<usize> {
    if !justify_start || scrollable || absorbed || remaining <= 1.0 {
        return None;
    }
    let last = ids.last()?;
    let low = last.to_ascii_lowercase();
    (low.contains("foot") || low.ends_with("-foot")
        || low.contains("footer")).then(|| ids.len() - 1)
}

/// Static position offset of an abspos child with no offsets inside
/// a flex parent: justify is the main axis, align the cross axis.
fn absolute_static_offset(kind: &str, align: Option<Align>,
                          justify: Option<Justify>,
                          base_w: f32, base_h: f32,
                          cw: f32, chh: f32) -> (f32, f32) {
    fn place(center: bool, end: bool, base: f32, size: f32) -> f32 {
        if center { ((base - size) / 2.0).max(0.0) }
        else if end { (base - size).max(0.0) }
        else { 0.0 }
    }
    if kind == "center" {
        return (place(true, false, base_w, cw),
                place(true, false, base_h, chh));
    }
    let row = kind == "row";
    let (h_center, h_end) = if row {
        (justify == Some(Justify::Center), justify == Some(Justify::End))
    } else {
        (align == Some(Align::Center), align == Some(Align::End))
    };
    let (v_center, v_end) = if row {
        (align == Some(Align::Center), align == Some(Align::End))
    } else {
        (justify == Some(Justify::Center), justify == Some(Justify::End))
    };
    (place(h_center, h_end, base_w, cw),
     place(v_center, v_end, base_h, chh))
}

/// Row widths: base sizes plus each grow weight's share of the
/// leftover (`flex: 1 1 60px` grows from 60, not stuck at 60).
fn flex_row_widths(fixed: &[Option<f32>], weights: &[f32],
                   remaining: f32) -> Vec<f32> {
    let flex_sum: f32 = weights.iter().sum();
    fixed.iter().enumerate().map(|(i, base)| {
        let share = if flex_sum > 0.0 {
            remaining * weights[i] / flex_sum
        } else { 0.0 };
        base.unwrap_or(0.0) + share
    }).collect()
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Justify {
    Start,
    Center,
    End,
    SpaceBetween,
    SpaceAround,
    SpaceEvenly,
}

#[derive(Clone, Debug)]
struct BoxStyle {
    pad_t: f32,
    pad_r: f32,
    pad_b: f32,
    pad_l: f32,
    gap: Option<f32>,
    width: Option<Len>,
    height: Option<Len>,
    grow: f32,
    shrink: f32,
    basis: Option<Len>,
    min_w: Option<Len>,
    max_w: Option<Len>,
    min_h: Option<Len>,
    max_h: Option<Len>,
    wrap: bool,
    columns: Option<usize>,
    rows: Option<usize>,
    bg: Option<egui::Color32>,
    bg_gradient: Option<Gradient>,
    /// `bg` came from the `fill` key alone: on a bar that is the
    /// progress fill, not the box background.
    bg_from_fill: bool,
    border: Option<egui::Color32>,
    border_w: Option<f32>,
    border_dashed: bool,
    /// Single-side borders (border-top divider etc.): top/right/bottom/left.
    border_sides: [Option<(egui::Color32, f32)>; 4],
    radius: Option<f32>,
    color: Option<egui::Color32>,
    font_size: Option<f32>,
    bold: bool,
    mono: Option<bool>,
    align: Option<Align>,
    align_self: Option<Align>,
    text_align: Option<Align>,
    justify: Option<Justify>,
    direction: Option<bool>,
    display: Option<String>,
    absolute: bool,
    left: Option<Len>,
    top: Option<Len>,
    right: Option<Len>,
    bottom: Option<Len>,
    tile_height: Option<f32>,
    margin_t: Margin,
    margin_r: Margin,
    margin_b: Margin,
    margin_l: Margin,
    /// Converter may emit `pin_bottom: true` / `pin: "bottom"` for a
    /// footer instead of margin-top:auto; same layout effect.
    pin_bottom: bool,
    line_height: Option<f32>,
    ellipsis: bool,
    icon_size: Option<f32>,
    opacity: f32,
    /// Declared CSS `:disabled` opacity from the converter; None
    /// keeps the host widget-button dimming (0.5) for hand-written
    /// declarative widgets. Some(1.0) = web declares no dimming.
    disabled_opacity: Option<f32>,
    /// Declared CSS `:focus` paint from the converter: border colour
    /// (and width for an outline), plus the box-shadow glow.
    focus_border: Option<egui::Color32>,
    focus_border_w: Option<f32>,
    focus_glow: Option<egui::Color32>,
    focus_glow_blur: f32,
    focus_glow_spread: f32,
}

/// Dash segments along a rounded-rect perimeter (centreline inset by
/// half the border width, corner radius shrunk the same way, like
/// CSS). Painting the four sides as straight runs squared off a
/// `border:2px dashed; border-radius:12px` drop zone whose web
/// corners curve.
fn dashed_rounded_segments(rect: egui::Rect, bw: f32, radius: f32)
    -> Vec<[egui::Pos2; 2]> {
    let inset = bw / 2.0;
    let r = (radius - inset).max(0.0)
        .min((rect.width() / 2.0 - inset).max(0.0))
        .min((rect.height() / 2.0 - inset).max(0.0));
    let (x0, y0) = (rect.min.x + inset, rect.min.y + inset);
    let (x1, y1) = (rect.max.x - inset, rect.max.y - inset);
    // Perimeter polyline, clockwise from the top-left arc end.
    let mut pts: Vec<egui::Pos2> = Vec::new();
    let corners = [
        (x1 - r, y0 + r, -std::f32::consts::FRAC_PI_2),
        (x1 - r, y1 - r, 0.0),
        (x0 + r, y1 - r, std::f32::consts::FRAC_PI_2),
        (x0 + r, y0 + r, std::f32::consts::PI),
    ];
    pts.push(egui::pos2(x0 + r, y0));
    for (cx, cy, start) in corners {
        let steps = ((r * std::f32::consts::FRAC_PI_2) / 3.0)
            .ceil().max(1.0) as usize;
        for i in 1..=steps {
            let a = start + (i as f32 / steps as f32)
                * std::f32::consts::FRAC_PI_2;
            pts.push(egui::pos2(cx + r * a.cos(), cy + r * a.sin()));
        }
        // Straight run to the next corner's arc start.
        let next = match (cx, cy) {
            (x, y) if x == x1 - r && y == y0 + r => egui::pos2(x1, y1 - r),
            (x, y) if x == x1 - r && y == y1 - r => egui::pos2(x0 + r, y1),
            (x, y) if x == x0 + r && y == y1 - r => egui::pos2(x0, y0 + r),
            _ => egui::pos2(x0 + r, y0),
        };
        pts.push(next);
    }
    // Walk the polyline emitting dash/gap runs by arc length.
    let (dash, gap) = (4.0f32, 3.0f32);
    let mut out = Vec::new();
    let mut phase = 0.0f32; // position inside dash+gap cycle
    for seg in pts.windows(2) {
        let (a, b) = (seg[0], seg[1]);
        let len = a.distance(b);
        if len <= 0.0 { continue; }
        let mut t = 0.0f32;
        while t < len {
            let cycle_left = if phase < dash { dash - phase }
                             else { dash + gap - phase };
            let step = cycle_left.min(len - t);
            if phase < dash {
                out.push([a.lerp(b, t / len),
                          a.lerp(b, (t + step) / len)]);
            }
            t += step;
            phase = (phase + step) % (dash + gap);
        }
    }
    out
}

/// CSS dashed border: short segments around the rounded perimeter.
fn paint_dashed_rect(p: &egui::Painter, rect: egui::Rect, bw: f32,
                     radius: f32, color: egui::Color32) {
    let stroke = egui::Stroke::new(bw, color);
    for seg in dashed_rounded_segments(rect, bw, radius) {
        p.line_segment(seg, stroke);
    }
}

/// Feather glyph side inside an icon button's content box. The svg
/// is a flex item: side padding squeezes it (30px button, 10px
/// padding -> 10x16 svg on the web) and preserveAspectRatio=meet
/// fits the square viewBox to the smaller side, centred. The header
/// painter drew the raw 16px icon_size, so metadata's reset glyph
/// painted large and bright where the body's identical buttons
/// already fit the content box.
fn icon_glyph_fit(rect: egui::Rect, st: &BoxStyle, icon_size: f32) -> f32 {
    let sz = icon_size.min((rect.width().min(rect.height()) * 0.9).max(8.0));
    let gw = sz.min((rect.width() - st.pad_l - st.pad_r).max(6.0));
    let gh = sz.min((rect.height() - st.pad_t - st.pad_b).max(6.0));
    gw.min(gh)
}

/// Text colour when the manifest declares none. The converter emits
/// a colour only when CSS or an ancestor declares one; absence is
/// inheritance from the shell body, whose reset colour is
/// --text-primary. Paragraphs fell back to TEXT_SECONDARY, so
/// morning_brief's date and rows painted #7a8ba8 where the web
/// paints #c8d6e5. The muted kinds keep the secondary ink their
/// name promises.
fn text_default_color(kind: &str) -> egui::Color32 {
    match kind {
        "subtitle" | "muted" | "caption" => TEXT_SECONDARY,
        _ => TEXT_PRIMARY,
    }
}

impl Default for BoxStyle {
    fn default() -> Self {
        BoxStyle {
            pad_t: 0.0, pad_r: 0.0, pad_b: 0.0, pad_l: 0.0,
            gap: None, width: None, height: None, grow: 0.0,
            shrink: 1.0, basis: None, min_w: None, max_w: None,
            min_h: None, max_h: None, wrap: false,
            columns: None, rows: None,
            bg: None, bg_gradient: None, bg_from_fill: false,
            border: None, border_w: None,
            border_dashed: false,
            border_sides: [None; 4], radius: None,
            color: None, font_size: None, bold: false, mono: None,
            align: None, align_self: None, text_align: None,
            justify: None, direction: None, display: None,
            absolute: false, left: None, top: None, right: None,
            bottom: None, tile_height: None,
            margin_t: Margin::Px(0.0), margin_r: Margin::Px(0.0),
            margin_b: Margin::Px(0.0), margin_l: Margin::Px(0.0),
            pin_bottom: false, line_height: None,
            ellipsis: false, icon_size: None, opacity: 1.0,
            disabled_opacity: None,
            focus_border: None, focus_border_w: None,
            focus_glow: None, focus_glow_blur: 0.0,
            focus_glow_spread: 0.0,
        }
    }
}

fn sty_val<'a>(v: &'a serde_json::Value, keys: &[&str])
               -> Option<&'a serde_json::Value> {
    let o = v.as_object()?;
    for k in keys {
        if let Some(x) = o.get(*k) {
            return Some(x);
        }
    }
    None
}

fn parse_len_value(v: &serde_json::Value) -> Option<Len> {
    if let Some(n) = v.as_f64() {
        return Some(Len::Px(n as f32));
    }
    let s = v.as_str()?.trim().to_ascii_lowercase();
    if let Some(p) = s.strip_suffix('%') {
        return p.trim().parse::<f32>().ok().map(Len::Pct);
    }
    if let Some(p) = s.strip_suffix("px") {
        return p.trim().parse::<f32>().ok().map(Len::Px);
    }
    s.parse::<f32>().ok().map(Len::Px)
}

fn parse_f32_value(v: &serde_json::Value) -> Option<f32> {
    if let Some(n) = v.as_f64() {
        return Some(n as f32);
    }
    let s = v.as_str()?.trim().to_ascii_lowercase();
    let s = s.trim_end_matches('%').trim_end_matches("px").trim();
    s.parse::<f32>().ok()
}

fn parse_css_color(s: &str) -> Option<egui::Color32> {
    let raw = s.trim();
    if raw.is_empty() { return None; }
    let low = raw.to_ascii_lowercase();
    if low == "transparent" { return Some(egui::Color32::TRANSPARENT); }
    if let Some(inner) = low.strip_prefix("var(") {
        let name = inner.split(')').next().unwrap_or("").split(',').next()
            .unwrap_or("").trim().trim_start_matches("--");
        return match name {
            "accent-cyan" | "accent" => Some(ACCENT_CYAN),
            "accent-blue" => Some(ACCENT_BLUE),
            "accent-green" => Some(ACCENT_GREEN),
            "accent-red" => Some(ACCENT_RED),
            "accent-yellow" => Some(ACCENT_YELLOW),
            "accent-orange" => Some(ACCENT_ORANGE),
            "accent-purple" => Some(ACCENT_PURPLE),
            "bg-primary" => Some(BG_PRIMARY),
            "bg-secondary" => Some(BG_SECONDARY),
            "bg-tertiary" => Some(BG_TERTIARY),
            "bg-widget" => Some(BG_WIDGET),
            "border-color" | "border-light" => Some(BORDER_COLOR),
            "text-primary" => Some(TEXT_PRIMARY),
            "text-secondary" | "text-muted" | "text-dim" => Some(TEXT_SECONDARY),
            // Unknown shell variable: CSS fallback wins, as on the web
            // (var(--text, rgba(255,255,255,0.92)) and friends).
            _ => inner.split_once(',').and_then(|(_, fb)| {
                parse_css_color(fb.trim().trim_end_matches(')').trim())
            }),
        };
    }
    match low.as_str() {
        "white" => return Some(egui::Color32::WHITE),
        "black" => return Some(egui::Color32::BLACK),
        "red" => return Some(ACCENT_RED),
        "green" | "lime" => return Some(ACCENT_GREEN),
        "cyan" | "aqua" => return Some(ACCENT_CYAN),
        "yellow" => return Some(ACCENT_YELLOW),
        "orange" => return Some(ACCENT_ORANGE),
        "purple" => return Some(ACCENT_PURPLE),
        "blue" => return Some(ACCENT_BLUE),
        _ => {}
    }
    if let Some(hex) = raw.strip_prefix('#') {
        let h = hex.trim();
        if h.len() == 3 || h.len() == 4 {
            let mut vals = Vec::new();
            for ch in h.chars() {
                let d = ch.to_digit(16)? as u8;
                vals.push(d * 17);
            }
            if vals.len() == 3 {
                return Some(egui::Color32::from_rgb(vals[0], vals[1], vals[2]));
            }
            return Some(egui::Color32::from_rgba_unmultiplied(
                vals[0], vals[1], vals[2], vals[3]));
        }
        if h.len() == 6 || h.len() == 8 {
            let parse = |a: usize, b: usize| u8::from_str_radix(&h[a..b], 16).ok();
            let r = parse(0, 2)?;
            let g = parse(2, 4)?;
            let b = parse(4, 6)?;
            if h.len() == 8 {
                let a = parse(6, 8)?;
                return Some(egui::Color32::from_rgba_unmultiplied(r, g, b, a));
            }
            return Some(egui::Color32::from_rgb(r, g, b));
        }
    }
    if let Some(rest) = raw.strip_prefix("rgb(").or_else(|| raw.strip_prefix("rgba(")) {
        let inside = rest.trim_end_matches(')');
        let parts: Vec<&str> = inside.split(',').map(|s| s.trim()).collect();
        if parts.len() >= 3 {
            let r = parts[0].parse::<f32>().ok()?.clamp(0.0, 255.0) as u8;
            let g = parts[1].parse::<f32>().ok()?.clamp(0.0, 255.0) as u8;
            let b = parts[2].parse::<f32>().ok()?.clamp(0.0, 255.0) as u8;
            let a = if parts.len() >= 4 {
                let av = parts[3].parse::<f32>().ok()?;
                if av <= 1.0 { (av * 255.0).round().clamp(0.0, 255.0) as u8 }
                else { av.clamp(0.0, 255.0) as u8 }
            } else { 255 };
            return Some(egui::Color32::from_rgba_unmultiplied(r, g, b, a));
        }
    }
    None
}

/// Pull the first colour token out of values like "1px solid #2a2a5e".
fn parse_css_color_loose(s: &str) -> Option<egui::Color32> {
    // An unresolved JS template (`{{active ? var(--accent) : ...}}`)
    // is not a colour: extracting var(--accent) painted every level
    // button solid cyan.
    if s.contains("{{") { return None; }
    if let Some(c) = parse_css_color(s) { return Some(c); }
    let trimmed = s.trim();
    let low = trimmed.to_ascii_lowercase();
    // Gradients (linear-gradient / radial-gradient): use the first colour
    // stop; native cards paint a solid approximation of the CSS gradient.
    if low.starts_with("linear-gradient(") || low.starts_with("radial-gradient(") {
        if let Some(open) = trimmed.find('(') {
            let inside = &trimmed[open + 1..];
            // Colour stops may contain nested rgb(...)/rgba(...) parentheses.
            let mut depth = 0i32;
            let mut end = inside.len();
            for (i, ch) in inside.char_indices() {
                match ch {
                    '(' => depth += 1,
                    ')' if depth == 0 => { end = i; break; }
                    ')' => depth -= 1,
                    _ => {}
                }
            }
            let body = &inside[..end];
            let mut parts: Vec<&str> = body.split(',').map(|x| x.trim()).collect();
            // Re-join colour function arguments split on commas: e.g.
            // "rgba(23, 27, 35, 1)" -> keep as one token.
            let mut args: Vec<String> = Vec::new();
            let mut cur = String::new();
            let mut pd = 0i32;
            for part in parts.drain(..) {
                if cur.is_empty() { cur.push_str(part); }
                else { cur.push(' '); cur.push_str(part); }
                pd += part.matches('(').count() as i32;
                pd -= part.matches(')').count() as i32;
                if pd <= 0 {
                    args.push(std::mem::take(&mut cur));
                    pd = 0;
                }
            }
            if !cur.is_empty() { args.push(cur); }
            for a in args {
                // Drop the angle/position prefix token, keep colour stops.
                let tok = a.trim();
                if tok.is_empty() { continue; }
                if let Some(c) = parse_css_color(tok) { return Some(c); }
                if let Some(c) = parse_css_color_loose(tok) { return Some(c); }
            }
        }
    }
    let low = trimmed.to_ascii_lowercase();
    if let Some(i) = trimmed.find('#') {
        let rest = &s[i..];
        let end = rest.char_indices()
            .find(|(n, c)| *n > 0 && !c.is_ascii_hexdigit())
            .map(|(n, _)| n).unwrap_or(rest.len());
        if let Some(c) = parse_css_color(&rest[..end]) { return Some(c); }
    }
    if let Some(i) = low.find("rgb") {
        let rest = &s[i..];
        if let Some(end) = rest.find(')') {
            if let Some(c) = parse_css_color(&rest[..=end]) { return Some(c); }
        }
    }
    for tok in s.split_whitespace() {
        if let Some(c) = parse_css_color(tok) { return Some(c); }
    }
    None
}

#[derive(Clone, Debug)]
struct Gradient {
    radial: bool,
    center: (f32, f32),
    angle_deg: f32,
    stops: Vec<(f32, egui::Color32)>,
}

impl Gradient {
    fn color_at(&self, t: f32) -> egui::Color32 {
        let t = t.clamp(0.0, 1.0);
        let first = self.stops.first().copied().unwrap_or((0.0, egui::Color32::TRANSPARENT));
        let last = self.stops.last().copied().unwrap_or(first);
        if t <= first.0 { return first.1; }
        if t >= last.0 { return last.1; }
        for pair in self.stops.windows(2) {
            let (p0, c0) = pair[0];
            let (p1, c1) = pair[1];
            if t >= p0 && t <= p1 {
                let f = if p1 > p0 { (t - p0) / (p1 - p0) } else { 0.0 };
                let mix = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * f).round() as u8;
                return egui::Color32::from_rgba_unmultiplied(
                    mix(c0.r(), c1.r()), mix(c0.g(), c1.g()),
                    mix(c0.b(), c1.b()), mix(c0.a(), c1.a()));
            }
        }
        last.1
    }

    fn t_at(&self, rect: egui::Rect, pos: egui::Pos2) -> f32 {
        if self.radial {
            let c = egui::pos2(rect.min.x + rect.width() * self.center.0,
                               rect.min.y + rect.height() * self.center.1);
            let far = [rect.min, egui::pos2(rect.max.x, rect.min.y),
                       egui::pos2(rect.min.x, rect.max.y), rect.max]
                .iter().map(|p| p.distance(c)).fold(0.0f32, f32::max);
            if far <= 0.0 { 0.0 } else { pos.distance(c) / far }
        } else {
            let a = self.angle_deg.to_radians();
            let dir = egui::vec2(a.sin(), -a.cos());
            let span = (rect.width() * dir.x.abs() + rect.height() * dir.y.abs()).max(1.0);
            0.5 + (pos - rect.center()).dot(dir) / span
        }
    }
}

/// CSS gradient background: stops plus radial centre / linear angle.
fn parse_gradient(s: &str) -> Option<Gradient> {
    let trimmed = s.trim();
    let low = trimmed.to_ascii_lowercase();
    let radial = low.starts_with("radial-gradient(");
    if !radial && !low.starts_with("linear-gradient(") { return None; }
    let open = trimmed.find('(')?;
    let inside = trimmed[open + 1..].trim_end().strip_suffix(')')?;
    let mut args: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut depth = 0i32;
    for ch in inside.chars() {
        match ch {
            '(' => depth += 1,
            ')' => depth -= 1,
            ',' if depth == 0 => { args.push(std::mem::take(&mut cur)); continue; }
            _ => {}
        }
        cur.push(ch);
    }
    if !cur.trim().is_empty() { args.push(cur); }
    let mut center = (0.5f32, 0.5f32);
    let mut angle_deg = 180.0f32;
    let mut stops: Vec<(Option<f32>, egui::Color32)> = Vec::new();
    for arg in &args {
        let tok = arg.trim();
        let tlow = tok.to_ascii_lowercase();
        if let Some(c) = parse_css_color_loose(tok) {
            let pos = tok.split_whitespace().last()
                .and_then(|t| t.strip_suffix('%'))
                .and_then(|t| t.parse::<f32>().ok())
                .map(|p| (p / 100.0).clamp(0.0, 1.0));
            stops.push((pos, c));
            continue;
        }
        if let Some(at) = tlow.split(" at ").nth(1) {
            let nums: Vec<f32> = at.split_whitespace()
                .filter_map(|t| t.strip_suffix('%')
                    .and_then(|n| n.parse::<f32>().ok()))
                .map(|p| p / 100.0).collect();
            if nums.len() >= 2 { center = (nums[0], nums[1]); }
        }
        if let Some(deg) = tlow.split_whitespace()
            .find_map(|t| t.strip_suffix("deg")
                .and_then(|n| n.parse::<f32>().ok())) {
            angle_deg = deg;
        } else if tlow.starts_with("to ") {
            angle_deg = match tlow.as_str() {
                "to top" => 0.0,
                "to right" => 90.0,
                "to bottom" => 180.0,
                "to left" => 270.0,
                _ => angle_deg,
            };
        }
    }
    if stops.len() < 2 { return None; }
    let n = stops.len();
    let stops = stops.into_iter().enumerate()
        .map(|(i, (pos, c))| (pos.unwrap_or(i as f32 / (n - 1) as f32), c))
        .collect();
    Some(Gradient { radial, center, angle_deg, stops })
}

/// Gradient fill as a colour mesh clipped to the rounded rect.
fn paint_gradient(p: &egui::Painter, rect: egui::Rect, radius: f32, grad: &Gradient) {
    const N: usize = 20;
    let mut mesh = egui::Mesh::default();
    for iy in 0..=N {
        for ix in 0..=N {
            let pos = egui::pos2(
                rect.min.x + rect.width() * ix as f32 / N as f32,
                rect.min.y + rect.height() * iy as f32 / N as f32);
            mesh.vertices.push(egui::epaint::Vertex {
                pos,
                uv: egui::Pos2::ZERO,
                color: grad.color_at(grad.t_at(rect, pos)),
            });
        }
    }
    let inside = |pos: egui::Pos2| {
        let r = radius.min(rect.width() / 2.0).min(rect.height() / 2.0);
        if r <= 0.0 { return rect.contains(pos); }
        let cx = pos.x.clamp(rect.min.x + r, rect.max.x - r);
        let cy = pos.y.clamp(rect.min.y + r, rect.max.y - r);
        egui::pos2(cx, cy).distance(pos) <= r + 0.5
    };
    for iy in 0..N {
        for ix in 0..N {
            let a = (iy * (N + 1) + ix) as u32;
            let b = a + 1;
            let c = a + (N + 1) as u32;
            let d = c + 1;
            for tri in [[a, b, c], [b, d, c]] {
                let centroid = tri.iter()
                    .fold(egui::Vec2::ZERO, |acc, &i| {
                        acc + mesh.vertices[i as usize].pos.to_vec2()
                    }) / 3.0;
                if inside(centroid.to_pos2()) {
                    mesh.indices.extend_from_slice(&tri);
                }
            }
        }
    }
    p.add(egui::Shape::mesh(mesh));
}

fn parse_padding(v: &serde_json::Value) -> Option<[f32; 4]> {
    if let Some(n) = v.as_f64() {
        let n = n as f32;
        return Some([n, n, n, n]);
    }
    if let Some(arr) = v.as_array() {
        let vals: Vec<f32> = arr.iter().filter_map(parse_f32_value).collect();
        return match vals.len() {
            1 => Some([vals[0]; 4]),
            2 => Some([vals[0], vals[1], vals[0], vals[1]]),
            3 => Some([vals[0], vals[1], vals[2], vals[1]]),
            4 => Some([vals[0], vals[1], vals[2], vals[3]]),
            _ => None,
        };
    }
    let s = v.as_str()?;
    let vals: Vec<f32> = s.split_whitespace().filter_map(|t| {
        t.trim().trim_end_matches("px").parse::<f32>().ok()
    }).collect();
    match vals.len() {
        1 => Some([vals[0]; 4]),
        2 => Some([vals[0], vals[1], vals[0], vals[1]]),
        3 => Some([vals[0], vals[1], vals[2], vals[1]]),
        4 => Some([vals[0], vals[1], vals[2], vals[3]]),
        _ => None,
    }
}

impl BoxStyle {
    fn parse(v: &serde_json::Value) -> Self {
        let mut s = BoxStyle::default();
        if !v.is_object() { return s; }
        if let Some(p) = sty_val(v, &["padding"]).and_then(parse_padding) {
            s.pad_t = p[0]; s.pad_r = p[1]; s.pad_b = p[2]; s.pad_l = p[3];
        }
        if let Some(px) = sty_val(v, &["padding_x", "paddingX"]).and_then(parse_f32_value) {
            s.pad_l = px; s.pad_r = px;
        }
        if let Some(py) = sty_val(v, &["padding_y", "paddingY"]).and_then(parse_f32_value) {
            s.pad_t = py; s.pad_b = py;
        }
        for (alias, field) in [("padding_top", 0), ("paddingTop", 0),
                               ("padding_right", 1), ("paddingRight", 1),
                               ("padding_bottom", 2), ("paddingBottom", 2),
                               ("padding_left", 3), ("paddingLeft", 3)] {
            if let Some(x) = sty_val(v, &[alias]).and_then(parse_f32_value) {
                match field { 0 => s.pad_t = x, 1 => s.pad_r = x,
                              2 => s.pad_b = x, _ => s.pad_l = x }
            }
        }
        // Margins: shorthand (1-4 tokens, px or auto) then per-side.
        if let Some(m) = sty_val(v, &["margin"]) {
            let toks: Vec<Margin> = match m {
                serde_json::Value::Array(a) => a.iter()
                    .filter_map(parse_margin_value).collect(),
                serde_json::Value::String(text) => text.split_whitespace()
                    .filter_map(|t| parse_margin_value(
                        &serde_json::Value::String(t.to_string())))
                    .collect(),
                other => parse_margin_value(other).into_iter().collect(),
            };
            let quad = match toks.len() {
                1 => Some([toks[0]; 4]),
                2 => Some([toks[0], toks[1], toks[0], toks[1]]),
                3 => Some([toks[0], toks[1], toks[2], toks[1]]),
                4 => Some([toks[0], toks[1], toks[2], toks[3]]),
                _ => None,
            };
            if let Some(q) = quad {
                s.margin_t = q[0]; s.margin_r = q[1];
                s.margin_b = q[2]; s.margin_l = q[3];
            }
        }
        for (aliases, field) in [
            (&["margin_top", "marginTop", "mt"][..], 0),
            (&["margin_right", "marginRight", "mr"][..], 1),
            (&["margin_bottom", "marginBottom", "mb"][..], 2),
            (&["margin_left", "marginLeft", "ml"][..], 3),
        ] {
            if let Some(x) = sty_val(v, aliases).and_then(parse_margin_value) {
                match field { 0 => s.margin_t = x, 1 => s.margin_r = x,
                              2 => s.margin_b = x, _ => s.margin_l = x }
            }
        }
        s.pin_bottom = sty_val(v, &["pin_bottom", "pinBottom", "mt_auto"])
            .and_then(|x| x.as_bool()).unwrap_or(false)
            || sty_val(v, &["pin"]).and_then(|x| x.as_str())
                .map(|p| p.eq_ignore_ascii_case("bottom"))
                .unwrap_or(false);
        s.gap = sty_val(v, &["gap", "row_gap", "rowGap", "column_gap", "columnGap"])
            .and_then(parse_f32_value);
        s.width = sty_val(v, &["width", "w"]).and_then(parse_len_value);
        s.height = sty_val(v, &["height", "h"]).and_then(parse_len_value);
        s.min_w = sty_val(v, &["min_width", "minWidth"]).and_then(parse_len_value);
        s.max_w = sty_val(v, &["max_width", "maxWidth"]).and_then(parse_len_value);
        s.min_h = sty_val(v, &["min_height", "minHeight"]).and_then(parse_len_value);
        s.max_h = sty_val(v, &["max_height", "maxHeight"]).and_then(parse_len_value);
        s.wrap = sty_val(v, &["wrap", "flex_wrap", "flexWrap"])
            .and_then(|x| x.as_str())
            .map(|t| { let t = t.trim().to_ascii_lowercase();
                       t == "wrap" || t == "wrap-reverse" }).unwrap_or(false)
            || sty_val(v, &["wrap"]).and_then(|x| x.as_bool()).unwrap_or(false);
        // CSS `flex` shorthand: "1", "1 1 100%", "0 0 auto", "none", "auto".
        if let Some(x) = sty_val(v, &["flex"]) {
            if let Some(n) = x.as_f64() {
                s.grow = n as f32;
                if s.grow > 0.0 { s.basis = Some(Len::Px(0.0)); }
            } else if let Some(text) = x.as_str() {
                let toks: Vec<&str> = text.split_whitespace().collect();
                match toks.as_slice() {
                    ["none"] => { s.grow = 0.0; s.shrink = 0.0; }
                    ["auto"] => { s.grow = 1.0; s.shrink = 1.0; }
                    _ => {
                        if let Some(g) = toks.first().and_then(|t| t.parse::<f32>().ok()) {
                            s.grow = g;
                            if s.grow > 0.0 && toks.len() == 1 {
                                s.basis = Some(Len::Px(0.0));
                            }
                        }
                        if let Some(sh) = toks.get(1).and_then(|t| t.parse::<f32>().ok()) {
                            s.shrink = sh;
                        }
                        if let Some(b) = toks.get(2) {
                            let b = b.trim();
                            if b != "auto" && b != "content" {
                                s.basis = parse_len_value(&serde_json::Value::String(b.to_string()));
                            }
                        }
                    }
                }
            }
        }
        if let Some(x) = sty_val(v, &["grow", "flex_grow", "flexGrow"]) {
            s.grow = x.as_f64().map(|n| n as f32)
                .or_else(|| x.as_str().and_then(|t| t.split_whitespace().next()
                    .and_then(|p| p.parse::<f32>().ok())))
                .unwrap_or(0.0);
        }
        if let Some(x) = sty_val(v, &["flex_shrink", "flexShrink", "shrink"]) {
            s.shrink = x.as_f64().map(|n| n as f32)
                .or_else(|| x.as_str().and_then(|t| t.trim().parse::<f32>().ok()))
                .unwrap_or(1.0);
        }
        if let Some(b) = sty_val(v, &["flex_basis", "flexBasis", "basis"])
            .and_then(parse_len_value) {
            s.basis = Some(b);
        }
        s.columns = sty_val(v, &["columns", "cols"]).and_then(|x| {
            x.as_u64().map(|n| n as usize)
                .or_else(|| x.as_str().and_then(|t| t.parse().ok()))
        });
        s.rows = sty_val(v, &["rows"]).and_then(|x| {
            x.as_u64().map(|n| n as usize)
                .or_else(|| x.as_str().and_then(|t| t.parse().ok()))
        });
        let bg_keys = sty_val(v, &["bg", "background", "background_color", "backgroundColor"])
            .and_then(|x| x.as_str());
        s.bg_from_fill = bg_keys.is_none();
        let bg_raw = bg_keys.or_else(|| sty_val(v, &["fill"])
            .and_then(|x| x.as_str()));
        s.bg = bg_raw.and_then(parse_css_color_loose);
        s.bg_gradient = bg_raw.and_then(parse_gradient);
        s.radius = sty_val(v, &["radius", "border_radius", "borderRadius"])
            .and_then(parse_f32_value);
        s.color = sty_val(v, &["color", "foreground", "text_color", "textColor"])
            .and_then(|x| x.as_str()).and_then(parse_css_color);
        s.font_size = sty_val(v, &["font_size", "fontSize", "size"])
            .and_then(parse_f32_value);
        s.bold = sty_val(v, &["bold", "strong"])
            .and_then(|x| x.as_bool()).unwrap_or(false)
            || sty_val(v, &["weight", "font_weight", "fontWeight"])
                .and_then(parse_f32_value).map(|w| w >= 600.0).unwrap_or(false);
        s.mono = sty_val(v, &["mono"]).and_then(|x| x.as_bool())
            .or_else(|| sty_val(v, &["font_family", "fontFamily", "font"])
                .and_then(|x| x.as_str())
                .map(|f| { let f = f.to_ascii_lowercase();
                           f.contains("mono") || f.contains("consol") || f.contains("cascadia") }));
        let parse_align = |a: &str| match a.to_ascii_lowercase().as_str() {
            "center" => Some(Align::Center),
            "end" | "flex-end" | "right" => Some(Align::End),
            "stretch" => Some(Align::Stretch),
            _ => Some(Align::Start),
        };
        s.align = sty_val(v, &["align", "align_items", "alignItems"])
            .and_then(|x| x.as_str()).and_then(parse_align);
        s.align_self = sty_val(v, &["align_self", "alignSelf"])
            .and_then(|x| x.as_str()).and_then(parse_align);
        s.text_align = sty_val(v, &["text_align", "textAlign"])
            .and_then(|x| x.as_str()).and_then(parse_align);
        s.justify = sty_val(v, &["justify", "justify_content", "justifyContent"])
            .and_then(|x| x.as_str())
            .and_then(|a| match a.to_ascii_lowercase().as_str() {
                "center" => Some(Justify::Center),
                "end" | "flex-end" | "right" => Some(Justify::End),
                "space-between" | "space_between" | "spaceBetween" => Some(Justify::SpaceBetween),
                "space-around" | "space_around" | "spaceAround" => Some(Justify::SpaceAround),
                "space-evenly" | "space_evenly" | "spaceEvenly" => Some(Justify::SpaceEvenly),
                _ => Some(Justify::Start),
            });
        s.direction = sty_val(v, &["direction", "flex_direction", "flexDirection",
                                   "flow"])
            .and_then(|x| x.as_str())
            .map(|d| d.to_ascii_lowercase().contains("row"));
        s.display = sty_val(v, &["display"]).and_then(|x| x.as_str())
            .map(|d| d.to_ascii_lowercase());
        s.absolute = sty_val(v, &["position", "absolute"])
            .map(|x| x.as_str().map(|p| p.eq_ignore_ascii_case("absolute"))
                .unwrap_or_else(|| x.as_bool().unwrap_or(false)))
            .unwrap_or(false);
        s.left = sty_val(v, &["left", "x"]).and_then(parse_len_value);
        s.top = sty_val(v, &["top", "y"]).and_then(parse_len_value);
        s.right = sty_val(v, &["right"]).and_then(parse_len_value);
        s.bottom = sty_val(v, &["bottom"]).and_then(parse_len_value);
        s.tile_height = sty_val(v, &["tile_height", "tileHeight", "item_height"])
            .and_then(parse_f32_value);
        s.line_height = sty_val(v, &["line_height", "lineHeight"])
            .and_then(parse_f32_value);
        s.ellipsis = sty_val(v, &["ellipsis"])
            .and_then(|x| x.as_bool()).unwrap_or(false);
        s.icon_size = sty_val(v, &["icon_size", "iconSize"])
            .and_then(parse_f32_value);
        s.opacity = sty_val(v, &["opacity"]).and_then(parse_f32_value)
            .map(|o| o.clamp(0.0, 1.0)).unwrap_or(1.0);
        s.disabled_opacity = sty_val(v, &["disabled_opacity",
            "disabledOpacity"]).and_then(parse_f32_value)
            .map(|o| o.clamp(0.0, 1.0));
        s.focus_border = sty_val(v, &["focus_border", "focusBorder"])
            .and_then(|x| x.as_str()).and_then(parse_css_color_loose);
        s.focus_border_w = sty_val(v, &["focus_border_width",
            "focusBorderWidth"]).and_then(parse_f32_value);
        s.focus_glow = sty_val(v, &["focus_glow", "focusGlow"])
            .and_then(|x| x.as_str()).and_then(parse_css_color_loose);
        s.focus_glow_blur = sty_val(v, &["focus_glow_blur",
            "focusGlowBlur"]).and_then(parse_f32_value)
            .unwrap_or(0.0).clamp(0.0, 24.0);
        s.focus_glow_spread = sty_val(v, &["focus_glow_spread",
            "focusGlowSpread"]).and_then(parse_f32_value)
            .unwrap_or(0.0).clamp(0.0, 12.0);
        if let Some(b) = sty_val(v, &["border", "border_color", "borderColor"]) {
            let txt = b.as_str().unwrap_or("");
            let low = txt.to_ascii_lowercase();
            if low.trim() == "none" || low.trim() == "0" {
                // CSS border:none means no box at all; without this the
                // leaf defaults invent a cyan frame (result-card x).
                s.border = Some(egui::Color32::TRANSPARENT);
                s.border_w = Some(0.0);
            } else {
                if low.contains("dashed") || low.contains("dotted") {
                    s.border_dashed = true;
                }
                if let Some(c) = parse_css_color_loose(txt) { s.border = Some(c); }
                if let Some(w) = txt.split_whitespace().next()
                    .and_then(|t| t.trim_end_matches("px").parse::<f32>().ok()) {
                    if s.border_w.is_none() { s.border_w = Some(w); }
                }
            }
        }
        if let Some(bs) = sty_val(v, &["border_style", "borderStyle"])
            .and_then(|x| x.as_str()) {
            let low = bs.to_ascii_lowercase();
            if low == "none" {
                s.border = Some(egui::Color32::TRANSPARENT);
                s.border_w = Some(0.0);
            } else if low == "dashed" || low == "dotted" {
                s.border_dashed = true;
            }
        }
        if let Some(w) = sty_val(v, &["border_width", "borderWidth"]).and_then(parse_f32_value) {
            s.border_w = Some(w);
        }
        for (i, key) in ["border_top", "border_right", "border_bottom",
                         "border_left"].iter().enumerate() {
            if let Some(txt) = sty_val(v, &[key]).and_then(|x| x.as_str()) {
                let low = txt.to_ascii_lowercase();
                if low.trim() != "none" && low.trim() != "0" {
                    if let Some(c) = parse_css_color_loose(txt) {
                        let w = txt.split_whitespace().next()
                            .and_then(|t| t.trim_end_matches("px")
                                .parse::<f32>().ok()).unwrap_or(1.0);
                        s.border_sides[i] = Some((c, w));
                    }
                }
            }
        }
        s
    }

    fn paint_box(&self, p: &egui::Painter, rect: egui::Rect, kind: &str) {
        let panel = matches!(kind, "section" | "card");
        let bg = self.bg.unwrap_or(if panel { BG_SECONDARY } else { egui::Color32::TRANSPARENT });
        let radius = self.radius.unwrap_or(if panel { 4.0 } else { 0.0 });
        // A bar's `fill` is its progress colour: painting it as the
        // box background left a green fringe around the track the
        // leaf painter draws over it (dictado level meter).
        let fill_is_progress = self.bg_from_fill
            && matches!(kind, "bar" | "gauge" | "bars" | "bar_list");
        if fill_is_progress {
        } else if let Some(grad) = &self.bg_gradient {
            paint_gradient(p, rect, radius, grad);
        } else if bg.a() > 0 {
            p.rect_filled(rect, radius, bg);
        }
        let has_sides = self.border_sides.iter().any(|x| x.is_some());
        let border = self.border.unwrap_or(
            if panel && !has_sides { BORDER_COLOR }
            else { egui::Color32::TRANSPARENT });
        let bw = self.border_w.unwrap_or(
            if panel && !has_sides { 1.0 } else { 0.0 });
        if bw > 0.0 && border.a() > 0 {
            if self.border_dashed {
                paint_dashed_rect(p, rect, bw, radius, border);
            } else {
                p.rect_stroke(rect, radius, egui::Stroke::new(bw, border),
                              egui::StrokeKind::Inside);
            }
        }
        // Single-side borders paint only their edge (divider line).
        for (i, side) in self.border_sides.iter().enumerate() {
            if let Some((c, w)) = side {
                if *w <= 0.0 || c.a() == 0 { continue; }
                let stroke = egui::Stroke::new(*w, *c);
                let (a, b) = match i {
                    0 => (egui::pos2(rect.min.x, rect.min.y + w / 2.0),
                          egui::pos2(rect.max.x, rect.min.y + w / 2.0)),
                    1 => (egui::pos2(rect.max.x - w / 2.0, rect.min.y),
                          egui::pos2(rect.max.x - w / 2.0, rect.max.y)),
                    2 => (egui::pos2(rect.min.x, rect.max.y - w / 2.0),
                          egui::pos2(rect.max.x, rect.max.y - w / 2.0)),
                    _ => (egui::pos2(rect.min.x + w / 2.0, rect.min.y),
                          egui::pos2(rect.min.x + w / 2.0, rect.max.y)),
                };
                p.line_segment([a, b], stroke);
            }
        }
    }
}

#[derive(Clone, Copy)]
struct LineSeg {
    a: (f32, f32),
    b: (f32, f32),
    color: egui::Color32,
    width: f32,
}

/// Split an SVG path into commands and numbers.
fn path_tokens(d: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut cur = String::new();
    for ch in d.chars() {
        if ch.is_ascii_alphabetic() && ch != 'e' && ch != 'E' {
            if !cur.is_empty() {
                out.push(std::mem::take(&mut cur));
            }
            out.push(ch.to_string());
        } else if ch == ',' || ch.is_whitespace() {
            if !cur.is_empty() {
                out.push(std::mem::take(&mut cur));
            }
        } else if ch == '-' || ch == '+' {
            if !cur.is_empty() && !cur.ends_with('e') && !cur.ends_with('E') {
                out.push(std::mem::take(&mut cur));
            }
            cur.push(ch);
        } else {
            cur.push(ch);
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

fn next_num(tokens: &[String], i: &mut usize) -> Option<f32> {
    while *i < tokens.len() {
        if let Ok(value) = tokens[*i].parse::<f32>() {
            *i += 1;
            return Some(value);
        }
        *i += 1;
    }
    None
}

fn quad_point(p0: (f32, f32), p1: (f32, f32), p2: (f32, f32), t: f32) -> (f32, f32) {
    let u = 1.0 - t;
    (u * u * p0.0 + 2.0 * u * t * p1.0 + t * t * p2.0,
     u * u * p0.1 + 2.0 * u * t * p1.1 + t * t * p2.1)
}

fn cubic_point(p0: (f32, f32), p1: (f32, f32), p2: (f32, f32), p3: (f32, f32),
               t: f32) -> (f32, f32) {
    let u = 1.0 - t;
    (u * u * u * p0.0 + 3.0 * u * u * t * p1.0 + 3.0 * u * t * t * p2.0 + t * t * t * p3.0,
     u * u * u * p0.1 + 3.0 * u * u * t * p1.1 + 3.0 * u * t * t * p2.1 + t * t * t * p3.1)
}

/// Straight segments approximating an SVG path (absolute/relative M L H V C Q
/// S T Z); curves are sampled. Unknown commands are skipped.
fn svg_path_segments(d: &str) -> Vec<((f32, f32), (f32, f32))> {
    let tokens = path_tokens(d);
    let mut segments = Vec::new();
    let mut i = 0usize;
    let mut cmd = 'M';
    let mut cur = (0.0f32, 0.0f32);
    let mut start = (0.0f32, 0.0f32);
    let mut last_cmd = 'M';
    while i < tokens.len() {
        if let Some(first) = tokens[i].chars().next() {
            if first.is_ascii_alphabetic() && first != 'e' && first != 'E' {
                cmd = first;
                last_cmd = cmd;
                i += 1;
                if cmd == 'Z' || cmd == 'z' {
                    if cur != start {
                        segments.push((cur, start));
                    }
                    cur = start;
                    continue;
                }
            }
        }
        let rel = cmd.is_ascii_lowercase();
        let upper = cmd.to_ascii_uppercase();
        let before = i;
        match upper {
            'M' | 'L' => {
                let (Some(x), Some(y)) = (next_num(&tokens, &mut i), next_num(&tokens, &mut i))
                    else { break };
                let p = if rel { (cur.0 + x, cur.1 + y) } else { (x, y) };
                if upper == 'L' {
                    segments.push((cur, p));
                } else {
                    start = p;
                }
                cur = p;
            }
            'H' => {
                let Some(x) = next_num(&tokens, &mut i) else { break };
                let p = (if rel { cur.0 + x } else { x }, cur.1);
                segments.push((cur, p));
                cur = p;
            }
            'V' => {
                let Some(y) = next_num(&tokens, &mut i) else { break };
                let p = (cur.0, if rel { cur.1 + y } else { y });
                segments.push((cur, p));
                cur = p;
            }
            'C' => {
                let (Some(x1), Some(y1), Some(x2), Some(y2), Some(x), Some(y)) = (
                    next_num(&tokens, &mut i), next_num(&tokens, &mut i),
                    next_num(&tokens, &mut i), next_num(&tokens, &mut i),
                    next_num(&tokens, &mut i), next_num(&tokens, &mut i)) else { break };
                let (dx, dy) = if rel { cur } else { (0.0, 0.0) };
                let p1 = (x1 + dx, y1 + dy);
                let p2 = (x2 + dx, y2 + dy);
                let p3 = (x + dx, y + dy);
                let mut prev = cur;
                for step in 1..=8 {
                    let p = cubic_point(cur, p1, p2, p3, step as f32 / 8.0);
                    segments.push((prev, p));
                    prev = p;
                }
                cur = p3;
            }
            'Q' => {
                let (Some(x1), Some(y1), Some(x), Some(y)) = (
                    next_num(&tokens, &mut i), next_num(&tokens, &mut i),
                    next_num(&tokens, &mut i), next_num(&tokens, &mut i)) else { break };
                let (dx, dy) = if rel { cur } else { (0.0, 0.0) };
                let p1 = (x1 + dx, y1 + dy);
                let p2 = (x + dx, y + dy);
                let mut prev = cur;
                for step in 1..=8 {
                    let p = quad_point(cur, p1, p2, step as f32 / 8.0);
                    segments.push((prev, p));
                    prev = p;
                }
                cur = p2;
            }
            'S' | 'T' => {
                let count = if upper == 'S' { 4 } else { 2 };
                let mut vals = [0.0f32; 4];
                let mut ok = true;
                for slot in vals.iter_mut().take(count) {
                    match next_num(&tokens, &mut i) {
                        Some(v) => *slot = v,
                        None => { ok = false; break; }
                    }
                }
                if !ok { break; }
                let p = if rel { (cur.0 + vals[count - 2], cur.1 + vals[count - 1]) }
                        else { (vals[count - 2], vals[count - 1]) };
                segments.push((cur, p));
                cur = p;
            }
            _ => {}
        }
        if i == before {
            i += 1;
        }
        let _ = last_cmd;
    }
    segments
}

fn number_field(item: &serde_json::Value, key: &str) -> Option<f32> {
    item.get(key).and_then(scalar_f32)
}

fn node_position(node: &serde_json::Value, style: &serde_json::Value) -> Option<(f32, f32)> {
    let x_path = sty_val(style, &["node_x", "nodeX"]).and_then(|x| x.as_str());
    let y_path = sty_val(style, &["node_y", "nodeY"]).and_then(|x| x.as_str());
    if let (Some(xp), Some(yp)) = (x_path, y_path) {
        let x = resolve_path(node, xp).and_then(scalar_f32);
        let y = resolve_path(node, yp).and_then(scalar_f32);
        if let (Some(x), Some(y)) = (x, y) {
            return Some((x, y));
        }
    }
    if let (Some(x), Some(y)) = (number_field(node, "x"), number_field(node, "y")) {
        return Some((x, y));
    }
    for key in ["at", "pos", "position"] {
        if let Some(pair) = node.get(key).and_then(|p| p.as_array()) {
            let x = pair.first().and_then(scalar_f32);
            let y = pair.get(1).and_then(scalar_f32);
            if let (Some(x), Some(y)) = (x, y) {
                return Some((x, y));
            }
        }
    }
    None
}

fn graph_pair(value: &serde_json::Value)
                -> Option<(&serde_json::Value, &serde_json::Value)> {
    let obj = value.as_object()?;
    let nodes = obj.get("nodes")?;
    let links = obj.get("links").or_else(|| obj.get("edges"))?;
    if nodes.is_object() || nodes.is_array() {
        Some((nodes, links))
    } else {
        None
    }
}

/// First object (up to depth 4) carrying both a nodes and a links/edges map.
/// A graph selected by state keys or flagged active/selected wins.
fn find_graph<'a>(value: &'a serde_json::Value, depth: usize,
                  npc: Option<&str>, conv: Option<&str>)
                  -> Option<(&'a serde_json::Value, &'a serde_json::Value)> {
    if depth > 4 {
        return None;
    }
    if depth == 0 {
        if let Some(obj) = value.as_object() {
            if let Some(graphs) = obj.get("graphs") {
                let npc = npc.or_else(|| ["npc", "active_npc", "current_npc"].iter()
                    .find_map(|k| obj.get(*k).and_then(|x| x.as_str())));
                let conv = conv.or_else(|| ["conv", "conversation", "active_conv", "current_conv"]
                    .iter().find_map(|k| obj.get(*k).and_then(|x| x.as_str())));
                if let (Some(npc), Some(conv)) = (npc, conv) {
                    if let Some(graph) = graphs.get(npc).and_then(|n| n.get(conv)) {
                        if let Some(pair) = graph_pair(graph) {
                            return Some(pair);
                        }
                    }
                }
            }
        }
    }
    if let Some(obj) = value.as_object() {
        let flagged = ["active", "selected", "current"].iter()
            .any(|k| obj.get(*k).and_then(|x| x.as_bool()) == Some(true));
        if flagged {
            if let Some(pair) = graph_pair(value) {
                return Some(pair);
            }
        }
        if let Some(pair) = graph_pair(value) {
            return Some(pair);
        }
        for child in obj.values() {
            if let Some(found) = find_graph(child, depth + 1, npc, conv) {
                return Some(found);
            }
        }
    }
    None
}

fn graph_line_segments(value: &serde_json::Value, style: &serde_json::Value,
                       color: egui::Color32, width: f32,
                       npc: Option<&str>, conv: Option<&str>) -> Vec<LineSeg> {
    let Some((nodes, links)) = find_graph(value, 0, npc, conv) else { return Vec::new() };
    let Some(link_arr) = links.as_array() else { return Vec::new() };
    let from_key = sty_val(style, &["link_from", "from_key", "source_key"])
        .and_then(|x| x.as_str()).unwrap_or("from");
    let to_key = sty_val(style, &["link_to", "to_key", "target_key"])
        .and_then(|x| x.as_str()).unwrap_or("to");
    let lookup = |id: &str| -> Option<&serde_json::Value> {
        match nodes {
            serde_json::Value::Object(map) => map.get(id),
            serde_json::Value::Array(arr) => arr.iter().find(|node| {
                node.get("id").map(scalar_text).as_deref() == Some(id)
            }),
            _ => None,
        }
    };
    let mut out = Vec::new();
    for link in link_arr {
        let from = link.get(from_key).map(scalar_text).unwrap_or_default();
        let to = link.get(to_key).map(scalar_text).unwrap_or_default();
        let (Some(a), Some(b)) = (
            lookup(&from).and_then(|n| node_position(n, style)),
            lookup(&to).and_then(|n| node_position(n, style))) else { continue };
        let link_color = link.get("color").or_else(|| link.get("stroke"))
            .and_then(|x| x.as_str()).and_then(parse_css_color_loose)
            .unwrap_or(color);
        let link_width = link.get("width").and_then(parse_f32_value).unwrap_or(width);
        out.push(LineSeg { a, b, color: link_color, width: link_width });
        if out.len() >= 500 {
            break;
        }
    }
    out
}

fn merge_style_when(style: &serde_json::Value,
                    inputs: &HashMap<String, String>,
                    ext_id: &str,
                    item: Option<&serde_json::Value>,
                    data_values: &HashMap<String, serde_json::Value>,
                    slots: &HashMap<String, serde_json::Value>)
                    -> serde_json::Value {
    let Some(map) = sty_val(style, &["style_when", "styleWhen"])
        .and_then(|x| x.as_object()) else { return style.clone() };
    let mut merged = style.clone();
    if let Some(out) = merged.as_object_mut() {
        out.remove("style_when");
        out.remove("styleWhen");
    }
    for (cond, values) in map {
        let current = if let Some(key) = cond.strip_prefix("$state:") {
            serde_json::json!(inputs.get(&format!("{ext_id}/state/{key}"))
                .cloned().unwrap_or_default())
        } else if let Some(path) = cond.strip_prefix("$item:") {
            item.map(|v| condition_data_value(v, path))
                .unwrap_or(serde_json::Value::Null)
        } else if cond.starts_with("$data:") {
            data_values.get(cond).cloned().unwrap_or(serde_json::Value::Null)
        } else if let Some(path) = cond.strip_prefix("$slot:") {
            let (slot, rest) = path.split_once('.').unwrap_or((path, ""));
            slots.get(&format!("{ext_id}/{slot}"))
                .map(|value| condition_data_value(value, rest))
                .unwrap_or(serde_json::Value::Null)
        } else {
            continue;
        };
        let Some(vals) = values.as_object() else { continue };
        let key = match &current {
            serde_json::Value::String(text) => text.clone(),
            other => scalar_text(other),
        };
        // Emptiness gates (`:not(:disabled)` paint while the
        // disabled_when list is non-empty) have no scalar key.
        let empty_key = if json_empty(&current) { "$empty" }
            else { "$not_empty" };
        if let Some(overrides) = vals.get(&key)
            .or_else(|| vals.get(empty_key))
            .or_else(|| vals.get("*"))
                .and_then(|v| v.as_object()) {
            if let Some(out) = merged.as_object_mut() {
                for (prop, value) in overrides {
                    out.insert(prop.clone(), value.clone());
                }
            }
        }
    }
    merged
}

fn resolve_color_when(style: &serde_json::Value,
                      inputs: &HashMap<String, String>,
                      ext_id: &str, fallback: egui::Color32) -> egui::Color32 {
    let Some(map) = sty_val(style, &["color_when", "colorWhen"])
        .and_then(|x| x.as_object()) else { return fallback };
    let mut out = fallback;
    for (cond, values) in map {
        let Some(key) = cond.strip_prefix("$state:") else { continue };
        let cur = inputs.get(&format!("{ext_id}/state/{key}"))
            .cloned().unwrap_or_default();
        let Some(vals) = values.as_object() else { continue };
        if let Some(color) = vals.get(&cur).or_else(|| vals.get("*"))
                .and_then(|v| v.as_str()).and_then(parse_css_color) {
            out = color;
        }
    }
    out
}

fn condition_data_value(value: &serde_json::Value, path: &str) -> serde_json::Value {
    if path.is_empty() {
        value.clone()
    } else {
        resolve_path(value, path).cloned().unwrap_or(serde_json::Value::Null)
    }
}

fn cell_color(colors: Option<&serde_json::Value>, template: &str,
              key: &str, index: usize, fallback: egui::Color32) -> egui::Color32 {
    let Some(value) = colors else { return fallback };
    let root = value.get("value").unwrap_or(value);
    let active = root.get("active").map(scalar_text).unwrap_or_default();
    let path = template
        .replace("{key}", key)
        .replace("{index}", &index.to_string())
        .replace("{active}", &active);
    let raw = if path.is_empty() {
        root.clone()
    } else {
        resolve_path(root, &path).cloned().unwrap_or(serde_json::Value::Null)
    };
    cell_color_debug(&path, root, &raw);
    raw.as_str().and_then(parse_css_color_loose).unwrap_or(fallback)
}

fn cell_label(labels: Option<&serde_json::Value>, template: &str,
              key: &str, index: usize) -> String {
    let Some(value) = labels else { return String::new() };
    let root = value.get("value").unwrap_or(value);
    let active = root.get("active").map(scalar_text).unwrap_or_default();
    let path = template.replace("{key}", key)
        .replace("{index}", &index.to_string()).replace("{active}", &active);
    if path.is_empty() { return String::new() }
    resolve_path(root, &path).map(scalar_text).unwrap_or_default()
}

fn cell_color_debug(path: &str, root: &serde_json::Value, raw: &serde_json::Value) {
    if std::env::var("CF_DEBUG_CELLS").is_ok() {
        eprintln!("cell_color path={path:?} active={:?} raw={raw:?}",
                  root.get("active"));
    }
}

fn line_segments(value: &serde_json::Value, style: &serde_json::Value,
                 npc: Option<&str>, conv: Option<&str>) -> Vec<LineSeg> {
    let default_color = sty_val(style, &["color", "stroke"]).and_then(|x| x.as_str())
        .and_then(parse_css_color_loose).unwrap_or(ACCENT_CYAN);
    let default_width = sty_val(style, &["line_width", "stroke_width", "width"])
        .and_then(parse_f32_value).unwrap_or(1.5);
    let graph = graph_line_segments(value, style, default_color, default_width, npc, conv);
    if !graph.is_empty() {
        return graph;
    }
    let empty: Vec<serde_json::Value> = Vec::new();
    let array: &Vec<serde_json::Value> = if let Some(a) = value.as_array() {
        a
    } else if let Some(obj) = value.as_object() {
        let wanted = sty_val(style, &["data_key", "items_key"])
            .and_then(|x| x.as_str()).unwrap_or("");
        let mut found: Option<&Vec<serde_json::Value>> = None;
        for key in [wanted, "segments", "lines", "edges", "links", "paths"] {
            if key.is_empty() { continue; }
            if let Some(serde_json::Value::Array(a)) = obj.get(key) {
                found = Some(a);
                break;
            }
        }
        found.unwrap_or(&empty)
    } else {
        return Vec::new();
    };
    let mut out: Vec<LineSeg> = Vec::new();
    for item in array {
        let color = item.get("color").or_else(|| item.get("stroke"))
            .and_then(|x| x.as_str()).and_then(parse_css_color_loose)
            .unwrap_or(default_color);
        let width = item.get("width").or_else(|| item.get("stroke_width"))
            .and_then(parse_f32_value).unwrap_or(default_width);
        if let (Some(x1), Some(y1), Some(x2), Some(y2)) = (
                number_field(item, "x1"), number_field(item, "y1"),
                number_field(item, "x2"), number_field(item, "y2")) {
            out.push(LineSeg { a: (x1, y1), b: (x2, y2), color, width });
        } else if let Some(d) = item.get("d").or_else(|| item.get("path"))
                .and_then(|x| x.as_str()) {
            for (a, b) in svg_path_segments(d) {
                out.push(LineSeg { a, b, color, width });
            }
        } else if let Some(points) = item.get("points").and_then(|x| x.as_array()) {
            let pts: Vec<(f32, f32)> = points.iter().filter_map(|p| {
                if let Some(pair) = p.as_array() {
                    Some((scalar_f32(&pair.first().cloned().unwrap_or_default()).unwrap_or(0.0),
                          scalar_f32(&pair.get(1).cloned().unwrap_or_default()).unwrap_or(0.0)))
                } else {
                    None
                }
            }).collect();
            for pair in pts.windows(2) {
                out.push(LineSeg { a: pair[0], b: pair[1], color, width });
            }
        }
        if out.len() >= 500 {
            break;
        }
    }
    out
}

fn is_layout_kind(kind: &str) -> bool {
    matches!(kind, "column" | "stack" | "scroll" | "row" | "grid" |
                   "section" | "card" | "tabs" | "div" | "box" |
                   "container" | "center" | "centered" | "details" |
                   "collapsible" | "repeat")
}

/// Effective container layout for a widget: `div`/`box`/`container`
/// choose row/grid/column from `direction`/`display`/`columns`; `center`
/// stacks children centered on both axes.
fn effective_layout_kind(w: &WidgetDef) -> &'static str {
    match w.kind.as_str() {
        "div" | "box" | "container" => {
            let st = BoxStyle::parse(&w.style);
            if st.display.as_deref() == Some("grid") || st.columns.is_some() {
                "grid"
            } else if st.display.as_deref() == Some("row") || st.direction == Some(true) {
                "row"
            } else {
                "column"
            }
        }
        "stack" | "scroll" => "column",
        "center" | "centered" => "center",
        "details" | "collapsible" => "details",
        "column" => "column",
        "row" => "row",
        "grid" => "grid",
        "section" => "section",
        "card" => "card",
        "tabs" => "tabs",
        "repeat" => "repeat",
        _ => if w.children.is_empty() { "leaf" } else { "column" },
    }
}

/// Suffix ids and `$state:` keys inside one repeated item so every item
/// gets its own UI state (details open, tabs, toggles, inputs).
fn scope_item_ids(w: &mut WidgetDef, suffix: &str) {
    if !w.id.is_empty() {
        w.id = format!("{}@{}", w.id, suffix);
    }
    scope_json(&mut w.style, suffix);
    if !w.state_key.is_empty() {
        w.state_key = format!("{}@{}", w.state_key, suffix);
    }
    if !w.toggle_state.is_empty() {
        w.toggle_state = format!("{}@{}", w.toggle_state, suffix);
    }
    if !w.filter_input.is_empty() {
        w.filter_input = format!("{}@{}", w.filter_input, suffix);
    }
    for child in &mut w.children {
        scope_item_ids(child, suffix);
    }
}

fn scope_json(value: &mut serde_json::Value, suffix: &str) {
    match value {
        serde_json::Value::String(text) => {
            if text.starts_with("$state:") {
                *text = format!("{}@{}", text, suffix);
            }
        }
        serde_json::Value::Array(items) => {
            for item in items {
                scope_json(item, suffix);
            }
        }
        serde_json::Value::Object(map) => {
            let mut scoped = serde_json::Map::new();
            for (key, item) in std::mem::take(map).into_iter() {
                let key = if key.starts_with("$state:") {
                    format!("{}@{}", key, suffix)
                } else {
                    key
                };
                let mut item = item;
                scope_json(&mut item, suffix);
                scoped.insert(key, item);
            }
            *map = scoped;
        }
        _ => {}
    }
}

fn is_absolute(w: &WidgetDef) -> bool {
    BoxStyle::parse(&w.style).absolute
}

/// Array from a data-bound widget value: the value itself, an object
/// field named by `data_key`/`items_key`, or the first array field.
fn data_array(value: &serde_json::Value, data_key: &str,
              style: &serde_json::Value) -> Option<Vec<serde_json::Value>> {
    if let Some(arr) = value.as_array() {
        return Some(arr.clone());
    }
    let style_key = sty_val(style, &["data_key", "items_key", "key"])
        .and_then(|x| x.as_str()).unwrap_or("");
    let key = if !data_key.is_empty() { data_key } else { style_key };
    if !key.is_empty() {
        if let Some(rest) = key.strip_prefix("$active.") {
            if let Some(obj) = value.as_object() {
                let active = obj.get("active").and_then(|x| x.as_str())
                    .unwrap_or("");
                if let Some(profiles) = obj.get("profiles").and_then(|p| p.as_array()) {
                    let prof = profiles.iter()
                        .find(|p| p.get("id").and_then(|i| i.as_str()) == Some(active))
                        .or_else(|| profiles.first());
                    if let Some(arr) = prof.and_then(|p| resolve_path(p, rest))
                        .and_then(|x| x.as_array()) {
                        return Some(arr.clone());
                    }
                }
                // Profiles as a map (`{"Main": {...}}`, MSD config): pick the
                // active entry and keep the usual mapping-object conversion.
                if let Some(profiles) = obj.get("profiles").and_then(|p| p.as_object()) {
                    let prof = profiles.get(active)
                        .or_else(|| profiles.values().next());
                    if let Some(sub) = prof.and_then(|p| resolve_path(p, rest)) {
                        if let Some(arr) = sub.as_array() {
                            return Some(arr.clone());
                        }
                        if let Some(map) = sub.as_object() {
                            return Some(map.iter().map(|(k, v)| match v {
                                serde_json::Value::Object(m) => {
                                    let mut n = m.clone();
                                    n.entry("key".to_string())
                                        .or_insert_with(|| serde_json::json!(k));
                                    serde_json::Value::Object(n)
                                }
                                other => serde_json::json!({"key": k, "value": other}),
                            }).collect());
                        }
                    }
                }
            }
        }
        // JS reads `r.value.extensions`; the host already unwrapped
        // `value`, so retry without that leading segment.
        let resolved = resolve_path(value, key).or_else(|| {
            key.strip_prefix("value.")
                .and_then(|rest| resolve_path(value, rest))
        });
        if let Some(sub) = resolved {
            if let Some(arr) = sub.as_array() {
                return Some(arr.clone());
            }
            // Mapping objects (`tweaks`, `models`, `by_category`) become
            // rows: `[{key, ...fields}]` for object values, `{key, value}`
            // for scalars.
            if let Some(obj) = sub.as_object() {
                return Some(obj.iter().map(|(k, v)| match v {
                    serde_json::Value::Object(m) => {
                        let mut n = m.clone();
                        n.entry("key".to_string())
                            .or_insert_with(|| serde_json::json!(k));
                        serde_json::Value::Object(n)
                    }
                    other => serde_json::json!({ "key": k, "value": other }),
                }).collect());
            }
        }
    }
    if key.is_empty() {
        if let Some(obj) = value.as_object() {
            for v in obj.values() {
                if let Some(arr) = v.as_array() {
                    return Some(arr.clone());
                }
            }
        }
    }
    None
}

/// Resolve a dotted field path inside a JSON value (`snapshot.dpi.x`).
fn resolve_path<'a>(v: &'a serde_json::Value, path: &str) -> Option<&'a serde_json::Value> {
    let mut cur = v;
    for part in path.split('.').filter(|p| !p.is_empty()) {
        cur = match cur {
            serde_json::Value::Object(o) => o.get(part)?,
            serde_json::Value::Array(a) => {
                let idx: usize = part.parse().ok()?;
                a.get(idx)?
            }
            _ => return None,
        };
    }
    Some(cur)
}

fn scalar_f32(v: &serde_json::Value) -> Option<f32> {
    match v {
        serde_json::Value::Number(n) => n.as_f64().map(|x| x as f32),
        serde_json::Value::String(s) => s.trim().trim_end_matches('%').trim()
            .parse::<f32>().ok(),
        _ => None,
    }
}

/// Text of an action value after `value_path` + `format` template.
/// `{}` in format is replaced by the raw text; no template leaves it as-is.
fn leaf_value_text(w: &WidgetDef, v: &serde_json::Value) -> Option<String> {
    leaf_value_text_ctx(w, v, None)
}

/// Same, resolving `{widget-id}` path segments from sibling inputs
/// (`models.{dg-lang}.label` follows the language select).
fn leaf_value_text_ctx(
    w: &WidgetDef,
    v: &serde_json::Value,
    ctx: Option<(&HashMap<String, String>, &str)>,
) -> Option<String> {
    let resolve = |value: &serde_json::Value, path: &str| match ctx {
        Some((inputs, ext_id)) => {
            resolve_path_templated(value, path, inputs, ext_id).cloned()
        }
        None => resolve_path(value, path).cloned(),
    };
    // `a||b` is a JS fallback chain (`paste.reason || paste.method`),
    // not the `path|op` suffix: resolve the first non-empty arm.
    let (path_only, ops) = if w.value_path.contains("||") {
        (w.value_path.clone(), String::new())
    } else {
        match w.value_path.split_once('|') {
            Some((p, o)) => (p.trim().to_string(), o.to_string()),
            None => (w.value_path.clone(), String::new()),
        }
    };
    let mut base: serde_json::Value = if path_only.contains("||") {
        path_only.split("||")
            .filter_map(|p| resolve(v, p.trim()))
            .find(|x| !json_empty(x))
            .unwrap_or(serde_json::Value::Null)
    } else if let Some(rest) =
        path_only.strip_prefix("$response.") {
        resolve(v, rest)?
    } else if path_only == "$count" {
        match v {
            serde_json::Value::Array(a) => serde_json::json!(a.len()),
            serde_json::Value::Object(o) => serde_json::json!(o.len()),
            _ => return None,
        }
    } else if let Some(rest) = path_only.strip_suffix(".$count") {
        match resolve(v, rest).as_ref() {
            Some(serde_json::Value::Array(a)) => serde_json::json!(a.len()),
            Some(serde_json::Value::Object(o)) => serde_json::json!(o.len()),
            _ => return None,
        }
    } else if !path_only.is_empty() {
        resolve(v, &path_only)?
    } else {
        v.clone()
    };
    if !ops.is_empty() {
        // String ops first, independent of the numeric ones below.
        for op in ops.split(',') {
            match op.trim() {
                "basename" => {
                    if let Some(s) = base.as_str() {
                        base = serde_json::json!(
                            s.rsplit(['/', '\\']).next().unwrap_or(s));
                    }
                }
                // Unix seconds -> UTC date / date-time (no local tz data);
                // 0 or negative means "never".
                "date" | "datetime" => {
                    if let Some(secs) = scalar_f32(&base) {
                        if secs <= 0.0 {
                            base = serde_json::json!("nunca");
                        } else {
                            let (date, hhmm) = fmt_epoch_utc(secs as i64);
                            base = serde_json::json!(if op.trim() == "date" {
                                date
                            } else { format!("{date} {hhmm}") });
                        }
                    }
                }
                _ => {}
            }
        }
        if let Some(mut x) = scalar_f32(&base) {
            for op in ops.split(',') {
                let op = op.trim();
                if let Some(d) = op.strip_prefix("div:") {
                    if let Ok(n) = d.trim().parse::<f32>() { if n != 0.0 { x /= n; } }
                } else if let Some(m) = op.strip_prefix("mul:") {
                    if let Ok(n) = m.trim().parse::<f32>() { x *= n; }
                } else if let Some(r) = op.strip_prefix("round:") {
                    let decimals: i32 = r.trim().parse().unwrap_or(0);
                    let f = 10f32.powi(decimals);
                    x = (x * f).round() / f;
                }
            }
            base = serde_json::json!(x);
        }
    }
    let text = match &base {
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Number(n) => {
            if let Some(f) = n.as_f64() {
                if f.fract() == 0.0 { format!("{f:.0}") } else { n.to_string() }
            } else { n.to_string() }
        }
        serde_json::Value::Object(o) => {
            o.get("text").or_else(|| o.get("label"))
                .map(scalar_text)
                .unwrap_or_else(|| scalar_text(&base))
        }
        _ => scalar_text(&base),
    };
    let fmt = w.format.trim();
    let out = if fmt.is_empty() {
        text
    } else if fmt.contains('{') && fmt != "percent" && fmt != "bytes"
        && fmt != "duration" && fmt != "bool" && fmt != "json" {
        // `{}`/`{:bytes}` bind the value_path field; named
        // placeholders (`{downloads.count}`, `{downloads.bytes:bytes}`)
        // resolve against the whole action value, so one line can
        // carry several live fields like the web template.
        let mut out = fmt.to_string();
        // `{:plural:s}`: the JS plural suffix (`n !== 1 ? 's' : ''`).
        while let Some(open) = out.find("{:plural:") {
            let Some(close) = out[open..].find('}') else { break };
            let suffix = out[open + 9..open + close].to_string();
            let rendered = if scalar_f32(&base) == Some(1.0) {
                String::new()
            } else { suffix };
            out.replace_range(open..open + close + 1, &rendered);
        }
        for (token, rendered) in [
            ("{:bytes}", scalar_f32(&base).map(fmt_bytes)
                .unwrap_or_else(|| text.clone())),
            ("{:.1}", scalar_f32(&base)
                .map(|x| format!("{x:.1}"))
                .unwrap_or_else(|| text.clone())),
            ("{:duration}", scalar_f32(&base).map(fmt_duration)
                .unwrap_or_else(|| text.clone())),
            ("{:round}", scalar_f32(&base)
                .map(|x| format!("{:.0}", x.round()))
                .unwrap_or_else(|| text.clone())),
            ("{}", text.clone()),
        ] {
            out = out.replacen(token, &rendered, 1);
        }
        // Inner input tokens (`{models.{dg-lang}.label}`) resolve
        // from the widget inputs before named expansion.
        if let Some((inputs, ext_id)) = ctx {
            let mut resolved = String::new();
            let mut rest = out.as_str();
            while let Some(open) = rest.find('{') {
                let after = &rest[open + 1..];
                let Some(close) = after.find('}') else { break };
                let token = &after[..close];
                // Bare input id only: the outer placeholder
                // `{models.{dg-lang}.label}` also contains a hyphen,
                // resolving it as an input ate the whole path.
                if (token.contains('-') || token.starts_with('@'))
                    && token.chars().all(|c| c.is_alphanumeric()
                        || matches!(c, '-' | '_' | '@')) {
                    resolved.push_str(&rest[..open]);
                    let val = if let Some(f) = token.strip_prefix('@') {
                        v.get(f).map(scalar_text).unwrap_or_default()
                    } else {
                        inputs.get(&format!("{ext_id}/{token}"))
                            .cloned().unwrap_or_default()
                    };
                    resolved.push_str(&val);
                    rest = &after[close + 1..];
                } else {
                    resolved.push_str(&rest[..open + 1]);
                    rest = after;
                }
            }
            resolved.push_str(rest);
            out = resolved;
        }
        apply_item_template(&out, v)
    } else if fmt == "percent" {
        format!("{:.1}%", scalar_f32(&base).unwrap_or(0.0))
    } else if fmt == "bytes" {
        scalar_f32(&base).map(fmt_bytes).unwrap_or(text)
    } else if fmt == "duration" {
        scalar_f32(&base).map(fmt_duration).unwrap_or(text)
    } else if fmt == "bool" {
        if json_truthy(&base) { "On".into() } else { "Off".into() }
    } else if fmt == "json" {
        serde_json::to_string_pretty(&base).unwrap_or_default()
    } else {
        fmt.to_string()
    };
    Some(out)
}

fn json_truthy(v: &serde_json::Value) -> bool {
    match v {
        serde_json::Value::Null => false,
        serde_json::Value::Bool(b) => *b,
        serde_json::Value::Number(n) => n.as_f64().unwrap_or(0.0) != 0.0,
        serde_json::Value::String(s) => {
            !s.is_empty() && s != "false" && s != "0"
        }
        _ => true,
    }
}

/// Human byte size: 66839653 -> "63.7 MB" (web fmtBytes uses 1024 steps).
fn fmt_bytes(n: f32) -> String {
    let n = n.max(0.0);
    if n < 1024.0 { format!("{:.0} B", n) }
    else if n < 1048576.0 { format!("{:.1} KB", n / 1024.0) }
    else if n < 1073741824.0 { format!("{:.1} MB", n / 1048576.0) }
    else { format!("{:.2} GB", n / 1073741824.0) }
}

/// Seconds as compact duration: "15 s", "35 min", "6.1 h" (web fmt()).
fn fmt_duration(secs: f32) -> String {
    let s = secs.max(0.0);
    if s < 60.0 { format!("{:.0} s", s) }
    else if s < 3600.0 { format!("{:.0} min", s / 60.0) }
    else { format!("{:.1} h", s / 3600.0) }
}

/// Live-filter rows by a search field's text, like the web re-render
/// on `input`: case-insensitive substring over the item JSON (tiles
/// behaviour, shared by data_table and repeat).
fn filter_data_rows(rows: Vec<serde_json::Value>, query: &str)
                    -> Vec<serde_json::Value> {
    let q = query.trim().to_lowercase();
    if q.is_empty() { return rows; }
    rows.into_iter()
        .filter(|it| it.to_string().to_lowercase().contains(&q))
        .collect()
}

/// One data_table cell through its column `format`, recovered from the
/// web template: `{:.1}%` (toFixed), `{:bytes}` (formatBytes),
/// `{:bytes_rate}` (formatDisk: `-` at 0, else `12 KB/s`),
/// `{:duration}`, `{}` raw. A format without a placeholder is a
/// literal glyph (the kill column's `✕`).
fn format_table_cell(value: &serde_json::Value, format: &str) -> String {
    if format.is_empty() { return scalar_text(value); }
    let Some(open) = format.find('{') else { return format.to_string() };
    let Some(close) = format[open..].find('}').map(|i| open + i) else {
        return format.to_string();
    };
    let spec = format[open + 1..close].trim();
    let num = scalar_f32(value);
    let body = match spec {
        "" | "{}" => scalar_text(value),
        ":bytes" => num.map(fmt_bytes).unwrap_or_else(|| scalar_text(value)),
        ":bytes_rate" => match num {
            Some(n) if n > 0.0 => format!("{}/s", fmt_bytes(n)),
            _ => "-".to_string(),
        },
        ":duration" => num.map(fmt_duration)
            .unwrap_or_else(|| scalar_text(value)),
        _ if spec.starts_with(":.") => {
            let digits: usize = spec[2..].parse().unwrap_or(1);
            match num {
                Some(n) => format!("{:.*}", digits, n),
                None => scalar_text(value),
            }
        }
        _ => scalar_text(value),
    };
    format!("{}{}{}", &format[..open], body, &format[close + 1..])
}

/// Expand `{field}` templates in a button `data` payload: the repeat
/// item in scope wins, else the `data_from_action` value
/// (`{downloads.folder}` from the brief), else the raw string.
fn expand_data_templates(data: &serde_json::Value,
                         item: Option<&serde_json::Value>,
                         data_value: Option<&serde_json::Value>)
                         -> serde_json::Value {
    match data {
        serde_json::Value::Object(map) => serde_json::Value::Object(
            map.iter().map(|(k, v)| {
                (k.clone(), expand_data_templates(v, item, data_value))
            }).collect()),
        serde_json::Value::Array(items) => serde_json::Value::Array(
            items.iter()
                .map(|v| expand_data_templates(v, item, data_value))
                .collect()),
        serde_json::Value::String(text) if text.contains('{') => {
            if let Some(item) = item {
                let expanded = apply_item_value_template(text, item);
                if expanded != serde_json::Value::String(String::new()) {
                    return expanded;
                }
            }
            if let Some(value) = data_value {
                return apply_item_value_template(text, value);
            }
            serde_json::Value::String(text.clone())
        }
        other => other.clone(),
    }
}

/// "activity_history" -> "Activity History" for map-keyed tiles.
fn prettify_key(s: &str) -> String {
    let mut out = String::new();
    for (i, w) in s.split(['_', '-']).filter(|w| !w.is_empty()).enumerate() {
        if i > 0 { out.push(' '); }
        let mut cs = w.chars();
        if let Some(c) = cs.next() {
            out.extend(c.to_uppercase());
            out.push_str(cs.as_str());
        }
    }
    if out.is_empty() { s.to_string() } else { out }
}

fn decode_base64(s: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(s.len() * 3 / 4 + 3);
    let mut buf: u32 = 0;
    let mut bits = 0u32;
    for ch in s.bytes() {
        let v = match ch {
            b'A'..=b'Z' => (ch - b'A') as u32,
            b'a'..=b'z' => (ch - b'a' + 26) as u32,
            b'0'..=b'9' => (ch - b'0' + 52) as u32,
            b'+' => 62, b'/' => 63,
            b'=' | b'\r' | b'\n' | b' ' | b'\t' => continue,
            _ => return None,
        };
        buf = (buf << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buf >> bits) as u8);
            buf &= (1u32 << bits) - 1;
        }
    }
    Some(out)
}

fn decode_data_url(url: &str) -> Option<Vec<u8>> {
    let rest = url.strip_prefix("data:image/")?;
    let (meta, data) = rest.split_once(',')?;
    if !meta.contains("base64") { return None; }
    decode_base64(data)
}

/// Standard base64 (with padding) for file payloads (`{name, data_url}`).
fn encode_base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] =
        b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity((bytes.len() + 2) / 3 * 4);
    for chunk in bytes.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = ((b[0] as u32) << 16) | ((b[1] as u32) << 8) | b[2] as u32;
        out.push(ALPHABET[(n >> 18) as usize & 63] as char);
        out.push(ALPHABET[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 { ALPHABET[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if chunk.len() > 2 { ALPHABET[n as usize & 63] as char } else { '=' });
    }
    out
}

/// MIME type from a file name, for `data:` URLs of dropped files.
fn mime_for_name(name: &str) -> &'static str {
    let ext = name.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "gif" => "image/gif",
        "svg" => "image/svg+xml",
        "bmp" => "image/bmp",
        "pdf" => "application/pdf",
        "glb" => "model/gltf-binary",
        "gltf" => "model/gltf+json",
        "obj" => "text/plain",
        "md" | "txt" | "csv" | "log" => "text/plain",
        "json" => "application/json",
        "zip" => "application/zip",
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        _ => "application/octet-stream",
    }
}

/// Unix seconds to UTC `(DD/MM/YYYY, HH:MM)` using the civil-from-days
/// algorithm (no time crate in this build).
fn fmt_epoch_utc(secs: i64) -> (String, String) {
    let days = secs.div_euclid(86400);
    let rem = secs.rem_euclid(86400);
    let z = days + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    (format!("{d:02}/{m:02}/{y:04}"),
     format!("{:02}:{:02}", rem / 3600, (rem % 3600) / 60))
}

fn apply_date_format(raw: &str) -> String {
    // ISO "2026-09-04T..." -> local-style DD/MM/YYYY (web toLocaleDateString).
    let date = raw.split('T').next().unwrap_or(raw).trim();
    if let Some((y, rest)) = date.split_once('-') {
        if let Some((m, d)) = rest.split_once('-') {
            if y.len() == 4 && m.len() == 2 && d.len() == 2 {
                return format!("{}/{}/{}", d, m, y);
            }
        }
    }
    raw.to_string()
}

/// Per-item template for tiles/cards titles: `{field}`, `{field:date}`,
/// `{field:previewN}` (`preview50` truncates to 50 chars).
/// Resolve a declarative control click into the extension action call:
/// action name + optional JSON body (GET when None, POST otherwise).
fn build_widget_action_payload(ext_id: &str, w: &WidgetDef,
                               inputs: &HashMap<String, String>,
                               body_override: Option<serde_json::Value>)
                               -> Option<(String, Option<serde_json::Value>)> {
    if w.action.is_empty() { return None; }
    let mut body = body_override;
    if body.is_none() && !w.input_map.is_empty() {
        let mut obj = serde_json::Map::new();
        for (field, wid) in &w.input_map {
            let key = format!("{}/{}", ext_id, wid);
            let text = inputs.get(&key).cloned().unwrap_or_default();
            // Checkbox state lives under `check/<id>` ("1"/"0");
            // send a real bool, not "" or the truthy "0".
            let check = inputs.get(&format!("{ext_id}/check/{wid}"));
            // `json_inputs` fields keep their JSON type (numbers, arrays),
            // matching the slot_payload path.
            let val = if let Some(on) = check {
                serde_json::Value::Bool(on == "1")
            } else if w.json_inputs.contains(field) {
                serde_json::from_str(&text)
                    .unwrap_or(serde_json::Value::String(text))
            } else {
                serde_json::Value::String(text)
            };
            insert_nested(&mut obj, field, val);
        }
        body = Some(serde_json::Value::Object(obj));
    }
    if body.is_none() && !w.from_input.is_empty() {
        let key = format!("{}/{}", ext_id, w.from_input);
        let text = inputs.get(&key).cloned().unwrap_or_default()
            .trim().to_string();
        let field = if w.input_name.is_empty() || w.input_name == "value" {
            w.from_input.clone()
        } else {
            w.input_name.clone()
        };
        let mut obj = serde_json::Map::new();
        insert_nested(&mut obj, &field, serde_json::Value::String(text));
        body = Some(serde_json::Value::Object(obj));
    }
    if body.is_none() && !w.data.is_null() {
        body = Some(w.data.clone());
    }
    if body.is_none() && w.method == "POST" {
        body = Some(serde_json::json!({}));
    }
    Some((w.action.clone(), body))
}

/// Insert a value into a JSON object following a dotted field path:
/// `"trigger.folder"` creates `{"trigger": {"folder": value}}`.
fn insert_nested(obj: &mut serde_json::Map<String, serde_json::Value>,
                 path: &str, value: serde_json::Value) {
    let parts: Vec<&str> = path.split('.').filter(|p| !p.is_empty()).collect();
    if parts.is_empty() { return; }
    if parts.len() == 1 {
        obj.insert(parts[0].to_string(), value);
        return;
    }
    let head = parts[0].to_string();
    let entry = obj.entry(head).or_insert_with(|| serde_json::json!({}));
    if !entry.is_object() { *entry = serde_json::json!({}); }
    if let Some(m) = entry.as_object_mut() {
        let rest = parts[1..].join(".");
        insert_nested(m, &rest, value);
    }
}

/// Toggle an item in a multi-select list (whole-value equality).
fn toggle_selected(list: &mut Vec<serde_json::Value>, item: &serde_json::Value) {
    if let Some(i) = list.iter().position(|x| x == item) {
        list.remove(i);
    } else {
        list.push(item.clone());
    }
}

/// Resolve a dotted path where each segment may be a template:
/// `{widget_id}` takes the current local input text and `{@field}` a field
/// of the source value itself. Used by `slot_payload` so an editor can
/// preserve a dynamically selected item's other fields.
fn resolve_path_templated<'a>(v: &'a serde_json::Value, path: &str,
                              inputs: &HashMap<String, String>,
                              ext_id: &str) -> Option<&'a serde_json::Value> {
    let mut cur = v;
    for part in path.split('.').filter(|p| !p.is_empty()) {
        let mut seg = String::new();
        let mut rest = part;
        while let Some(open) = rest.find('{') {
            seg.push_str(&rest[..open]);
            let after = &rest[open + 1..];
            let Some(close) = after.find('}') else {
                seg.push_str(rest);
                rest = "";
                break;
            };
            let token = &after[..close];
            let val = if let Some(f) = token.strip_prefix('@') {
                v.get(f).map(scalar_text).unwrap_or_default()
            } else {
                inputs.get(&format!("{ext_id}/{token}")).cloned().unwrap_or_default()
            };
            seg.push_str(&val);
            rest = &after[close + 1..];
        }
        seg.push_str(rest);
        cur = match cur {
            serde_json::Value::Object(o) => o.get(&seg)?,
            serde_json::Value::Array(a) => a.get(seg.parse::<usize>().ok()?)?,
            _ => return None,
        };
    }
    Some(cur)
}

/// JS falsiness for condition shorthands: null, false, 0, "", [] and {}
/// are empty. A count of 0 or a disabled flag must not read as present
/// (`downloads.count` gating the Ordenar button, `weather.enabled`).
fn json_empty(v: &serde_json::Value) -> bool {
    match v {
        serde_json::Value::Null => true,
        serde_json::Value::Bool(b) => !*b,
        serde_json::Value::Number(n) => n.as_f64() == Some(0.0),
        serde_json::Value::String(s) => s.is_empty(),
        serde_json::Value::Array(a) => a.is_empty(),
        serde_json::Value::Object(o) => o.is_empty(),
    }
}

fn condition_match(expected: &serde_json::Value, actual: &serde_json::Value) -> bool {
    let matches_one = |exp: &serde_json::Value| -> bool {
        match (exp, actual) {
            (serde_json::Value::Bool(b), _) => {
                if *b {
                    actual.as_bool() == Some(true)
                        || scalar_text(actual).eq_ignore_ascii_case("true")
                        || actual.as_f64().map(|n| n != 0.0).unwrap_or(false)
                        || actual.as_str()
                            .map(|s| !s.is_empty() && s != "false" && s != "0")
                            .unwrap_or(false)
                } else {
                    // `!field` in JS is also true when the field is
                    // missing, 0 or "".
                    json_empty(actual)
                        || scalar_text(actual).eq_ignore_ascii_case("false")
                }
            }
            (serde_json::Value::Number(n), _) => {
                scalar_f32(actual).map(|a| (a - n.as_f64().unwrap_or(0.0) as f32).abs() < 0.001)
                    .unwrap_or(false)
            }
            (serde_json::Value::String(s), _) => {
                if s == "$not_empty" {
                    !json_empty(actual)
                } else if s == "$empty" || s.is_empty() {
                    json_empty(actual)
                } else {
                    let a = scalar_text(actual);
                    a == *s || a.eq_ignore_ascii_case(s)
                }
            }
            _ => actual == exp,
        }
    };
    if let Some(arr) = expected.as_array() {
        arr.iter().any(matches_one)
    } else {
        matches_one(expected)
    }
}

/// Short human summary of an action's object result for the toast, or None
/// when there is nothing meaningful (whole-status payloads stay silent).
fn result_summary(v: &serde_json::Value) -> Option<String> {
    let o = v.as_object()?;
    for k in ["message", "text", "path", "summary", "status", "output"] {
        if let Some(s) = o.get(k).and_then(|x| x.as_str()) {
            if !s.is_empty() {
                return Some(if s.chars().count() > 70 {
                    s.chars().take(70).collect::<String>() + "…"
                } else { s.to_string() });
            }
        }
    }
    if let (Some(saved), Some(total)) = (
        o.get("saved").and_then(|x| x.as_u64()),
        o.get("total").and_then(|x| x.as_u64())) {
        // Batch save toast, like the web `Saved 3/3 to <folder>`.
        let mut msg = format!("Saved {saved}/{total}");
        if let Some(dir) = o.get("save_dir").and_then(|x| x.as_str()) {
            if !dir.is_empty() { msg.push_str(&format!(" to {dir}")); }
        }
        if saved < total {
            if let Some(bad) = o.get("results").and_then(|x| x.as_array())
                .and_then(|rows| rows.iter().find(|r| {
                    r.get("ok").and_then(|x| x.as_bool()) == Some(false)
                })) {
                let name = bad.get("name").and_then(|x| x.as_str())
                    .unwrap_or("?");
                let err = bad.get("error").and_then(|x| x.as_str())
                    .unwrap_or("error");
                msg.push_str(&format!(" · {name}: {err}"));
            }
        }
        return Some(msg);
    }
    if let Some(b) = o.get("ok").and_then(|x| x.as_bool()) {
        return Some(if b { "ok".into() } else { "failed".into() });
    }
    if o.contains_key("saved") {
        return Some("saved".into());
    }
    let mut parts = Vec::new();
    for (k, x) in o.iter() {
        match x {
            serde_json::Value::Number(_) | serde_json::Value::Bool(_) => {
                parts.push(format!("{k}={}", scalar_text(x)));
            }
            _ => {}
        }
        if parts.len() >= 3 { break; }
    }
    if parts.is_empty() { None } else { Some(parts.join(" ")) }
}

/// Drop ANSI/VT escape sequences (colors, cursor moves, OSC titles) so PTY
/// output reads as plain text in the native terminal widget.
fn strip_ansi(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            match chars.peek() {
                Some('[') => {
                    chars.next();
                    // CSI: parameters until a final byte @..~
                    while let Some(&n) = chars.peek() {
                        chars.next();
                        if ('@'..='~').contains(&n) { break; }
                    }
                }
                Some(']') => {
                    chars.next();
                    // OSC: until BEL or ST (ESC \)
                    while let Some(n) = chars.next() {
                        if n == '\u{7}' { break; }
                        if n == '\u{1b}' { chars.next(); break; }
                    }
                }
                _ => { chars.next(); }
            }
        } else if c == '\r' {
            // CRLF / progress redraws: keep the line break only.
            if chars.peek() != Some(&'\n') { continue; }
        } else {
            out.push(c);
        }
    }
    out
}

/// Annotation editor state for one `image_editor` widget.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum ImgTool { Rect, Pen, Blur, Crop }

#[derive(Clone, Debug)]
struct ImgStroke {
    tool: ImgTool,
    pts: Vec<egui::Pos2>,
    color: egui::Color32,
}

/// One editable row of an `array_editor`: a JSON object plus its type.
#[derive(Clone)]
struct ArrayItem {
    typ: String,
    obj: serde_json::Map<String, serde_json::Value>,
}

/// Editing state for one `array_editor` widget.
struct ArrayState {
    /// Signature of the source value last loaded (a slot refresh reloads).
    source: String,
    items: Vec<ArrayItem>,
}

/// Freeform canvas state for one `canvas` widget: a working copy of the
/// nodes, pan/zoom and the node being dragged.
struct CanvasState {
    source: String,
    pan: egui::Vec2,
    zoom: f32,
    elements: Vec<serde_json::Value>,
    connections: serde_json::Value,
    /// Node being dragged: index, pointer at press, node origin at press.
    drag: Option<(usize, egui::Pos2, egui::Vec2)>,
    /// Selected node (edited inline) and the last synced editor signature.
    sel: Option<usize>,
    edit_sig: String,
    /// Connection being dragged from a node's right edge, and the pointer.
    link: Option<usize>,
    link_pos: egui::Pos2,
    /// Node being resized: index, pointer at press, size at press.
    resize: Option<(usize, egui::Pos2, egui::Vec2)>,
    /// Selected image cell of an `image_grid` node.
    cell: Option<usize>,
}

/// Open multi-select popup for a `keys` field of an `array_editor`.
struct KeyPopup {    widget: String,
    item: usize,
    field: String,
    selected: Vec<String>,
    rect: egui::Rect,
    opened_frame: u32,
}

impl Default for ImgStroke {
    fn default() -> Self {
        ImgStroke { tool: ImgTool::Rect, pts: Vec::new(), color: ACCENT_RED }
    }
}

#[derive(Clone, Debug)]
struct ImgEdit {
    /// Source URL last painted (external export button composites it).
    src: String,
    strokes: Vec<ImgStroke>,
    current: ImgStroke,
    tool: ImgTool,
    color: egui::Color32,
    /// Cell index a drag started on (drag-swap between cells).
    drag_from: Option<usize>,
}

impl Default for ImgEdit {
    fn default() -> Self {
        ImgEdit { src: String::new(), strokes: Vec::new(),
                  current: ImgStroke::default(),
                  tool: ImgTool::Rect, color: ACCENT_RED, drag_from: None }
    }
}

/// Decoded editor source: GPU texture + raw RGBA pixels for compositing.
struct ImgEditSrc {
    tex: egui::TextureHandle,
    rgba: Vec<u8>,
    w: usize,
    h: usize,
}

/// Separable box blur over a region of an RGBA buffer.
fn box_blur(buf: &mut [u8], w: usize, h: usize, x0: usize, y0: usize,
            x1: usize, y1: usize, radius: usize) {
    if x1 <= x0 || y1 <= y0 || radius == 0 { return; }
    let clamp = |v: i64, lo: usize, hi: usize| v.max(lo as i64).min(hi as i64 - 1) as usize;
    let tmp = buf.to_vec();
    for y in y0..y1 {
        for x in x0..x1 {
            let (mut r, mut g, mut b, mut n) = (0u32, 0u32, 0u32, 0u32);
            for dx in -(radius as i64)..=(radius as i64) {
                let xx = clamp(x as i64 + dx, x0, x1);
                let i = (y * w + xx) * 4;
                r += tmp[i] as u32; g += tmp[i + 1] as u32; b += tmp[i + 2] as u32; n += 1;
            }
            let i = (y * w + x) * 4;
            buf[i] = (r / n) as u8;
            buf[i + 1] = (g / n) as u8;
            buf[i + 2] = (b / n) as u8;
        }
    }
    let tmp2 = buf.to_vec();
    for y in y0..y1 {
        for x in x0..x1 {
            let (mut r, mut g, mut b, mut n) = (0u32, 0u32, 0u32, 0u32);
            for dy in -(radius as i64)..=(radius as i64) {
                let yy = clamp(y as i64 + dy, y0, y1);
                let i = (yy * w + x) * 4;
                r += tmp2[i] as u32; g += tmp2[i + 1] as u32; b += tmp2[i + 2] as u32; n += 1;
            }
            let i = (y * w + x) * 4;
            buf[i] = (r / n) as u8;
            buf[i + 1] = (g / n) as u8;
            buf[i + 2] = (b / n) as u8;
        }
    }
}

/// Apply annotation strokes and return the (possibly cropped) RGBA result
/// with its size. Pen/rect paint in their colour, blur softens a region and
/// the last crop rectangle crops the output.
/// Crop fractions `(fx, fy, fs)` of a pixel rect inside an image, in the
/// shape MSD's `set_key_builtin` stores: top-left fraction and the width
/// fraction (clamped to the image).
fn crop_fractions(x0: f32, y0: f32, x1: f32, y1: f32, iw: f32, ih: f32)
                  -> (f32, f32, f32) {
    let iw = iw.max(1.0);
    let ih = ih.max(1.0);
    let ax = x0.min(x1).clamp(0.0, iw);
    let ay = y0.min(y1).clamp(0.0, ih);
    let bx = x0.max(x1).clamp(0.0, iw);
    let by = y0.max(y1).clamp(0.0, ih);
    let fx = ax / iw;
    let fy = ay / ih;
    let fs = ((bx - ax) / iw).max((by - ay) / ih).clamp(0.01, 1.0);
    ((fx * 1000.0).round() / 1000.0, (fy * 1000.0).round() / 1000.0,
     (fs * 1000.0).round() / 1000.0)
}

fn draw_strokes(rgba: &[u8], w: usize, h: usize, strokes: &[ImgStroke])
                -> (Vec<u8>, usize, usize) {
    let mut buf = rgba.to_vec();
    let put = |buf: &mut [u8], x: i64, y: i64, c: egui::Color32| {
        for dy in 0..2i64 {
            for dx in 0..2i64 {
                let (px, py) = (x + dx, y + dy);
                if px >= 0 && py >= 0 && (px as usize) < w && (py as usize) < h {
                    let i = (py as usize * w + px as usize) * 4;
                    buf[i] = c.r();
                    buf[i + 1] = c.g();
                    buf[i + 2] = c.b();
                    buf[i + 3] = 255;
                }
            }
        }
    };
    let mut crop: Option<(usize, usize, usize, usize)> = None;
    for s in strokes {
        if s.pts.len() < 2 { continue; }
        let a = s.pts[0];
        let b = *s.pts.last().unwrap();
        match s.tool {
            ImgTool::Rect => {
                let (x0, x1) = (a.x.min(b.x) as i64, a.x.max(b.x) as i64);
                let (y0, y1) = (a.y.min(b.y) as i64, a.y.max(b.y) as i64);
                for x in x0..=x1 { put(&mut buf, x, y0, s.color); put(&mut buf, x, y1, s.color); }
                for y in y0..=y1 { put(&mut buf, x0, y, s.color); put(&mut buf, x1, y, s.color); }
            }
            ImgTool::Pen => {
                for pair in s.pts.windows(2) {
                    let (p0, p1) = (pair[0], pair[1]);
                    let steps = ((p1.x - p0.x).abs().max((p1.y - p0.y).abs()) as i64).max(1);
                    for i in 0..=steps {
                        let f = i as f32 / steps as f32;
                        put(&mut buf, (p0.x + (p1.x - p0.x) * f) as i64,
                            (p0.y + (p1.y - p0.y) * f) as i64, s.color);
                    }
                }
            }
            ImgTool::Blur => {
                let x0 = a.x.min(b.x).max(0.0) as usize;
                let y0 = a.y.min(b.y).max(0.0) as usize;
                let x1 = (a.x.max(b.x) as usize).min(w);
                let y1 = (a.y.max(b.y) as usize).min(h);
                box_blur(&mut buf, w, h, x0, y0, x1, y1, 6);
            }
            ImgTool::Crop => {
                let x0 = a.x.min(b.x).max(0.0) as usize;
                let y0 = a.y.min(b.y).max(0.0) as usize;
                let x1 = (a.x.max(b.x) as usize).min(w);
                let y1 = (a.y.max(b.y) as usize).min(h);
                if x1 > x0 + 4 && y1 > y0 + 4 { crop = Some((x0, y0, x1, y1)); }
            }
        }
    }
    match crop {
        Some((x0, y0, x1, y1)) => {
            let (cw, ch) = (x1 - x0, y1 - y0);
            let mut out = vec![0u8; cw * ch * 4];
            for y in 0..ch {
                let src = ((y0 + y) * w + x0) * 4;
                let dst = y * cw * 4;
                out[dst..dst + cw * 4].copy_from_slice(&buf[src..src + cw * 4]);
            }
            (out, cw, ch)
        }
        None => (buf, w, h),
    }
}

/// Encode RGBA pixels as PNG (image crate, png feature).
fn encode_png(rgba: &[u8], w: u32, h: u32) -> Option<Vec<u8>> {
    use image::ImageEncoder;
    let mut out = Vec::new();
    let enc = image::codecs::png::PngEncoder::new(&mut out);
    enc.write_image(rgba, w, h, image::ExtendedColorType::Rgba8).ok()?;
    Some(out)
}

/// Rectangles (in image units) of an SVG path made of axis-aligned
/// subpaths, as QR generators emit them (`M4 4h1v1h-1z`).
fn qr_rects(d: &str) -> Vec<egui::Rect> {
    let mut tokens: Vec<(char, Vec<f32>)> = Vec::new();
    let mut chars = d.chars().peekable();
    while let Some(c) = chars.next() {
        if !c.is_ascii_alphabetic() { continue; }
        let mut nums: Vec<f32> = Vec::new();
        let mut cur = String::new();
        while let Some(&n) = chars.peek() {
            if n.is_ascii_alphabetic() { break; }
            chars.next();
            if n == '-' || n == '.' || n.is_ascii_digit() {
                cur.push(n);
            } else if (n == ' ' || n == ',') && !cur.is_empty() {
                nums.push(cur.parse().unwrap_or(0.0));
                cur.clear();
            }
        }
        if !cur.is_empty() { nums.push(cur.parse().unwrap_or(0.0)); }
        tokens.push((c, nums));
    }
    let mut out = Vec::new();
    let (mut cx, mut cy) = (0.0f32, 0.0f32);
    let (mut minx, mut miny, mut maxx, mut maxy) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
    let mut track = |cx: f32, cy: f32, minx: &mut f32, miny: &mut f32,
                     maxx: &mut f32, maxy: &mut f32| {
        *minx = minx.min(cx); *miny = miny.min(cy);
        *maxx = maxx.max(cx); *maxy = maxy.max(cy);
    };
    for (cmd, nums) in tokens {
        match cmd {
            'M' | 'm' => {
                if let Some(x) = nums.first() {
                    cx = if cmd == 'm' { cx + x } else { *x };
                }
                if let Some(y) = nums.get(1) {
                    cy = if cmd == 'm' { cy + y } else { *y };
                }
                minx = cx; miny = cy; maxx = cx; maxy = cy;
            }
            'h' => {
                cx += nums.first().copied().unwrap_or(0.0);
                track(cx, cy, &mut minx, &mut miny, &mut maxx, &mut maxy);
            }
            'v' => {
                cy += nums.first().copied().unwrap_or(0.0);
                track(cx, cy, &mut minx, &mut miny, &mut maxx, &mut maxy);
            }
            'z' | 'Z' => out.push(egui::Rect::from_min_max(
                egui::pos2(minx, miny), egui::pos2(maxx, maxy))),
            _ => {}
        }
    }
    out
}

/// Minimal VT screen buffer for PTY output: a rows x cols cell grid with a
/// cursor, enough for shells and line-based tools (CSI H/A/B/C/D, J, K,
/// CR/LF/BS/TAB, OSC skipped). It is not xterm.js - no attributes, scrollback
/// regions or mouse modes - but it reproduces what the shell last painted.
struct VtScreen {
    cols: usize,
    rows: usize,
    cells: Vec<Vec<char>>,
    cx: usize,
    cy: usize,
    /// DECTCEM (`CSI ?25h/l`): shells hide the cursor while painting.
    cursor_visible: bool,
    /// xterm initialises its cursor on the first focus or alternate
    /// buffer switch; before that it paints no cursor at all.
    cursor_initialized: bool,
}

impl VtScreen {
    fn new(cols: usize, rows: usize) -> Self {
        let cols = cols.clamp(20, 400);
        let rows = rows.clamp(5, 200);
        VtScreen { cols, rows, cells: vec![vec![' '; cols]; rows],
                   cx: 0, cy: 0, cursor_visible: true,
                   cursor_initialized: false }
    }

    fn clear(&mut self) {
        for r in &mut self.cells { r.iter_mut().for_each(|c| *c = ' '); }
        self.cx = 0;
        self.cy = 0;
    }

    fn newline(&mut self) {
        self.cy += 1;
        if self.cy >= self.rows {
            self.cells.remove(0);
            self.cells.push(vec![' '; self.cols]);
            self.cy = self.rows - 1;
        }
    }

    fn put(&mut self, ch: char) {
        if self.cx >= self.cols {
            self.cx = 0;
            self.newline();
        }
        self.cells[self.cy][self.cx] = ch;
        self.cx += 1;
    }

    fn feed(&mut self, raw: &str) {
        let mut it = raw.chars().peekable();
        while let Some(c) = it.next() {
            match c {
                '\u{1b}' => match it.peek() {
                    Some('[') => {
                        it.next();
                        let mut params = String::new();
                        let mut fin = ' ';
                        while let Some(&n) = it.peek() {
                            it.next();
                            if ('@'..='~').contains(&n) { fin = n; break; }
                            params.push(n);
                        }
                        let nums: Vec<i64> = params.trim_start_matches(['?', '>'])
                            .split(';').map(|x| x.parse().unwrap_or(0)).collect();
                        let n0 = nums.first().copied().unwrap_or(0);
                        if params.starts_with('?') && nums.contains(&25)
                            && matches!(fin, 'h' | 'l') {
                            self.cursor_visible = fin == 'h';
                        }
                        if params.starts_with('?')
                            && nums.iter().any(|n| matches!(n, 47 | 1047 | 1049))
                            && matches!(fin, 'h' | 'l') {
                            self.cursor_initialized = true;
                        }
                        match fin {
                            'H' | 'f' => {
                                let r = nums.first().copied().unwrap_or(1).max(1) as usize;
                                let cc = nums.get(1).copied().unwrap_or(1).max(1) as usize;
                                self.cy = (r - 1).min(self.rows - 1);
                                self.cx = (cc - 1).min(self.cols.saturating_sub(1));
                            }
                            'A' => self.cy = self.cy.saturating_sub(n0.max(1) as usize),
                            'B' => self.cy = (self.cy + n0.max(1) as usize).min(self.rows - 1),
                            'C' => self.cx = (self.cx + n0.max(1) as usize).min(self.cols - 1),
                            'D' => self.cx = self.cx.saturating_sub(n0.max(1) as usize),
                            'J' => match n0 {
                                2 | 3 => self.clear(),
                                0 => {
                                    for x in self.cx..self.cols { self.cells[self.cy][x] = ' '; }
                                    for y in self.cy + 1..self.rows {
                                        self.cells[y].iter_mut().for_each(|c| *c = ' ');
                                    }
                                }
                                1 => {
                                    for y in 0..self.cy {
                                        self.cells[y].iter_mut().for_each(|c| *c = ' ');
                                    }
                                    for x in 0..=self.cx.min(self.cols - 1) {
                                        self.cells[self.cy][x] = ' ';
                                    }
                                }
                                _ => {}
                            },
                            'K' => match n0 {
                                2 => self.cells[self.cy].iter_mut().for_each(|c| *c = ' '),
                                1 => for x in 0..=self.cx.min(self.cols - 1) {
                                    self.cells[self.cy][x] = ' ';
                                },
                                _ => for x in self.cx..self.cols {
                                    self.cells[self.cy][x] = ' ';
                                },
                            },
                            _ => {}
                        }
                    }
                    Some(']') => {
                        it.next();
                        while let Some(n) = it.next() {
                            if n == '\u{7}' { break; }
                            if n == '\u{1b}' { it.next(); break; }
                        }
                    }
                    _ => { it.next(); }
                },
                '\r' => self.cx = 0,
                '\n' => self.newline(),
                '\u{8}' => self.cx = self.cx.saturating_sub(1),
                '\t' => self.cx = (((self.cx / 8) + 1) * 8).min(self.cols - 1),
                c if (c as u32) >= 0x20 => self.put(c),
                _ => {}
            }
        }
    }

    /// Rows to paint: blank rows kept up to the cursor row, so the
    /// painted cursor lands on the row the shell left it on (filtering
    /// empty lines moved it up over the prompt).
    fn paint_rows(&self) -> Vec<String> {
        let mut lines: Vec<String> = self.cells.iter()
            .map(|r| r.iter().collect::<String>().trim_end().to_string())
            .collect();
        let keep = (self.cy + 1).min(lines.len());
        while lines.len() > keep
            && lines.last().map(|l| l.is_empty()).unwrap_or(false) {
            lines.pop();
        }
        lines
    }

    /// Visible text: trailing blanks trimmed per row, blank tail rows dropped.
    fn text(&self) -> String {
        let mut lines: Vec<String> = self.cells.iter()
            .map(|r| r.iter().collect::<String>().trim_end().to_string())
            .collect();
        while lines.last().map(|l| l.is_empty()).unwrap_or(false) {
            lines.pop();
        }
        lines.join("\n")
    }
}

/// Bytes a focused terminal sends to the PTY for one key press, the
/// way xterm.js onData would: Enter/Backspace/Tab/Escape, cursor and
/// editing keys as CSI, Ctrl+letter as its control code. Printable
/// text arrives separately as egui Text events.
fn terminal_key_bytes(key: egui::Key, mods: egui::Modifiers) -> Option<String> {
    use egui::Key;
    if mods.ctrl || mods.command {
        let name = key.name();
        if name.len() == 1 {
            let c = name.chars().next().unwrap().to_ascii_uppercase();
            if c.is_ascii_alphabetic() {
                return Some(((c as u8 - b'A' + 1) as char).to_string());
            }
        }
        return match key {
            Key::Space => Some("\0".into()),
            Key::OpenBracket => Some("\u{1b}".into()),
            Key::Backslash => Some("\u{1c}".into()),
            Key::CloseBracket => Some("\u{1d}".into()),
            _ => None,
        };
    }
    let bytes = match key {
        Key::Enter => "\r",
        Key::Backspace => "\u{7f}",
        Key::Tab if mods.shift => "\u{1b}[Z",
        Key::Tab => "\t",
        Key::Escape => "\u{1b}",
        Key::ArrowUp => "\u{1b}[A",
        Key::ArrowDown => "\u{1b}[B",
        Key::ArrowRight => "\u{1b}[C",
        Key::ArrowLeft => "\u{1b}[D",
        Key::Home => "\u{1b}[H",
        Key::End => "\u{1b}[F",
        Key::PageUp => "\u{1b}[5~",
        Key::PageDown => "\u{1b}[6~",
        Key::Delete => "\u{1b}[3~",
        Key::Insert => "\u{1b}[2~",
        _ => return None,
    };
    Some(if mods.alt {
        format!("\u{1b}{bytes}")
    } else {
        bytes.to_string()
    })
}

fn fmt_audio_time(secs: f32) -> String {
    let s = secs.max(0.0).floor() as u64;
    format!("{}:{:02}", s / 60, s % 60)
}

/// Conditional / index placeholders the converter emits for literal
/// JS ternaries and array lookups: `{all_pass? — All secure :
/// — Vulnerabilities found}`, `{status=='PASS'?✓:✗}`,
/// `{level@Basic|Storage|…}`. Arms render verbatim (their spaces
/// are the line's spacing). None when the token is neither.
fn conditional_placeholder(token: &str, item: &serde_json::Value)
                           -> Option<String> {
    if let Some((cond, arms)) = token.split_once('?') {
        // Arms may carry nested placeholders (`{window.x!=null? ·
        // {window.x},{window.y}:}` chip geometry): the separating
        // colon is the one outside any nested braces.
        let mut depth = 0i32;
        let mut split = None;
        for (i, ch) in arms.char_indices() {
            match ch {
                '{' => depth += 1,
                '}' => depth -= 1,
                ':' if depth == 0 => { split = Some(i); break; }
                _ => {}
            }
        }
        let split = split?;
        let (then_arm, else_arm) = (&arms[..split], &arms[split + 1..]);
        let cond = cond.trim();
        let hit = if let Some((path, lit)) = cond.split_once("==") {
            let lit = lit.trim().trim_matches('\'');
            if lit == "null" {
                // `x == null` is absence, and `x != null` keeps a
                // real 0 (window at the screen edge) that truthiness
                // would hide.
                resolve_path(item, path.trim())
                    .is_none_or(|v| v.is_null())
            } else {
                resolve_path(item, path.trim())
                    .map(scalar_text).unwrap_or_default() == lit
            }
        } else if let Some((path, lit)) = cond.split_once("!=") {
            let lit = lit.trim().trim_matches('\'');
            if lit == "null" {
                resolve_path(item, path.trim())
                    .is_some_and(|v| !v.is_null())
            } else {
                resolve_path(item, path.trim())
                    .map(scalar_text).unwrap_or_default() != lit
            }
        } else {
            json_truthy(resolve_path(item, cond)
                .unwrap_or(&serde_json::Value::Null))
        };
        return Some(apply_item_template(
            if hit { then_arm } else { else_arm }, item));
    }
    if let Some((path, arms)) = token.split_once('@') {
        if arms.contains('|') {
            let index = resolve_path(item, path.trim())
                .and_then(scalar_f32).unwrap_or(-1.0);
            let options: Vec<&str> = arms.split('|').collect();
            return Some(if index >= 0.0
                    && (index as usize) < options.len() {
                options[index as usize].to_string()
            } else { String::new() });
        }
    }
    None
}

fn apply_item_template(tmpl: &str, item: &serde_json::Value) -> String {
    let mut out = String::new();
    let mut rest = tmpl;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        // Balanced braces: a conditional arm nests placeholders
        // (`{window.x!=null? · {window.x},{window.y}:}`), so the
        // token ends at the matching close, not the first one.
        let mut depth = 1i32;
        let mut close = None;
        for (i, ch) in after.char_indices() {
            match ch {
                '{' => depth += 1,
                '}' => {
                    depth -= 1;
                    if depth == 0 { close = Some(i); break; }
                }
                _ => {}
            }
        }
        let Some(close) = close else {
            out.push('{');
            rest = after;
            continue;
        };
        let token = &after[..close];
        if let Some(rendered) = conditional_placeholder(token, item) {
            out.push_str(&rendered);
            rest = &after[close + 1..];
            continue;
        }
        let (field, mode) = match token.split_once(':') {
            Some((f, m)) => (f.trim(), Some(m.trim())),
            None => (token.trim(), None),
        };
        let raw_for_val = if field.is_empty() { None }
            else if item.is_string() && (field == "$value" || field == "value") {
                Some(item.clone())
            }
            else { resolve_path(item, field).cloned() };
        let val = if field == "$index" { String::new() }
            else { raw_for_val.as_ref().map(scalar_text).unwrap_or_default() };
        let val = match mode {
            Some("date") => apply_date_format(&val),
            Some("len") => match raw_for_val {
                Some(serde_json::Value::Array(a)) => a.len().to_string(),
                Some(serde_json::Value::Object(o)) => o.len().to_string(),
                _ => val.chars().count().to_string(),
            },
            Some("isotime") => val.replacen('T', " ", 1),
            Some("shortdate") => {
                // ISO "2026-10-27T21:53:50" -> "10-27 21:53" (web cv item date)
                let s = val.replace('T', " ");
                if s.len() >= 16 { s[5..16].to_string() } else { s }
            }
            Some(m) if m.starts_with("preview") => {
                let n: usize = m[7..].parse().unwrap_or(50);
                val.replace('\n', " ").chars().take(n).collect()
            }
            Some("upper") => val.to_uppercase(),
            Some("bool") => {
                if json_truthy(raw_for_val.as_ref()
                    .unwrap_or(&serde_json::Value::Null)) { "On".into() }
                else { "Off".into() }
            }
            Some("not") => {
                if json_truthy(raw_for_val.as_ref()
                    .unwrap_or(&serde_json::Value::Null)) { "false".into() }
                else { "true".into() }
            }
            Some("pretty") => prettify_key(&val),
            Some("bytes") => raw_for_val.as_ref().and_then(scalar_f32)
                .map(fmt_bytes).unwrap_or(val),
            Some("duration") => raw_for_val.as_ref().and_then(scalar_f32)
                .map(fmt_duration).unwrap_or(val),
            Some("round") => raw_for_val.as_ref().and_then(scalar_f32)
                .map(|x| format!("{:.0}", x.round())).unwrap_or(val),
            // `{ram:.1}` fixed decimals; `{ram_used:gb1}` decimal GB
            // with one decimal (web `(7.7/8.4 GB)` header label).
            Some(m) if m.starts_with('.') => {
                let digits: usize = m[1..].parse().unwrap_or(1);
                raw_for_val.as_ref().and_then(scalar_f32)
                    .map(|x| format!("{:.*}", digits, x))
                    .unwrap_or(val)
            }
            Some("gb1") => raw_for_val.as_ref().and_then(scalar_f32)
                .map(|x| format!("{:.1}", x / 1e9))
                .unwrap_or(val),
            _ => val,
        };
        out.push_str(&val);
        rest = &after[close + 1..];
    }
    out.push_str(rest);
    out
}

/// Expand one `item_payload` template value against a tile item. A template
/// that is exactly `{field}` / `{field:not}` keeps the JSON type (number or
/// bool) so action bodies such as `{"id": 3, "enable": true}` stay typed.
fn apply_item_value_template(tmpl: &str, item: &serde_json::Value)
                             -> serde_json::Value {
    let t = tmpl.trim();
    if t.starts_with('{') && t.ends_with('}') && t.matches('{').count() == 1 {
        let inner = &t[1..t.len() - 1];
        let (field, mode) = match inner.split_once(':') {
            Some((f, m)) => (f.trim(), Some(m.trim())),
            None => (inner.trim(), None),
        };
        let raw = if item.is_string() && (field == "$value" || field == "value") {
            Some(item)
        } else { resolve_path(item, field) };
        match (raw, mode) {
            (Some(v), None) => return v.clone(),
            (Some(v), Some("not")) => return serde_json::Value::Bool(!json_truthy(v)),
            (Some(v), Some("bool")) => {
                if json_truthy(v) { return serde_json::Value::String("On".into()); }
            }
            (None, Some("not")) => return serde_json::Value::Bool(true),
            _ => {}
        }
    }
    serde_json::Value::String(apply_item_template(tmpl, item))
}

/// One image URL from a grid cell value: a bare string or an object
/// carrying it under a conventional key.
fn image_url_of(v: &serde_json::Value) -> Option<String> {
    if let Some(s) = v.as_str() {
        return (!s.trim().is_empty()).then(|| s.to_string());
    }
    ["thumb", "thumbnail", "url", "image", "file", "path", "cover", "src"]
        .iter().find_map(|k| v.get(*k)).and_then(|x| x.as_str())
        .filter(|s| !s.trim().is_empty()).map(|s| s.to_string())
}

fn is_image_url(s: &str) -> bool {
    let low = s.trim().to_ascii_lowercase();
    if low.starts_with("data:image/") || low.starts_with('/')
        || low.starts_with("http://") || low.starts_with("https://") {
        return true;
    }
    let path = low.split(['?', '#']).next().unwrap_or("");
    [".jpg", ".jpeg", ".png", ".gif", ".webp", ".bmp", ".svg"]
        .iter().any(|e| path.ends_with(e))
}

/// Photo-array payloads for `image_grid`: a bare array of URLs/objects,
/// or a config object holding one (`{per_row, images, thumbs}` from a
/// gallery's get_config, thumbs winning per cell like the web render).
/// Map payloads (`{key: dataURL}` icon packs, MSD slots) return None
/// and keep the map path.
fn image_grid_array(val: &serde_json::Value) -> Option<Vec<String>> {
    image_grid_array_depth(val, 0)
}

fn image_grid_array_depth(val: &serde_json::Value, depth: usize)
                          -> Option<Vec<String>> {
    if depth > 3 { return None; }
    if let Some(arr) = val.as_array() {
        let cells: Vec<String> = arr.iter()
            .map(|v| image_url_of(v).unwrap_or_default()).collect();
        return cells.iter().any(|c| is_image_url(c)).then_some(cells);
    }
    let obj = val.as_object()?;
    let images = obj.get("images").and_then(|v| v.as_array());
    let thumbs = obj.get("thumbs").or_else(|| obj.get("thumbnails"))
        .and_then(|v| v.as_array());
    if let Some(images) = images {
        let cells: Vec<String> = images.iter().enumerate().map(|(i, v)| {
            thumbs.and_then(|t| t.get(i)).and_then(image_url_of)
                .filter(|u| is_image_url(u))
                .or_else(|| image_url_of(v)).unwrap_or_default()
        }).collect();
        if cells.iter().any(|c| is_image_url(c)) { return Some(cells); }
    }
    for key in ["items", "urls", "photos", "pictures", "gallery",
                "files", "covers", "thumbs", "thumbnails"] {
        if let Some(cells) = obj.get(key)
            .and_then(|v| image_grid_array_depth(v, depth + 1)) {
            return Some(cells);
        }
    }
    // Any other array field that is mostly image URLs.
    let mut best: Option<Vec<String>> = None;
    for v in obj.values() {
        if let Some(cells) = image_grid_array_depth(v, depth + 1) {
            let hits = cells.iter().filter(|c| is_image_url(c)).count();
            if hits * 2 >= cells.len().max(1)
                && best.as_ref().map(|b| cells.len() > b.len())
                    .unwrap_or(true) {
                best = Some(cells);
            }
        }
    }
    if best.is_some() { return best; }
    for key in ["value", "config", "data", "result"] {
        if let Some(cells) = obj.get(key)
            .and_then(|v| image_grid_array_depth(v, depth + 1)) {
            return Some(cells);
        }
    }
    None
}

/// Live column count from a gallery payload (`per_row` in get_config
/// wins over the static style, like the web CSS variable it drives).
fn image_grid_columns(val: &serde_json::Value) -> Option<usize> {
    let obj = val.as_object()?;
    for key in ["per_row", "perRow", "columns", "cols"] {
        if let Some(n) = obj.get(key).and_then(|v| v.as_u64()) {
            if n >= 1 { return Some((n as usize).clamp(1, 12)); }
        }
    }
    ["value", "config", "data"].iter()
        .find_map(|k| obj.get(*k).and_then(image_grid_columns))
}

/// Cell aspect (w/h) from style: number or "4/3" / "4:3".
fn parse_aspect(style: &serde_json::Value) -> Option<f32> {
    let v = sty_val(style, &["aspect_ratio", "aspectRatio", "aspect",
                             "cell_aspect", "cellAspect"])?;
    if let Some(n) = v.as_f64() {
        return (n > 0.05 && n < 20.0).then_some(n as f32);
    }
    let s = v.as_str()?;
    let (a, b) = s.split_once(['/', ':'])?;
    let (a, b) = (a.trim().parse::<f32>().ok()?,
                  b.trim().parse::<f32>().ok()?);
    (a > 0.0 && b > 0.0).then_some(a / b)
}

/// UV rect for CSS `object-fit: cover`: crop the longer axis centred.
fn cover_uv(tex: egui::Vec2, dst: egui::Vec2) -> egui::Rect {
    if tex.x <= 0.0 || tex.y <= 0.0 || dst.x <= 0.0 || dst.y <= 0.0 {
        return egui::Rect::from_min_max(egui::pos2(0.0, 0.0),
                                        egui::pos2(1.0, 1.0));
    }
    let tex_ar = tex.x / tex.y;
    let dst_ar = dst.x / dst.y;
    if tex_ar > dst_ar {
        let w = dst_ar / tex_ar;
        egui::Rect::from_min_max(egui::pos2((1.0 - w) / 2.0, 0.0),
                                 egui::pos2((1.0 + w) / 2.0, 1.0))
    } else {
        let h = tex_ar / dst_ar;
        egui::Rect::from_min_max(egui::pos2(0.0, (1.0 - h) / 2.0),
                                 egui::pos2(1.0, (1.0 + h) / 2.0))
    }
}

/// Press-and-hold button state (web pointerdown/pointerup/pointerleave).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HoldState { Idle, Held, Suppressed }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HoldPhase { Press, Release }

/// One frame of a hold button: press on down-over-button, release on
/// up or on leaving while held (web pointerleave), and no re-press
/// when sliding back in with the pointer still down.
fn hold_transition(state: HoldState, down_on: bool, hovered: bool)
                   -> (HoldState, Option<HoldPhase>) {
    match state {
        HoldState::Idle if down_on && hovered =>
            (HoldState::Held, Some(HoldPhase::Press)),
        HoldState::Held if !down_on =>
            (HoldState::Idle, Some(HoldPhase::Release)),
        HoldState::Held if !hovered =>
            (HoldState::Suppressed, Some(HoldPhase::Release)),
        HoldState::Suppressed if !down_on => (HoldState::Idle, None),
        other => (other, None),
    }
}

/// Index of an `image_grid` cell under `pos`, given the grid origin, the
/// cell stride (side + gap), the column count and the slot count.
fn grid_cell_at(origin: egui::Pos2, stride: f32, cols: usize, slots: usize,
                pos: egui::Pos2) -> Option<usize> {
    let col = ((pos.x - origin.x) / stride).floor();
    let row = ((pos.y - origin.y) / stride).floor();
    if col < 0.0 || row < 0.0 || col >= cols as f32 { return None; }
    let idx = row as usize * cols + col as usize;
    (idx < slots).then_some(idx)
}

fn is_layout_widget(w: &WidgetDef) -> bool {
    is_layout_kind(&w.kind) || !w.children.is_empty()
        || matches!(w.kind.as_str(),
                    "heading" | "title" | "paragraph" | "subtitle" |
                    "muted" | "caption" | "divider" | "spacer" | "image" |
                    "tiles" | "cards" | "chips" | "tags" | "checkbox" |
                    "toggle" | "switch" | "icon_button" | "iconbutton" |
                    "select" | "textarea" | "slider" | "range" | "icon" |
                    "field" | "text_entry" | "bar" | "gauge" | "count" |
                    "choice" | "media_list" | "audio_time" |
                    "image_grid" | "dot" | "bars" | "bar_list" |
                    "terminal_live" | "image_editor" | "file_list" | "qr" |
                    "array_editor" | "image_viewer" | "canvas" |
                    "lines" | "vector" | "edges" | "data_table" |
                    "status_text" |
                    "timeline" | "history" | "status" | "alert" | "notice")
}

/// Resolve column child heights from their bases. Scroll containers
/// keep natural heights (grow only absorbs leftover when the content
/// is shorter than the box, so a grow child never collapses to zero
/// and clips its whole subtree); fixed boxes shrink respecting
/// declared minimums, or grow into the leftover.
fn resolve_column_heights(heights: &mut [f32], grow: &[f32],
                          shrink: &[f32], mins: &[f32], avail: f32,
                          gaps: f32, scrollable: bool) {
    let n = heights.len();
    let used: f32 = heights.iter().sum::<f32>() + gaps;
    let grow_sum: f32 = grow.iter().sum();
    if used < avail && grow_sum > 0.0 {
        let leftover = avail - used;
        for i in 0..n {
            if grow[i] > 0.0 {
                heights[i] += leftover * grow[i] / grow_sum;
            }
        }
    } else if !scrollable && used > avail {
        let mut overflow = used - avail;
        for _ in 0..4 {
            if overflow <= 0.0 {
                break;
            }
            let capacity: f32 = (0..n)
                .map(|i| (heights[i] - mins[i]).max(0.0) * shrink[i].max(0.01))
                .sum();
            if capacity <= 0.0 {
                break;
            }
            for i in 0..n {
                let reducible = (heights[i] - mins[i]).max(0.0);
                if reducible <= 0.0 {
                    continue;
                }
                heights[i] -= overflow * reducible * shrink[i].max(0.01) / capacity;
            }
            overflow = ((heights.iter().sum::<f32>() + gaps) - avail).max(0.0);
        }
    }
}

/// Order data rows by a sort spec: field name, `-` prefix descending,
/// numeric when both sides parse as numbers.
fn sort_data_rows(rows: &mut [serde_json::Value], spec: &str) {
    let desc = spec.starts_with('-');
    let field = spec.trim_start_matches('-');
    rows.sort_by(|a, b| {
        let ka = resolve_path(a, field).map(scalar_text).unwrap_or_default();
        let kb = resolve_path(b, field).map(scalar_text).unwrap_or_default();
        match (ka.parse::<f64>(), kb.parse::<f64>()) {
            (Ok(x), Ok(y)) => x.partial_cmp(&y)
                .unwrap_or(std::cmp::Ordering::Equal),
            _ => ka.cmp(&kb),
        }
    });
    if desc { rows.reverse(); }
}

/// Group data rows by a field like the web process table: one row
/// per group (first member's fields, `sum_fields` totalled, `_count`
/// members, `_members` kept for batch actions), children appended
/// after it when expanded (`_child`, `_index` 1-based). Group order
/// follows first occurrence; members keep input order.
fn group_data_rows(rows: Vec<serde_json::Value>, group_by: &str,
                   sum_fields: &[String], sort_spec: Option<&str>,
                   expanded: &dyn Fn(&str) -> bool)
                   -> Vec<serde_json::Value> {
    let mut order: Vec<String> = Vec::new();
    let mut groups: HashMap<String, Vec<serde_json::Value>> = HashMap::new();
    for row in rows {
        let key = resolve_path(&row, group_by).map(scalar_text)
            .unwrap_or_default();
        if !groups.contains_key(&key) { order.push(key.clone()); }
        groups.entry(key).or_default().push(row);
    }
    // Build group rows first so they can sort by their totals
    // (web sorts groups, not members), then flatten with children.
    let mut built: Vec<(String, serde_json::Value,
                        Vec<serde_json::Value>)> = Vec::new();
    for key in order {
        let members = groups.remove(&key).unwrap_or_default();
        let count = members.len();
        let mut group = members.first().cloned()
            .unwrap_or(serde_json::Value::Null);
        if let Some(obj) = group.as_object_mut() {
            for field in sum_fields {
                let total: f64 = members.iter()
                    .filter_map(|m| resolve_path(m, field)
                        .and_then(|v| v.as_f64()))
                    .sum();
                obj.insert(field.clone(),
                           serde_json::json!((total * 10.0).round() / 10.0));
            }
            obj.insert("_count".into(), serde_json::json!(count));
            obj.insert("_group".into(), serde_json::json!(true));
            obj.insert("_members".into(),
                       serde_json::Value::Array(members.clone()));
            if count > 1 {
                // Web group row: no single pid, kill acts on all.
                if obj.contains_key("pid") {
                    obj.insert("pid".into(), serde_json::json!(""));
                }
            }
        }
        built.push((key, group, members));
    }
    if let Some(spec) = sort_spec {
        let mut group_rows: Vec<serde_json::Value> =
            built.iter().map(|(_, g, _)| g.clone()).collect();
        sort_data_rows(&mut group_rows, spec);
        let rank: HashMap<String, usize> = group_rows.iter().enumerate()
            .map(|(i, g)| (resolve_path(g, group_by).map(scalar_text)
                           .unwrap_or_default(), i)).collect();
        built.sort_by_key(|(key, _, _)| rank.get(key).copied()
                           .unwrap_or(usize::MAX));
    }
    let mut out = Vec::new();
    for (key, group, members) in built {
        let count = members.len();
        out.push(group);
        if count > 1 && expanded(&key) {
            for (i, member) in members.into_iter().enumerate() {
                let mut child = member;
                if let Some(obj) = child.as_object_mut() {
                    obj.insert("_child".into(), serde_json::json!(true));
                    obj.insert("_index".into(), serde_json::json!(i + 1));
                    obj.insert("_count".into(), serde_json::json!(1));
                }
                out.push(child);
            }
        }
    }
    out
}

/// Grouping spec for a data_table: explicit style `group_by` +
/// `group_sum`, or the process-table shape the converter already
/// emits (icon_action cached by `icon_key`, pid + name columns,
/// numeric cpu/mem) which the web always groups by name with a
/// counter. `group_by: false` in style opts out of the heuristic.
fn table_group_spec(style: &serde_json::Value,
                    spec: &[serde_json::Value],
                    rows: &[serde_json::Value])
                    -> Option<(String, Vec<String>)> {
    if sty_val(style, &["group_by", "groupBy"])
        .and_then(|v| v.as_bool()) == Some(false) {
        return None;
    }
    let fields: Vec<String> = spec.iter()
        .filter_map(|c| c.get("field").and_then(|f| f.as_str())
            .map(|f| f.to_string())).collect();
    let explicit = sty_val(style, &["group_by", "groupBy"])
        .and_then(|v| v.as_str()).filter(|s| !s.is_empty())
        .map(|s| s.to_string());
    let group_by = match explicit {
        Some(g) => g,
        None => {
            let icon_key = spec.iter().find_map(|c| {
                let action = c.get("icon_action")
                    .and_then(|v| v.as_str()).unwrap_or("");
                let key = c.get("icon_key")
                    .and_then(|v| v.as_str()).unwrap_or("");
                (!action.is_empty() && !key.is_empty())
                    .then(|| key.to_string())
            })?;
            let numeric = rows.iter().any(|r| {
                ["cpu", "mem"].iter().any(|f| r.get(*f)
                    .map(|v| v.is_number()).unwrap_or(false))
            });
            if !fields.iter().any(|f| f == "pid")
                || !fields.iter().any(|f| f == &icon_key) || !numeric {
                return None;
            }
            icon_key
        }
    };
    let mut sum_fields: Vec<String> =
        sty_val(style, &["group_sum", "groupSum"])
            .and_then(|v| v.as_array())
            .map(|a| a.iter().filter_map(|v| v.as_str()
                .map(|s| s.to_string())).collect())
            .unwrap_or_default();
    if sum_fields.is_empty() {
        for f in &fields {
            if f == &group_by || matches!(f.as_str(), "pid" | "id") {
                continue;
            }
            if rows.iter().any(|r| resolve_path(r, f)
                .map(|v| v.is_number()).unwrap_or(false))
                && !sum_fields.contains(f) {
                sum_fields.push(f.clone());
            }
        }
        if rows.iter().any(|r| r.get("mem_rss")
            .map(|v| v.is_number()).unwrap_or(false))
            && !sum_fields.iter().any(|f| f == "mem_rss") {
            sum_fields.push("mem_rss".into());
        }
    }
    Some((group_by, sum_fields))
}

/// Stable initial-letter tile for a row icon that resolved nowhere:
/// (background, letter). Colour derives from the name so a process
/// keeps its tile across frames and restarts.
fn initial_tile(name: &str) -> (egui::Color32, String) {
    let clean = name.trim().trim_end_matches(".exe");
    let initial = clean.chars().find(|c| c.is_alphanumeric())
        .map(|c| c.to_uppercase().to_string())
        .unwrap_or_else(|| "?".into());
    let mut hash = 2166136261u32;
    for b in clean.to_ascii_lowercase().bytes() {
        hash = (hash ^ b as u32).wrapping_mul(16777619);
    }
    const PALETTE: [(u8, u8, u8); 8] = [
        (0x1d, 0x4e, 0x89), (0x5b, 0x2d, 0x8e), (0x0f, 0x66, 0x4d),
        (0x8e, 0x3b, 0x1d), (0x6d, 0x5a, 0x0f), (0x8e, 0x1d, 0x4e),
        (0x1d, 0x6d, 0x8e), (0x3d, 0x5a, 0x1d),
    ];
    let (r, g, b) = PALETTE[(hash % 8) as usize];
    (egui::Color32::from_rgb(r, g, b), initial)
}

/// Font size for a data_table process-emoji fallback: the web
/// paints the glyph at the icon cell's CSS font-size (widget
/// `.proc-icon` 14px, modal 16px), while the exe-icon image box
/// beside it is 16px. Painting the emoji at a flat 16 made every
/// widget row read bigger than the web's. draw_rich_text colours
/// emoji at 1.3em, hence the division at the call site.
fn process_emoji_px(col_font_size: Option<f32>) -> f32 {
    col_font_size.unwrap_or(16.0).clamp(8.0, 32.0)
}

/// Category emoji for a process name, mirroring the web shell's
/// `getProcessIcon`: the web paints this until the real exe icon
/// arrives (on Linux it never does), so the native fallback for a
/// `process_emoji` column is the same glyph, not an initial tile.
fn process_emoji(name: &str) -> &'static str {
    let n = name.to_ascii_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| n.contains(w));
    if has(&["chrome", "edge", "firefox", "opera", "safari", "brave",
             "vivaldi", "msedge", "iexplore", "navigator"]) { "🌐" }
    else if has(&["code", "cursor", "windsurf", "sublime", "atom",
                  "notepad", "textedit", "gedit", "vim", "nvim", "nano"]) { "📝" }
    else if has(&["terminal", "cmd", "powershell", "gitbash", "wsl",
                  "bash", "zsh", "conhost"]) { "💻" }
    else if has(&["spotify", "music", "wmplayer", "itunes", "audacity"]) { "🎵" }
    else if has(&["discord", "slack", "telegram", "whatsapp", "signal",
                  "messenger", "wechat", "teams", "thunderbird", "outlook"]) { "💬" }
    else if has(&["vlc", "mpv", "mplayer", "potplayer", "plex"]) { "🎬" }
    else if has(&["steam", "epic", "battlenet", "origin", "uplay",
                  "gog", "game", "unity", "ue4", "unreal"]) { "🎮" }
    else if has(&["winword", "excel", "powerpoint", "word", "ppt",
                  "onenote", "office", "libreoffice", "acrobat", "pdf",
                  "acrord"]) { "📄" }
    else if has(&["explorer", "finder", "nautilus", "thunar", "dolphin",
                  "totalcmd", "filezilla"]) { "📁" }
    else if has(&["python", "node", "java", "javaw", "dotnet", "rustc",
                  "gcc", "clang", "make", "cmake", "gradle", "mvn",
                  "rake"]) { "⚙️" }
    else if has(&["mysqld", "postgres", "mongod", "redis", "sqlservr",
                  "oracle", "mariadb"]) { "🗄️" }
    else if has(&["nginx", "apache", "httpd", "iis", "tomcat", "jenkins",
                  "docker", "containerd"]) { "🌍" }
    else if has(&["sshd", "ssh", "putty", "kitty", "winscp", "bitvise"]) { "🔐" }
    else if has(&["photoshop", "illustrator", "figma", "gimp", "blender",
                  "paint", "mspaint", "coreldraw", "affinity",
                  "sketchup"]) { "🎨" }
    else if has(&["system", "kernel", "svchost", "services", "lsass",
                  "wininit", "systemd", "init", "kthreadd", "kworker",
                  "kern"]) { "⚡" }
    else if has(&["sleep", "idle", "suspended", "stopped", "parked"]) { "💤" }
    else { "⚪" }
}

/// Grid row heights from content, like CSS auto rows: each row is as
/// tall as its tallest child, leftover goes only to grow rows, and
/// overflow shrinks rows proportionally. Dividing the whole card
/// height equally stretched a 29px level-button row into giant bars.
/// Infinite avail = natural height (no distribution, no shrink).
fn grid_row_heights(estimates: &[f32], grows: &[f32], cols: usize,
                    rows: usize, avail_h: f32, gap: f32) -> Vec<f32> {
    let cols = cols.max(1);
    let mut heights = vec![0.0f32; rows];
    let mut row_grow = vec![0.0f32; rows];
    for (i, estimate) in estimates.iter().enumerate() {
        let row = i / cols;
        if row >= rows { break; }
        heights[row] = heights[row].max(estimate.max(0.0));
        row_grow[row] = row_grow[row]
            .max(grows.get(i).copied().unwrap_or(0.0).max(0.0));
    }
    if !avail_h.is_finite() || rows == 0 {
        return heights;
    }
    let gaps = gap * rows.saturating_sub(1) as f32;
    let used: f32 = heights.iter().sum::<f32>() + gaps;
    if used > avail_h && used > gaps {
        let scale = ((avail_h - gaps).max(0.0) / (used - gaps)).min(1.0);
        for h in &mut heights {
            *h *= scale;
        }
    } else if used < avail_h {
        let grow_sum: f32 = row_grow.iter().sum();
        if grow_sum > 0.0 {
            let leftover = avail_h - used;
            for (h, g) in heights.iter_mut().zip(&row_grow) {
                if *g > 0.0 {
                    *h += leftover * g / grow_sum;
                }
            }
        }
    }
    heights
}


/// Height of a column's children where `$item:`-gated variants of the
/// same kind/gate-keys count once (result-card detail lines): only one
/// variant paints per item, summing all inflated every card.
fn variant_children_height(children: &[WidgetDef], avail_h: f32,
                           measure: &dyn Fn(&WidgetDef, f32) -> f32) -> (f32, usize) {
    let mut sum = 0.0f32;
    let mut count = 0usize;
    let mut groups: std::collections::HashMap<String, f32> =
        std::collections::HashMap::new();
    for c in children {
        let h = measure(c, avail_h);
        let gate_keys: Vec<String> = ["visible_when", "hide_when"].iter()
            .filter_map(|k| sty_val(&c.style, &[k])
                .and_then(|v| v.as_object())
                .map(|o| o.keys().filter(|key| key.starts_with("$item:"))
                    .cloned().collect::<Vec<_>>()))
            .flatten().collect();
        if gate_keys.is_empty() {
            sum += h;
            count += 1;
        } else {
            let key = gate_keys.join(",");
            let e = groups.entry(key).or_insert(0.0);
            *e = e.max(h);
        }
    }
    (sum + groups.values().sum::<f32>(), count + groups.len())
}

/// CSS line-height:1 gives an 11px box for 11px text (spotzero
/// player times), but the egui galley row is ~1.25em and the leaf
/// clip is the box: glyph tops/bottoms were shaved flat. The web
/// ink fits its line box; native must reserve the font row.
fn text_line_box(font_size: f32, line_height: Option<f32>) -> f32 {
    line_height.unwrap_or(font_size * 1.5).max(font_size * 1.25)
}

fn estimate_node_height(w: &WidgetDef, avail_h: f32) -> f32 {
    let st = BoxStyle::parse(&w.style);
    if let Some(h) = st.height {
        let mut h = h.resolve(avail_h).max(0.0);
        if let Some(minh) = st.min_h { h = h.max(minh.resolve(avail_h)); }
        if let Some(maxh) = st.max_h { h = h.min(maxh.resolve(avail_h)); }
        return h;
    }
    let pad_v = st.pad_t + st.pad_b;
    let inner = (avail_h - pad_v).max(0.0);
    let kind = if is_layout_kind(&w.kind) || !w.children.is_empty() {
        effective_layout_kind(w)
    } else { w.kind.as_str() };
    let body = match kind {
        "spacer" => if st.grow > 0.0 { 0.0 } else { 8.0 },
        "divider" => 9.0,
        "heading" | "title" =>
            text_line_box(st.font_size.unwrap_or(16.0), st.line_height) + 2.0,
        // Empty static text paints nothing on the web (error line under
        // the folder panel, save-state row): no line box, no height.
        // Dynamic text (action/slot bound) keeps its line.
        "paragraph" | "subtitle" | "muted" | "caption" =>
            if w.label.is_empty() && w.action.is_empty()
                && w.from_slot.is_empty() && w.watch_action.is_empty() {
                0.0
            } else {
                text_line_box(st.font_size.unwrap_or(12.0), st.line_height)
            },
        // Body excludes padding: total adds pad_v once below. Counting
        // it here too made every padded button ~6px taller/wider than
        // web and squeezed the brightness slider in the status row.
        "button" => st.font_size.unwrap_or(11.0) * 1.33 + 2.0,
        "slider" | "range" => 18.0,
        "input" | "field" | "text_entry" => {
            // CSS box: line + vertical padding + border; 26 only as the
            // no-style fallback the engine always used.
            if st.font_size.is_some() || pad_v > 0.0 {
                st.font_size.unwrap_or(12.0) * 1.2
                    + if pad_v > 0.0 { 0.0 } else { 6.0 } + 2.0
            } else { 26.0 }
        }
        // A UA select is taller than a same-font input: Chrome gives
        // it a ~1.5em content box (13.333px font, 6px padding -> 34px
        // buscador box), while the shared 1.2em control formula
        // painted 29-30px and shifted every following row up.
        "dropdown" | "select" | "choice" =>
            select_box_height(&st, avail_h) - pad_v,
        "audio_time" => 18.0,
        "dot" => 14.0,
        "image_grid" => 120.0,
        "media_list" => 120.0,
        "icon_button" | "iconbutton" => 30.0,
        "icon" => 22.0,
        "checkbox" | "toggle" | "switch" =>
            st.font_size.map(|f| f * 1.4).unwrap_or(24.0),
        "textarea" => st.height.map(|h| h.resolve(avail_h))
            .or_else(|| st.min_h.map(|h| h.resolve(avail_h)))
            .unwrap_or(64.0),
        "badge" | "status" | "alert" | "notice" =>
            if st.font_size.is_some() || pad_v > 0.0 {
                st.font_size.unwrap_or(10.0) * 1.4
                    + if pad_v > 0.0 { 0.0 } else { 4.0 }
            } else { 22.0 },
        "chips" | "tags" => 24.0,
        "bar" | "gauge" => 8.0,
        "progress" => 24.0,
        "count" | "status_text" => 20.0,
        "chart" => 64.0,
        "lines" | "vector" | "edges" => st.height.map(|h| h.resolve(avail_h)).unwrap_or(120.0),
        "data_table" => st.height.map(|h| h.resolve(avail_h)).unwrap_or(200.0),
        "bars" | "bar_list" => st.height.map(|h| h.resolve(avail_h))
            .unwrap_or(110.0),
        "array_editor" => st.height.map(|h| h.resolve(avail_h))
            .unwrap_or(140.0),
        "image_viewer" => st.height.map(|h| h.resolve(avail_h))
            .unwrap_or(120.0),
        "image_editor" => st.height.map(|h| h.resolve(avail_h))
            .unwrap_or(200.0),
        "canvas" => st.height.map(|h| h.resolve(avail_h))
            .unwrap_or(200.0),
        "terminal" => 80.0,
        // A declared CSS height (56x34 history thumb) is the box;
        // the 80px default made the repeat row taller than web.
        "image" => st.height.map(|h| h.resolve(avail_h)).unwrap_or(80.0),
        "tiles" | "cards" => {
            let th = st.tile_height.unwrap_or(86.0);
            let rows = st.rows.unwrap_or(1).max(1);
            th * rows as f32 + st.gap.unwrap_or(6.0) * rows.saturating_sub(1) as f32
        }
        "list" | "table" | "kv" | "timeline" | "history" => 76.0,
        "form" => 24.0 + w.fields.len() as f32 * 38.0,
        "row" => {
            let max_ch = w.children.iter()
                .map(|c| estimate_node_height(c, inner)).fold(0.0f32, f32::max);
            if w.children.is_empty() { 0.0 } else { max_ch.max(22.0) }
        }
        "grid" => {
            let cols = st.columns.unwrap_or(2).max(1);
            let n = w.children.len().max(1);
            let rows = st.rows.unwrap_or_else(|| (n + cols - 1) / cols).max(1);
            let gap = st.gap.unwrap_or(6.0);
            let estimates: Vec<f32> = w.children.iter()
                .map(|c| estimate_node_height(c, inner)).collect();
            let grows: Vec<f32> = w.children.iter()
                .map(|c| BoxStyle::parse(&c.style).grow.max(0.0)).collect();
            grid_row_heights(&estimates, &grows, cols, rows, f32::INFINITY, gap)
                .iter().sum::<f32>()
                + gap * (rows.saturating_sub(1)) as f32
        }
        "tabs" => {
            let body_h = w.children.iter()
                .map(|c| estimate_node_height(c, inner)).fold(26.0f32, f32::max);
            30.0 + body_h
        }
        // Intrinsic measurement passes an infinite avail: 60% of it
        // is infinite, and one infinite child height turned the
        // whole column shrink distribution into NaN rects (network
        // dialog painted empty). Unbounded means the floor.
        // A row repeat is one line of chips/tags, not a list: the
        // 80px list floor made every workspace row reserve a tall
        // empty band under its name.
        "repeat" if sty_val(&w.style, &["direction"])
            .and_then(|x| x.as_str()) == Some("row") => {
            w.children.iter()
                .map(|c| estimate_node_height(c, inner))
                .fold(0.0f32, f32::max).max(16.0)
        }
        "repeat" => if inner.is_finite() {
            (inner * 0.6).max(80.0)
        } else {
            80.0
        },
        "center" => {
            let gap = st.gap.unwrap_or(6.0);
            let (sum, n) = variant_children_height(
                &w.children, inner, &estimate_node_height);
            sum + gap * n.saturating_sub(1) as f32
        }
        "details" => {
            // Collapsed by default, like the web rows: the header is the box.
            // Open content is laid out inside the rect it actually receives.
            24.0
        }
        "column" | "section" | "card" => {
            let gap = st.gap.unwrap_or(6.0);
            let title_h = if matches!(kind, "section" | "card") && !w.label.is_empty() {
                st.font_size.unwrap_or(12.0) * 1.4 + 6.0
            } else { 0.0 };
            let (sum, n) = variant_children_height(
                &w.children, inner, &estimate_node_height);
            title_h + sum + gap * (n.saturating_sub(1)) as f32
        }
        _ => 24.0,
    };
    let mut total = (body + pad_v).max(0.0);
    if let Some(minh) = st.min_h { total = total.max(minh.resolve(avail_h)); }
    if let Some(maxh) = st.max_h { total = total.min(maxh.resolve(avail_h)); }
    total
}

/// Intrinsic width used when the cross axis is not stretched (align
/// center/end) or for centered container children.
/// Height of one repeat item: a details container is estimated open, so
/// expanding it never clips its children.
fn estimate_item_height(w: &WidgetDef, avail_h: f32) -> f32 {
    if w.kind == "details" || w.kind == "collapsible" {
        let st = BoxStyle::parse(&w.style);
        let inner = (avail_h - st.pad_t - st.pad_b).max(0.0);
        let sum: f32 = w.children.iter()
            .map(|c| estimate_item_height(c, inner)).sum();
        let gaps = st.gap.unwrap_or(4.0) * w.children.len().saturating_sub(1) as f32;
        return 26.0 + sum + gaps;
    }
    estimate_node_height(w, avail_h)
}

/// Total box height of a UA `<select>`: content + vertical padding
/// + border. Chrome's select content box is ~1.5em for the sans UI
/// face (13.333px -> 20px, so buscador padding 6px paints 34px and
/// dictado/tiempo padding 5px paint 32px); a mono select's content
/// is ~1.36em (11px, padding 5px -> 27px). `line-height` does not
/// move it (computed style stays `normal`), so only an explicit CSS
/// height/min/max overrides the UA box. Estimator and painter share
/// this: they each had the 1.2em input formula and agreed on the
/// wrong 29-30px.
fn select_box_height(st: &BoxStyle, avail_h: f32) -> f32 {
    let pad_v = st.pad_t + st.pad_b;
    let mut h = if let Some(height) = st.height {
        height.resolve(avail_h).max(0.0)
    } else if st.font_size.is_some() || pad_v > 0.0 {
        let fs = st.font_size.unwrap_or(12.0);
        let content = fs * if st.mono.unwrap_or(true) { 1.36 } else { 1.5 };
        content + pad_v + st.border_w.unwrap_or(1.0) * 2.0
    } else {
        26.0
    };
    if let Some(minh) = st.min_h { h = h.max(minh.resolve(avail_h)); }
    if let Some(maxh) = st.max_h { h = h.min(maxh.resolve(avail_h)); }
    h
}

/// Chrome's UA select arrow is a filled ~9x5px triangle whose right
/// edge sits 5px from the border, in the text colour. A feather
/// chevron-down is an open stroke ~11px wide ending ~9px from the
/// border, so it read as a different, smaller control glyph.
fn draw_select_arrow(p: &egui::Painter, rect: egui::Rect,
                     color: egui::Color32) {
    let cx = rect.max.x - 9.0;
    let cy = rect.center().y;
    p.add(egui::Shape::convex_polygon(
        vec![egui::pos2(cx - 4.5, cy - 2.5),
             egui::pos2(cx + 4.5, cy - 2.5),
             egui::pos2(cx, cy + 2.5)],
        color, egui::Stroke::NONE));
}

/// Body width of a `<select>` (the caller adds `pad_h` once): the
/// longest option's CSS advance + border/arrow zone. Measured in
/// Chrome with the shell font stack: Documentos 79.9px in a 114px
/// box (padding 6px), Cualquier fecha 98.1 in 133, Español 49.2 in
/// 82 (padding 5px), 25 at 15.2 in 58 (padding 5px 10px) — a 22.5px
/// allowance beyond padding in each case. The 48px floor is on the
/// TOTAL box, not the body.
fn select_body_width(longest: f32, pad_h: f32, inner: f32) -> f32 {
    let floor = (48.0 - pad_h).max(0.0);
    (longest + 22.5).clamp(floor, inner.max(floor))
}

fn estimate_node_width(p: &egui::Painter, w: &WidgetDef, avail_w: f32) -> f32 {
    let st = BoxStyle::parse(&w.style);
    let pad_h = st.pad_l + st.pad_r;
    let inner = (avail_w - pad_h).max(0.0);
    if let Some(width) = st.width {
        let mut wd = width.resolve(avail_w).max(0.0);
        if let Some(minw) = st.min_w { wd = wd.max(minw.resolve(avail_w)); }
        if let Some(maxw) = st.max_w { wd = wd.min(maxw.resolve(avail_w)); }
        return wd;
    }
    let kind = if is_layout_kind(&w.kind) || !w.children.is_empty() {
        effective_layout_kind(w)
    } else { w.kind.as_str() };
    let body = match kind {
        "heading" | "title" | "paragraph" | "subtitle" | "muted" | "caption" => {
            if st.ellipsis && (!w.action.is_empty() || !w.from_slot.is_empty()) {
                // Dynamic one-line text (status): its content width is the
                // live value, not the short fallback label; claim the row
                // and let flex shrink cut it like the web ellipsis does.
                inner
            } else if w.label.is_empty() {
                // Empty dynamic text: reserve a value-sized slot, not
                // the whole row, or it starves grow siblings (the
                // process search field collapsed to zero width).
                if !w.action.is_empty() { inner.min(160.0) } else { 0.0 }
            } else {
                let heading = matches!(kind, "heading" | "title");
                let fs = st.font_size.unwrap_or(if heading { 16.0 } else { 12.0 });
                let mut font = if st.mono.unwrap_or(false) { mono(fs) } else { sans(fs) };
                if st.bold {
                    font = egui::FontId::new(fs, egui::FontFamily::Name("bold".into()));
                }
                text_width(p, &w.label, font, 0.0)
            }
        }
        "button" => {
            // Padding is added once by the caller (pad_h); adding it
            // here too widened every padded button by its full padding
            // (Reconectar/Dormir/Despertar pushed Madrid/search right
            // and compressed the slider). 16 is only the no-padding
            // fallback.
            let label = if w.label.is_empty() { &w.action } else { &w.label };
            let fs = st.font_size.unwrap_or(11.0);
            let content_w = if w.label_segments.is_empty() {
                text_width(p, label, button_font(&st, fs), 0.0)
            } else {
                label_segments_width(p, &w.label_segments, fs,
                                     st.mono.unwrap_or(true))
            };
            content_w + if pad_h > 0.0 { 2.0 } else { 16.0 }
        }
        "icon_button" | "iconbutton" | "icon" => 28.0,
        "field" | "text_entry" => {
            // Sized by its placeholder like the web input, not a stub.
            // Padding joins once via pad_h below.
            let text = if w.placeholder.is_empty() { &w.label } else { &w.placeholder };
            (text_width(p, text, sans(st.font_size.unwrap_or(12.0)), 0.0)
                + if pad_h > 0.0 { 2.0 } else { 18.0 })
                .clamp(60.0, 220.0)
        }
        "audio_time" => 56.0,
        "dot" => 14.0,
        "image_grid" => inner,
        "media_list" => inner,
        "terminal_live" => inner,
        "file_list" => inner,
        "qr" => inner,
        "image_editor" => inner,
        "array_editor" => inner,
        "image_viewer" => inner,
        "canvas" => inner,
        "input" => inner,
        "badge" | "status" | "alert" | "notice" => {
            if w.label.is_empty() { inner } else {
                text_width(p, &w.label,
                           sans(st.font_size.unwrap_or(10.0)), 0.0)
                    + if pad_h > 0.0 { 0.0 } else { 16.0 }
            }
        }
        "bar" | "gauge" => inner,
        "spacer" => 0.0,
        "divider" => inner,
        // Containers measure their content: claiming the whole row
        // starved spacers (geo search never reached the right edge).
        "row" => {
            let gap = st.gap.unwrap_or(6.0);
            let sum: f32 = w.children.iter()
                .map(|c| estimate_node_width(p, c, avail_w)).sum();
            sum + gap * w.children.len().saturating_sub(1) as f32
        }
        "column" | "section" | "card" | "center" | "details" => {
            w.children.iter()
                .map(|c| estimate_node_width(p, c, avail_w))
                .fold(0.0f32, f32::max)
        }
        "grid" | "tabs" |
        "tiles" | "cards" | "chips" | "tags" | "list" | "table" |
        "kv" | "progress" | "chart" | "terminal" | "image" | "form" |
        "lines" | "vector" | "edges" | "data_table" |
        "textarea" | "slider" | "range" => inner,
        // Web select width follows its longest option (+chevron), it
        // does not claim the row unless flex-grow says so.
        "dropdown" | "select" | "choice" => {
            if st.grow > 0.0 { inner } else {
                let fs = st.font_size.unwrap_or(12.0);
                // Measure with the face that paints (mono selects
                // measured as sans came out the wrong width), at CSS
                // advance width: the snapped egui layout of a single
                // word (Documentos) is ~2px off Chrome's advance sum,
                // which is the whole buscador width error.
                let font = if st.mono.unwrap_or(true) { mono(fs) }
                           else { sans(fs) };
                let longest = w.options.iter()
                    .map(|(label, _)| css_advance_width(p, label, font.clone()))
                    .fold(css_advance_width(p, &w.label, font.clone()), f32::max);
                select_body_width(longest, pad_h, inner)
            }
        }
        // A checkbox is its box plus its label; claiming the whole row
        // starved the sibling text label to zero width.
        "checkbox" | "toggle" | "switch" => {
            // 13px browser box (+4px label gap); a toggle is 32px.
            // Claiming 22px for a bare box pushed the sibling label
            // text ~9px right of the web position.
            let control = if kind == "checkbox" { 13.0 } else { 32.0 };
            control + if w.label.is_empty() { 0.0 } else {
                4.0 + text_width(p, &w.label, sans(st.font_size.unwrap_or(12.0)), 0.0)
            }
        }
        _ => {
            if w.label.is_empty() { inner } else {
                text_width(p, &w.label, sans(12.0), 0.0)
            }
        }
    };
    let mut out = (body + pad_h).max(0.0);
    if let Some(minw) = st.min_w { out = out.max(minw.resolve(avail_w)); }
    if let Some(maxw) = st.max_w { out = out.min(maxw.resolve(avail_w)); }
    out
}

/// Options for a dynamic `<select>`: rows from the action value,
/// label/value from the converter's option templates.
fn dynamic_select_options(value: &serde_json::Value, w: &WidgetDef)
    -> Vec<(String, serde_json::Value)> {
    let rows = data_array(value, &w.data_key, &w.style).unwrap_or_default();
    let label_tmpl = sty_val(&w.style, &["option_label_template"])
        .and_then(|x| x.as_str()).unwrap_or("{name}");
    let value_field = sty_val(&w.style, &["option_value_field"])
        .and_then(|x| x.as_str()).unwrap_or("");
    let value_tmpl = sty_val(&w.style, &["option_value_template"])
        .and_then(|x| x.as_str()).unwrap_or("");
    rows.iter().map(|row| {
        let label = apply_item_template(label_tmpl, row);
        let val = if !value_field.is_empty() {
            resolve_path(row, value_field).cloned()
                .unwrap_or(serde_json::Value::Null)
        } else if !value_tmpl.is_empty() {
            serde_json::Value::String(apply_item_template(value_tmpl, row))
        } else if row.is_string() {
            row.clone()
        } else {
            resolve_path(row, "id").cloned()
                .unwrap_or_else(|| serde_json::Value::String(label.clone()))
        };
        (label, val)
    }).collect()
}

fn add_font(fonts: &mut egui::FontDefinitions, key: &str,
            candidates: &[&str], family: egui::FontFamily, pos: usize) -> bool {
    for path in candidates {
        if let Ok(bytes) = std::fs::read(path) {
            fonts.font_data.insert(key.to_string(),
                std::sync::Arc::new(egui::FontData::from_owned(bytes)));
            let list = fonts.families.entry(family).or_default();
            let at = pos.min(list.len());
            list.insert(at, key.to_string());
            return true;
        }
    }
    false
}

fn configure_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    // Web stack is Inter/'Segoe UI'/system-ui; on Linux that resolves
    // to Noto Sans. DejaVu Sans is ~8% wider and wraps lines the web
    // keeps whole (actualizador apt note), so it is the last resort.
    add_font(&mut fonts, "SegoeUI", &[
        r"C:\Windows\Fonts\segoeui.ttf",
        "/usr/share/fonts/truetype/msttcorefonts/segoeui.ttf",
        "/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf",
        "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
    ], egui::FontFamily::Proportional, 0);
    // Web CSS prefers Cascadia Code before Consolas.
    add_font(&mut fonts, "CascadiaCode", &[
        r"C:\Windows\Fonts\CascadiaCode.ttf",
        r"C:\Windows\Fonts\CascadiaMono.ttf",
        r"C:\Windows\Fonts\consola.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf",
    ], egui::FontFamily::Monospace, 0);
    // Terminal face: the xterm stack (Caskaydia/Cascadia/Consolas/
    // Courier/monospace). On Linux egui rasterises DejaVu Sans Mono
    // much heavier than Chrome's hinted/subpixel rendering of the
    // same face, so the prompt read bold; Noto Sans Mono has the
    // same 0.6em advance; its Light weight lands at the web's ink
    // coverage once egui's unhinted rasteriser is done with it. The
    // generic mono family stays behind it for glyph fallback.
    let terminal_family = egui::FontFamily::Name("terminal".into());
    add_font(&mut fonts, "TerminalMono", &[
        r"C:\Windows\Fonts\CascadiaCode.ttf",
        r"C:\Windows\Fonts\CascadiaMono.ttf",
        r"C:\Windows\Fonts\consola.ttf",
        r"C:\Windows\Fonts\cour.ttf",
        "/usr/share/fonts/truetype/noto/NotoSansMono-Light.ttf",
        "/usr/share/fonts/truetype/noto/NotoSansMono-Regular.ttf",
        "/usr/share/fonts/truetype/liberation/LiberationMono-Regular.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf",
    ], terminal_family.clone(), 0);
    let mono_fallback = fonts.families.get(&egui::FontFamily::Monospace)
        .cloned().unwrap_or_default();
    fonts.families.entry(terminal_family).or_default()
        .extend(mono_fallback);
    // Symbol fallback: arrows and misc glyphs (↑ ↓ ✕ ↻) the main face
    // may lack, instead of tofu boxes, in the order fontconfig
    // resolves them for Chrome on Linux: DejaVu Sans first (⌘ U+2318,
    // ✕ U+2715, ☀, ⚙, ↻ — Symbols2's ⌘/✕ are larger and heavier, so
    // command_palette's icons read brighter than web), then Noto
    // Sans Symbols2 for the text-presentation pictographs DejaVu
    // lacks (🌤 U+1F324, 🗓 U+1F5D3), then Noto Sans Symbols.
    // add_font loads the first existing candidate only, so each
    // fallback face gets its own slot, in web-resolution order.
    // Slots sit right behind the primary face: egui's bundled
    // defaults otherwise win glyphs like ↻ with a larger outline
    // than the DejaVu face Chrome resolves on Linux.
    add_font(&mut fonts, "SymbolFallback", &[
        r"C:\Windows\Fonts\seguisym.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
    ], egui::FontFamily::Proportional, 1);
    add_font(&mut fonts, "SymbolFallback2", &[
        "/usr/share/fonts/truetype/noto/NotoSansSymbols2-Regular.ttf",
    ], egui::FontFamily::Proportional, 2);
    add_font(&mut fonts, "SymbolFallback3", &[
        "/usr/share/fonts/truetype/noto/NotoSansSymbols-Regular.ttf",
    ], egui::FontFamily::Proportional, 3);
    // Bold text: a real bold face, falling back to the regular family.
    let bold_family = egui::FontFamily::Name("bold".into());
    add_font(&mut fonts, "SegoeUIBold", &[
        r"C:\Windows\Fonts\segoeuib.ttf",
        "/usr/share/fonts/truetype/msttcorefonts/segoeuib.ttf",
        "/usr/share/fonts/truetype/noto/NotoSans-Bold.ttf",
        "/usr/share/fonts/truetype/liberation/LiberationSans-Bold.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
    ], bold_family.clone(), 0);
    let regular = fonts.families.get(&egui::FontFamily::Proportional)
        .cloned().unwrap_or_default();
    fonts.families.entry(bold_family).or_default().extend(regular);
    ctx.set_fonts(fonts);
}

/// CSS advance width of a string: measure at 4x and divide, so
/// epaint's whole-pixel cursor snapping (which drifts a 13px layout
/// by up to ~2px) shrinks below a quarter pixel. Select intrinsic
/// width follows Chrome's advance sum, not the snapped layout.
fn css_advance_width(p: &egui::Painter, s: &str, font: egui::FontId) -> f32 {
    if s.is_empty() || emoji::has_color_emoji(s) {
        return text_width(p, s, font, 0.0);
    }
    let scaled = egui::FontId::new(font.size * 4.0, font.family);
    p.layout_no_wrap(s.to_string(), scaled, egui::Color32::WHITE)
        .size().x / 4.0
}

fn text_width(p: &egui::Painter, s: &str, font: egui::FontId, spacing: f32) -> f32 {
    // Colour emoji paint at 1.3em (draw_rich_text); measuring the
    // monochrome glyph made rows clip the last character. Text-
    // presentation symbols (☀/🌤/🗓) measure as plain glyphs.
    if emoji::has_color_emoji(s) {
        let em = font.size * 1.3;
        return emoji::split_color_emoji(s).iter().map(|seg| match seg {
            emoji::Segment::Emoji(_) => em,
            emoji::Segment::Text(t) =>
                text_width(p, t, font.clone(), spacing),
        }).sum();
    }
    // Multi-word strings are summed per word: epaint snaps its layout
    // cursor to a whole pixel after every glyph, so one long layout's
    // width drifts from the CSS advance sum by up to ~2% (dictado's
    // 13px paragraph measured 727px with a trailing "se" the web
    // wraps; true advance 745px in a 730px box). Per-word measurement
    // resets the snapping each word and lands within ~1% of the CSS
    // sum, so allocation and wrap points match the web. Allocation
    // and wrap must use the same measure or a one-line row paragraph
    // allocated by the old width wraps and ellipsizes itself. But
    // the drift inverts at small sizes: at 10px the snapped whole
    // layout paints wider than the per-word sum, so a right-aligned
    // counts line allocated by the sum clipped its last glyph at
    // the card edge. Take the wider of the CSS estimate and the
    // painted layout; wrap still accumulates per word, so wrap
    // points keep matching the web.
    let words: Vec<&str> = s.split_whitespace().collect();
    if words.len() > 1 && !s.contains('\n') {
        let space_w = p.layout_no_wrap(" ".to_string(), font.clone(),
                                       egui::Color32::WHITE).size().x;
        let sum: f32 = words.iter().map(|w| {
            p.layout_no_wrap(w.to_string(), font.clone(),
                             egui::Color32::WHITE).size().x
        }).sum();
        let css = sum + space_w * (words.len() - 1) as f32;
        let painted = p.layout_no_wrap(s.to_string(), font.clone(),
                                       egui::Color32::WHITE).size().x;
        return css.max(painted)
            + spacing * s.chars().count().saturating_sub(1) as f32;
    }
    let g = p.layout_no_wrap(s.to_string(), font, egui::Color32::WHITE);
    g.size().x + spacing * s.chars().count().saturating_sub(1) as f32
}

/// Collapse newlines/runs of whitespace so a value fits a single row.
fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Single-line text trimmed with an ellipsis to fit `max_width`.
fn fit_text(p: &egui::Painter, text: &str, font: &egui::FontId,
            max_width: f32) -> String {
    fit_line_raw(p, &one_line(text), font, max_width)
}

/// Same but keeps the line's own spacing (terminal output).
fn fit_line_raw(p: &egui::Painter, text: &str, font: &egui::FontId,
                max_width: f32) -> String {
    if max_width <= 0.0 { return String::new(); }
    if text_width(p, text, font.clone(), 0.0) <= max_width {
        return text.to_string();
    }
    let ell = "\u{2026}";
    let mut out = String::new();
    for ch in text.chars() {
        let mut cand = out.clone();
        cand.push(ch);
        if text_width(p, &format!("{cand}{ell}"), font.clone(), 0.0) > max_width {
            break;
        }
        out = cand;
    }
    if out.is_empty() { ell.to_string() } else { format!("{out}{ell}") }
}

/// Same as `fit_text` but with CSS letter-spacing in the width budget.
fn fit_spaced(p: &egui::Painter, text: &str, font: &egui::FontId,
              spacing: f32, max_width: f32) -> String {
    let flat = one_line(text);
    if max_width <= 0.0 { return String::new(); }
    if text_width(p, &flat, font.clone(), spacing) <= max_width {
        return flat;
    }
    let ell = "\u{2026}";
    let mut out = String::new();
    for ch in flat.chars() {
        let mut cand = out.clone();
        cand.push(ch);
        if text_width(p, &format!("{cand}{ell}"), font.clone(), spacing)
            > max_width {
            break;
        }
        out = cand;
    }
    if out.is_empty() { ell.to_string() } else { format!("{out}{ell}") }
}

fn split_long_word(p: &egui::Painter, word: &str, font: &egui::FontId,
                   max_width: f32) -> Vec<String> {
    let mut chunks = Vec::new();
    let mut cur = String::new();
    for ch in word.chars() {
        let mut test = cur.clone();
        test.push(ch);
        if !cur.is_empty()
            && text_width(p, &test, font.clone(), 0.0) > max_width {
            chunks.push(std::mem::take(&mut cur));
            cur.push(ch);
        } else {
            cur = test;
        }
    }
    if !cur.is_empty() { chunks.push(cur); }
    chunks
}

/// Word-wrap measured against the real font so narrow cards never clip
/// mid-word; the last kept line gets an ellipsis when text is cut.
///
/// Candidate widths accumulate per word (see text_width for why a
/// single long layout measurement drifts from the CSS advance sum).
fn wrap_text_px(p: &egui::Painter, text: &str, font: &egui::FontId,
                max_width: f32, max_lines: usize) -> Vec<String> {
    if max_width <= 1.0 || max_lines == 0 {
        return Vec::new();
    }
    let space_w = text_width(p, " ", font.clone(), 0.0);
    let mut lines: Vec<String> = Vec::new();
    for raw in text.split('\n') {
        let mut cur = String::new();
        let mut cur_w = 0.0f32;
        for word in raw.split_whitespace() {
            let word_w = text_width(p, word, font.clone(), 0.0);
            let candidate_w = if cur.is_empty() {
                word_w
            } else {
                cur_w + space_w + word_w
            };
            if candidate_w <= max_width {
                if !cur.is_empty() {
                    cur.push(' ');
                }
                cur.push_str(word);
                cur_w = candidate_w;
                continue;
            }
            if !cur.is_empty() {
                lines.push(std::mem::take(&mut cur));
                cur_w = 0.0;
            }
            let chunks = split_long_word(p, word, font, max_width);
            if let Some((last, rest)) = chunks.split_last() {
                lines.extend(rest.iter().cloned());
                cur = last.clone();
                cur_w = text_width(p, &cur, font.clone(), 0.0);
            }
        }
        lines.push(cur);
    }
    if lines.is_empty() { lines.push(String::new()); }
    if lines.len() > max_lines {
        lines.truncate(max_lines);
        if let Some(last) = lines.last_mut() {
            let ell = "\u{2026}";
            let ell_w = text_width(p, ell, font.clone(), 0.0);
            *last = fit_text(p, last, font, (max_width - ell_w).max(1.0));
            if !last.ends_with(ell) { last.push_str(ell); }
        }
    }
    lines
}

/// One `.list-item` row: key left, value right, both ellipsized to their
/// own measured budget so long values can never collide with the key.
fn draw_kv_row(p: &egui::Painter, inner: egui::Rect, y: f32,
               key: &str, value: &str,
               key_font: egui::FontId, val_font: egui::FontId) {
    let key_flat = one_line(key);
    let val_flat = one_line(value);
    if key_flat.is_empty() {
        let txt = fit_text(p, &val_flat, &val_font, inner.width());
        p.text(egui::pos2(inner.min.x, y), egui::Align2::LEFT_TOP,
               &txt, val_font, ACCENT_CYAN);
        return;
    }
    let key_max = if val_flat.is_empty() {
        inner.width()
    } else {
        inner.width() * 0.45
    };
    let key_txt = fit_text(p, &key_flat, &key_font, key_max);
    let key_w = text_width(p, &key_txt, key_font.clone(), 0.0);
    p.text(egui::pos2(inner.min.x, y), egui::Align2::LEFT_TOP,
           &key_txt, key_font, TEXT_SECONDARY);
    if val_flat.is_empty() { return; }
    let val_max = (inner.width() - key_w - 8.0).max(0.0);
    let val_txt = fit_text(p, &val_flat, &val_font, val_max);
    p.text(egui::pos2(inner.max.x, y), egui::Align2::RIGHT_TOP,
           &val_txt, val_font, ACCENT_CYAN);
}

/// Paint key/value rows inside `inner`, reserving space for a "+N more"
/// line when rows are cut so the indicator never overlaps a row.
fn paint_kv_rows(p: &egui::Painter, inner: egui::Rect, y: f32,
                 rows: &[(String, String)],
                 key_font: egui::FontId, val_font: egui::FontId,
                 step: f32, row_h: f32, separators: bool) -> f32 {
    let more_h = 15.0f32;
    let total = rows.len();
    let mut yy = y;
    let mut drawn = 0usize;
    while drawn < total {
        let remaining = total - drawn;
        let reserve = if remaining > 1 { more_h } else { 0.0 };
        if yy + row_h > inner.max.y - reserve {
            break;
        }
        let (label, val) = &rows[drawn];
        draw_kv_row(p, inner, yy, label, val,
                    key_font.clone(), val_font.clone());
        if separators {
            p.line_segment(
                [egui::pos2(inner.min.x, yy + 16.0),
                 egui::pos2(inner.max.x, yy + 16.0)],
                egui::Stroke::new(1.0_f32, alpha(ACCENT_CYAN, 13)));
        }
        yy += step;
        drawn += 1;
    }
    if drawn < total && yy + 11.0 <= inner.max.y {
        p.text(egui::pos2(inner.min.x, yy),
               egui::Align2::LEFT_TOP,
               format!("+{} more", total - drawn),
               mono(10.0), TEXT_SECONDARY);
        yy += more_h;
    }
    yy
}

/// Badge label and status from any declared value shape, so a custom-JS
/// extension that returns a data object never falls back to a bare "--".
fn badge_payload(v: Option<&serde_json::Value>, loading: bool)
                 -> (String, String) {
    match v {
        Some(serde_json::Value::Object(obj)) => {
            let mut status = obj.get("status").and_then(|s| s.as_str())
                .unwrap_or("warn").to_string();
            if !obj.contains_key("status") {
                if let Some(ok) = obj.get("all_pass").and_then(|b| b.as_bool()) {
                    status = if ok { "ok".into() } else { "error".into() };
                }
            }
            let text = obj.get("text").and_then(|s| s.as_str())
                .or_else(|| obj.get("label").and_then(|s| s.as_str()))
                .or_else(|| obj.get("status").and_then(|s| s.as_str()))
                .or_else(|| obj.get("summary").and_then(|s| s.as_str()))
                .map(|s| s.to_string())
                .unwrap_or_else(|| {
                    let parts: Vec<String> = obj.iter()
                        .filter(|(_, v)| !v.is_object() && !v.is_array()
                            && !v.is_null())
                        .take(3)
                        .map(|(k, v)| format!("{k}={}", scalar_text(v)))
                        .collect();
                    if parts.is_empty() { "--".into() } else { parts.join(" \u{00b7} ") }
                });
            (status, text)
        }
        Some(v) => ("warn".into(), scalar_text(v)),
        None => ("warn".into(),
                 if loading { "Loading...".into() } else { "(no data)".into() }),
    }
}

/// Label left and wrapped value right for card meta rows.
fn draw_meta_row(p: &egui::Painter, inner: egui::Rect, y: f32,
                 label: &str, value: &str) -> f32 {
    let font = mono(10.0);
    let key_w = text_width(p, label, font.clone(), 0.0);
    let avail = (inner.width() - key_w - 8.0).max(20.0);
    let lines = wrap_text_px(p, value, &font, avail, 3);
    p.text(egui::pos2(inner.min.x, y), egui::Align2::LEFT_TOP,
           label, font.clone(), TEXT_SECONDARY);
    let mut yy = y;
    for line in &lines {
        p.text(egui::pos2(inner.max.x, yy), egui::Align2::RIGHT_TOP,
               line, font.clone(), ACCENT_CYAN);
        yy += 13.0;
    }
    yy + 2.0
}

/// Draw text with CSS letter-spacing, left edge at `pos` (top-left).
fn draw_spaced(p: &egui::Painter, mut pos: egui::Pos2, s: &str,
               font: egui::FontId, color: egui::Color32, spacing: f32) {
    for ch in s.chars() {
        let g = p.layout_no_wrap(ch.to_string(), font.clone(), color);
        let w = g.size().x;
        p.galley(pos, g, color);
        pos.x += w + spacing;
    }
}

/// .widget-header: 9px mono, uppercase, letter-spacing 1.5px, --text-muted.
fn card_header(p: &egui::Painter, rect: egui::Rect, title: &str) {
    draw_spaced(p, rect.min + egui::vec2(10.0, 9.0), title,
                mono(9.0), TEXT_MUTED, 1.5);
}

/// Card surface: --bg-widget, 1px border rgba(cyan,0.1), radius-md 4px,
/// 8px corner tick top-left (components.css .widget::before).
fn paint_card(p: &egui::Painter, rect: egui::Rect, hovered: bool) {
    if hovered {
        // --shadow-md: 0 4px 16px rgba(0,80,255,0.15)
        for i in 1..=4 {
            let r = rect.translate(egui::vec2(0.0, i as f32)).expand(i as f32 * 1.5);
            p.rect_filled(r, 4.0, alpha(egui::Color32::from_rgb(0, 80, 255), 10));
        }
    }
    p.rect_filled(rect, 4.0, BG_WIDGET);
    p.rect_stroke(rect, 4.0, egui::Stroke::new(1.0_f32, widget_border(hovered)),
                  egui::StrokeKind::Inside);
    let tick = alpha(ACCENT_CYAN, 51);
    p.line_segment([rect.min, rect.min + egui::vec2(8.0, 0.0)],
                   egui::Stroke::new(1.0_f32, tick));
    p.line_segment([rect.min, rect.min + egui::vec2(0.0, 8.0)],
                   egui::Stroke::new(1.0_f32, tick));
}

// ---- exact feather icons (feather.rs, generated table) ----
// The handful of icons the chrome itself paints; scene/extension icons
// go through feather::normalize + feather::draw by name so every feather
// name works, not just these.
#[derive(Clone, Copy, PartialEq)]
enum Icon { Plus, Package, Refresh, Gear, Minus, File, Upload, Download,
            Folder, Lock, Target, Bolt, Monitor, Circle, X, Expand, Home,
            Terminal, Camera, Trash, Eye, Edit, Layers, Activity }

impl Icon {
    fn name(self) -> &'static str {
        match self {
            Icon::Plus => "plus",
            Icon::Package => "package",
            Icon::Refresh => "refresh-cw",
            Icon::Gear => "settings",
            Icon::Minus => "minus",
            Icon::File => "file",
            Icon::Upload => "upload",
            Icon::Download => "download",
            Icon::Folder => "folder",
            Icon::Lock => "lock",
            Icon::Target => "target",
            Icon::Bolt => "zap",
            Icon::Monitor => "monitor",
            Icon::Circle => "circle",
            Icon::X => "x",
            Icon::Expand => "maximize-2",
            Icon::Home => "home",
            Icon::Terminal => "terminal",
            Icon::Camera => "camera",
            Icon::Trash => "trash-2",
            Icon::Eye => "eye",
            Icon::Edit => "edit",
            Icon::Layers => "layers",
            Icon::Activity => "activity",
        }
    }
}

fn draw_icon(p: &egui::Painter, icon: Icon, c: egui::Pos2, size: f32,
             color: egui::Color32) {
    feather::draw(p, icon.name(), c, size, color);
}

/// Scene label -> feather name. Unknown labels (the migrated default
/// scene carries an emoji) fall back to `file`, exactly like
/// renderSceneBar in 01-scenes.js.
fn scene_icon_name(label: &str) -> String {
    feather::normalize(label).unwrap_or_else(|| "file".to_string())
}

/// Extension icon -> feather name, with the category fallback of
/// renderExtIconHtml (02-layout.js). Image-path icons return None here;
/// the generic card paints those from the host bytes instead.
fn ext_icon_name(ext: &Extension) -> String {
    feather::normalize(&ext.icon)
        .unwrap_or_else(|| feather::category_fallback(&ext.category).to_string())
}

/// .widget-btn: padding 8px, rgba(cyan,0.06) fill, 1px rgba(cyan,0.15)
/// border, radius-sm 2px, cyan 11px mono uppercase letter-spacing 1px;
/// hover fill 0.15, border cyan, glow shadow.
fn widget_button(ui: &mut egui::Ui, rect: egui::Rect, label: &str,
                 id: &str) -> bool {
    widget_button_resp(ui, rect, label, id).clicked()
}

fn widget_button_resp(ui: &mut egui::Ui, rect: egui::Rect, label: &str,
                      id: &str) -> egui::Response {
    let resp = ui.interact(rect, egui::Id::new(id), egui::Sense::click());
    let p = ui.painter();
    let clip = p.with_clip_rect(rect.expand(6.0));
    let (fill, border) = if resp.hovered() || resp.is_pointer_button_down_on() {
        for i in 1..=3 {
            clip.rect_filled(rect.expand(i as f32 * 2.0), 2.0,
                             alpha(ACCENT_CYAN, 14));
        }
        (alpha(ACCENT_CYAN, 38), ACCENT_CYAN)
    } else {
        (alpha(ACCENT_CYAN, 15), alpha(ACCENT_CYAN, 38))
    };
    clip.rect_filled(rect, 2.0, fill);
    clip.rect_stroke(rect, 2.0, egui::Stroke::new(1.0_f32, border),
                     egui::StrokeKind::Inside);
    let font = mono(11.0);
    let label = fit_spaced(p, label, &font, 1.0, (rect.width() - 10.0).max(0.0));
    let w = text_width(p, &label, font.clone(), 1.0);
    let x = (rect.center().x - w / 2.0).max(rect.min.x + 4.0);
    draw_spaced(&clip, egui::pos2(x, rect.center().y - 7.0),
                &label, font, ACCENT_CYAN, 1.0);
    resp
}

/// .topbar-reload / .scene-btn: 28-32px square, border, radius 4/2px.
/// Where an icon button sits; colours follow the CSS `color` of each site:
/// .topbar-reload cyan always, .scene-btn text-primary / active cyan,
/// .scene-btn-add text-muted / hover green, card gears text-secondary /
/// hover cyan, .ms-iconbtn near-white / hover #4fc3f7.
#[derive(Clone, Copy, PartialEq)]
enum IconStyle { Topbar, Scene, SceneAdd, Card, Meta }

fn icon_button(ui: &mut egui::Ui, rect: egui::Rect, icon: Icon, id: &str,
               active: bool, style: IconStyle) -> egui::Response {
    icon_button_name(ui, rect, icon.name(), id, active, style, None)
}

/// Same button painted with any feather name, or with a host image
/// texture (.scene-btn-img: 20px, cover, radius 2px) when the scene has
/// an uploaded image. Returns the Response so callers can take the
/// right-click (scene context menu) as well as the click.
fn icon_button_name(ui: &mut egui::Ui, rect: egui::Rect, icon_name: &str,
                    id: &str, active: bool, style: IconStyle,
                    image: Option<&egui::TextureHandle>) -> egui::Response {
    let resp = ui.interact(rect, egui::Id::new(id), egui::Sense::click());
    let p = ui.painter();
    let hovered = resp.hovered();
    if active {
        // .scene-btn.active: fill rgba(cyan,0.25), glow, underline bar
        for i in 1..=3 {
            p.rect_filled(rect.expand(i as f32 * 2.0), 2.0, alpha(ACCENT_CYAN, 18));
        }
        p.rect_filled(rect, 2.0, alpha(ACCENT_CYAN, 64));
        p.rect_stroke(rect, 2.0, egui::Stroke::new(1.0_f32, ACCENT_CYAN),
                      egui::StrokeKind::Inside);
        let bar = egui::Rect::from_min_max(
            egui::pos2(rect.min.x + 4.0, rect.max.y - 2.0),
            egui::pos2(rect.max.x - 4.0, rect.max.y));
        p.rect_filled(bar, 1.0, ACCENT_CYAN);
    } else {
        if hovered {
            let fill = match style {
                IconStyle::Topbar => alpha(ACCENT_CYAN, 38),
                IconStyle::Scene => alpha(ACCENT_CYAN, 20),
                IconStyle::SceneAdd => alpha(
                    egui::Color32::from_rgb(0x00, 0xe6, 0x76), 20),
                _ => alpha(ACCENT_CYAN, 20),
            };
            p.rect_filled(rect, 2.0, fill);
        }
        let border = match style {
            IconStyle::Topbar => if hovered { ACCENT_CYAN }
                                 else { alpha(ACCENT_CYAN, 51) },
            IconStyle::Scene => if hovered { ACCENT_CYAN } else { BORDER_COLOR },
            IconStyle::SceneAdd => if hovered {
                egui::Color32::from_rgb(0x00, 0xe6, 0x76) } else { BORDER_COLOR },
            _ => if hovered { ACCENT_CYAN } else { alpha(ACCENT_CYAN, 51) },
        };
        if style == IconStyle::SceneAdd {
            // dashed border, .scene-btn-add
            let mut x = rect.min.x;
            while x < rect.max.x {
                let x2 = (x + 4.0).min(rect.max.x);
                p.line_segment([egui::pos2(x, rect.min.y), egui::pos2(x2, rect.min.y)],
                               egui::Stroke::new(1.0_f32, BORDER_COLOR));
                p.line_segment([egui::pos2(x, rect.max.y), egui::pos2(x2, rect.max.y)],
                               egui::Stroke::new(1.0_f32, BORDER_COLOR));
                x += 7.0;
            }
            let mut y = rect.min.y;
            while y < rect.max.y {
                let y2 = (y + 4.0).min(rect.max.y);
                p.line_segment([egui::pos2(rect.min.x, y), egui::pos2(rect.min.x, y2)],
                               egui::Stroke::new(1.0_f32, BORDER_COLOR));
                p.line_segment([egui::pos2(rect.max.x, y), egui::pos2(rect.max.x, y2)],
                               egui::Stroke::new(1.0_f32, BORDER_COLOR));
                y += 7.0;
            }
        } else {
            p.rect_stroke(rect, 4.0, egui::Stroke::new(1.0_f32, border),
                          egui::StrokeKind::Inside);
        }
    }
    let color = match style {
        IconStyle::Topbar => ACCENT_CYAN,
        IconStyle::Scene => if active { ACCENT_CYAN } else { TEXT_PRIMARY },
        IconStyle::SceneAdd => if hovered {
            egui::Color32::from_rgb(0x00, 0xe6, 0x76) } else { TEXT_MUTED },
        IconStyle::Card => if hovered { ACCENT_CYAN } else { TEXT_SECONDARY },
        IconStyle::Meta => if hovered {
            egui::Color32::from_rgb(0x4f, 0xc3, 0xf7) }
            else { egui::Color32::from_rgba_unmultiplied(255, 255, 255, 235) },
    };
    let icon_size = match style {
        IconStyle::Scene | IconStyle::SceneAdd => 18.0,
        _ => 16.0,
    };
    if let Some(tex) = image {
        // .scene-btn-img 20x20 object-fit cover: centre-crop via UV.
        let img_rect = egui::Rect::from_center_size(
            rect.center(), egui::vec2(20.0, 20.0));
        let [tw, th] = tex.size();
        let (mut u0, mut v0, mut u1, mut v1) = (0.0, 0.0, 1.0, 1.0);
        if tw > th {
            let crop = (1.0 - th as f32 / tw as f32) / 2.0;
            u0 = crop; u1 = 1.0 - crop;
        } else if th > tw {
            let crop = (1.0 - tw as f32 / th as f32) / 2.0;
            v0 = crop; v1 = 1.0 - crop;
        }
        p.image(tex.id(), img_rect,
                egui::Rect::from_min_max(egui::pos2(u0, v0),
                                         egui::pos2(u1, v1)),
                egui::Color32::WHITE);
    } else {
        feather::draw(p, icon_name, rect.center(), icon_size, color);
    }
    resp
}

/// Inline painted runs in a button label (`Open palette
/// <kbd>Alt+Space</kbd>`): each run measures at its own CSS font,
/// painted runs (bg/border in their style) get their chip box.
fn label_segment_font(st: &BoxStyle, base_fs: f32, base_mono: bool)
    -> egui::FontId {
    let fs = st.font_size.unwrap_or(base_fs);
    let chip = st.bg.is_some() || st.border.is_some();
    // <kbd>/<code> keep the UA mono face unless CSS says otherwise.
    let mono_face = st.mono.unwrap_or(chip || base_mono);
    if st.bold {
        egui::FontId::new(fs, egui::FontFamily::Name("bold".into()))
    } else if mono_face { mono(fs) } else { sans(fs) }
}

fn label_segments_width(p: &egui::Painter,
                        segments: &[(String, serde_json::Value)],
                        base_fs: f32, base_mono: bool) -> f32 {
    let mut total = 0.0;
    for (i, (text, style)) in segments.iter().enumerate() {
        if i > 0 { total += 4.0; }
        let st = BoxStyle::parse(style);
        total += text_width(p, text,
                            label_segment_font(&st, base_fs, base_mono), 0.0)
            + st.pad_l + st.pad_r;
    }
    total
}

fn paint_label_segments(p: &egui::Painter, start_x: f32, center_y: f32,
                        segments: &[(String, serde_json::Value)],
                        base_fs: f32, base_mono: bool,
                        fg: egui::Color32, opacity: f32) {
    let mut x = start_x;
    for (i, (text, style)) in segments.iter().enumerate() {
        if i > 0 { x += 4.0; }
        let st = BoxStyle::parse(style);
        let font = label_segment_font(&st, base_fs, base_mono);
        let tw = text_width(p, text, font.clone(), 0.0);
        let chip_w = tw + st.pad_l + st.pad_r;
        if st.bg.is_some() || st.border.is_some() {
            let fs = st.font_size.unwrap_or(base_fs);
            let chip_h = (fs * 1.33 + st.pad_t + st.pad_b)
                .max(fs + 4.0);
            let rect = egui::Rect::from_min_size(
                egui::pos2(x, center_y - chip_h / 2.0),
                egui::vec2(chip_w, chip_h));
            let radius = st.radius.unwrap_or(3.0);
            if let Some(bg) = st.bg {
                p.rect_filled(rect, radius, dim(bg, opacity));
            }
            if let Some(border) = st.border {
                p.rect_stroke(rect, radius,
                    egui::Stroke::new(st.border_w.unwrap_or(1.0),
                                      dim(border, opacity)),
                    egui::StrokeKind::Inside);
            }
        }
        // fg arrives already dimmed by the button painter.
        let color = st.color.map(|c| dim(c, opacity)).unwrap_or(fg);
        p.text(egui::pos2(x + st.pad_l, center_y),
               egui::Align2::LEFT_CENTER, text, font, color);
        x += chip_w;
    }
}

/// Text input styled as .widget-input / reset.css input.
fn text_input(ui: &mut egui::Ui, rect: egui::Rect, text: &mut String,
              hint: &str, password: bool, id: &str) -> egui::Response {
    text_input_styled(ui, rect, text, hint, password, id, None)
}

/// A converted <input> carries its CSS box (bg/border/radius/padding/
/// font, mono:false for the sans UI face); painting every field as
/// mono 11 on BG_PRIMARY made buscador's big rounded search box a
/// black square with the placeholder glued to the top. The margin
/// is the CSS padding, so the text sits where the web puts it.
fn text_input_styled(ui: &mut egui::Ui, rect: egui::Rect, text: &mut String,
              hint: &str, password: bool, id: &str,
              st: Option<&BoxStyle>) -> egui::Response {
    text_edit_styled(ui, rect, text, hint, password, id, st, false)
}

/// Same CSS box for a converted <textarea>: painting it as a bare
/// mono TextEdit made command_palette's bordered sans textareas
/// tall black slabs with no border.
fn text_area_styled(ui: &mut egui::Ui, rect: egui::Rect, text: &mut String,
              hint: &str, id: &str,
              st: Option<&BoxStyle>) -> egui::Response {
    text_edit_styled(ui, rect, text, hint, false, id, st, true)
}

/// Rows a multiline edit may ask for inside its allocated CSS box:
/// egui's default is 4 rows whatever the box, so a 52px web textarea
/// (2 rows, 5px padding) painted a ~68px slab over the next row even
/// though layout allocated exactly 52.
fn text_edit_rows(rect_h: f32, margin_v: f32, row_h: f32) -> usize {
    if row_h <= 0.0 { return 1; }
    (((rect_h - margin_v).max(row_h)) / row_h).floor().max(1.0) as usize
}

fn text_edit_styled(ui: &mut egui::Ui, rect: egui::Rect, text: &mut String,
              hint: &str, password: bool, id: &str,
              st: Option<&BoxStyle>, multiline: bool) -> egui::Response {
    // Stable child id: the auto id depends on how many widgets preceded this
    // one, which changes with dynamic content and would drop keyboard focus
    // every frame (fields in dialogs became untypable).
    ui.scope_builder(egui::UiBuilder::new().id_salt(id), |ui| {
        let fs = st.and_then(|st| st.font_size).unwrap_or(11.0);
        // Fields keep the mono theme face; a textarea inherits the
        // sans UI font unless its CSS asks for mono (JSON editors).
        let font = if st.and_then(|st| st.mono).unwrap_or(!multiline) {
            mono(fs)
        } else { sans(fs) };
        let border = st.and_then(|st| st.border).unwrap_or(BORDER_COLOR);
        let border_w = st.and_then(|st| st.border_w).unwrap_or(1.0);
        let radius = egui::CornerRadius::same(
            st.and_then(|st| st.radius).unwrap_or(2.0).round() as u8);
        let v = &mut ui.style_mut().visuals;
        v.extreme_bg_color = st.and_then(|st| st.bg).unwrap_or(BG_PRIMARY);
        for w in [&mut v.widgets.inactive, &mut v.widgets.hovered,
                  &mut v.widgets.active, &mut v.widgets.open] {
            w.corner_radius = radius;
        }
        v.widgets.inactive.bg_stroke = egui::Stroke::new(border_w, border);
        v.widgets.hovered.bg_stroke = egui::Stroke::new(border_w, border);
        // Declared :focus border wins over the theme cyan: a
        // half-alpha cyan (command_palette) or green outline
        // (razer) must not paint full accent.
        v.widgets.active.bg_stroke = egui::Stroke::new(
            st.and_then(|st| st.focus_border_w).unwrap_or(border_w),
            st.and_then(|st| st.focus_border).unwrap_or(ACCENT_CYAN));
        // egui paints a focused TextEdit frame with selection.stroke,
        // not widgets.active: that is where the declared :focus
        // border colour/width must land.
        v.selection.stroke = egui::Stroke::new(
            st.and_then(|st| st.focus_border_w).unwrap_or(1.0),
            st.and_then(|st| st.focus_border).unwrap_or(ACCENT_CYAN));
        ui.style_mut().spacing.button_padding = egui::vec2(8.0, 5.0);
        let margin = egui::Margin {
            left: st.map(|st| st.pad_l).unwrap_or(8.0).round() as i8,
            right: st.map(|st| st.pad_r).unwrap_or(8.0).round() as i8,
            top: st.map(|st| st.pad_t).unwrap_or(5.0).round() as i8,
            bottom: st.map(|st| st.pad_b).unwrap_or(5.0).round() as i8,
        };
        // Explicit id: auto ids clash when generic cards shift layout
        // as values arrive (egui paints the red ID-clash warning).
        let mut edit = if multiline {
            egui::TextEdit::multiline(text)
        } else {
            egui::TextEdit::singleline(text)
        }
            .id_salt(id.to_string())
            .hint_text(egui::RichText::new(hint).font(font.clone())
                       .color(alpha(TEXT_SECONDARY, 160)))
            .font(font.clone())
            .text_color(st.and_then(|st| st.color)
                        .unwrap_or(TEXT_PRIMARY))
            .margin(margin)
            .frame(true);
        if multiline {
            // The allocated rect is the CSS box: ask only for the
            // rows that fit it and fill it exactly (min_size), or
            // egui's 4-row default paints past the box. Clip so a
            // long text cannot paint over the siblings below either;
            // the web box scrolls internally instead.
            let row_h = ui.fonts(|f| f.row_height(&font));
            edit = edit
                .desired_rows(text_edit_rows(
                    rect.height(),
                    (margin.top + margin.bottom) as f32, row_h))
                .min_size(rect.size());
            ui.set_clip_rect(rect);
        }
        if password { edit = edit.password(true); }
        let resp = ui.put(rect, edit);
        // egui paints the focused frame only while the OS window is
        // focused (Response::has_focus); CSS :focus matches either
        // way, and an autofocused filter must show its ring in a
        // headless capture like the web does. Paint the declared
        // focus border ourselves when memory focus is on this edit.
        let memory_focused =
            ui.ctx().memory(|m| m.focused()) == Some(resp.id);
        if memory_focused {
            if let Some(focus_border) = st.and_then(|st| st.focus_border) {
                ui.painter().rect_stroke(
                    rect, radius,
                    egui::Stroke::new(
                        st.and_then(|st| st.focus_border_w)
                            .unwrap_or(border_w),
                        focus_border),
                    egui::StrokeKind::Inside);
            }
        }
        // Declared :focus box-shadow glow: strokes expanding past
        // the box, fading over blur+spread (a spread ring stays
        // solid for its first pixels). Painted after the edit so
        // it rings the border like the web shadow.
        if memory_focused {
            if let Some(glow) = st.and_then(|st| st.focus_glow) {
                let spread = st.map(|st| st.focus_glow_spread).unwrap_or(0.0);
                let blur = st.map(|st| st.focus_glow_blur).unwrap_or(0.0);
                let reach = (spread + blur).ceil().max(1.0) as i32;
                let painter = ui.painter();
                for i in 1..=reach {
                    let d = i as f32;
                    let fade = if d <= spread { 1.0 }
                        else { (1.0 - (d - spread) / blur.max(1.0)).max(0.0) };
                    if fade <= 0.0 { continue; }
                    if glow.a() == 0 { continue; }
                    painter.rect_stroke(
                        rect.expand(d - 0.5),
                        egui::CornerRadius::same(
                            radius.nw.saturating_add(d as u8)),
                        egui::Stroke::new(1.0, dim(glow, fade)),
                        egui::StrokeKind::Outside);
                }
            }
        }
        resp
    }).inner
}

impl eframe::App for App {
    /// QA --click: inject pointer events into the raw input *before*
    /// egui's begin_pass processes them, so hit-testing and widget
    /// handlers run exactly like with a real mouse.
    fn raw_input_hook(&mut self, _ctx: &egui::Context, raw: &mut egui::RawInput) {
        self.inject_steps(raw);
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.flush_chart_history();
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if self.first_frame_ms.is_none() {
            self.first_frame_ms = Some(self.started.elapsed().as_millis());
            eprintln!("FIRST_FRAME_MS={}", self.first_frame_ms.unwrap());
        }
        self.frames += 1;
        self.frame_hash = 0;
        if std::env::var("CF_DEBUG_SHOT").is_ok()
            && (self.frames < 40 || self.frames % 100 == 0) {
            eprintln!("frame {} shot={} connected={}", self.frames,
                      self.screenshot_path.is_some(), self.connected);
        }
        self.drop_handled = false;
        self.autofocus_seen.retain(|k| self.autofocus_painted.contains(k));
        self.autofocus_painted_prev = std::mem::take(&mut self.autofocus_painted);
        let ss = ctx.screen_rect().size();
        self.screen_size = (ss.x, ss.y);
        self.pump(ctx);
        if self.chart_hist_dirty_since
            .map(|t| t.elapsed() >= Duration::from_secs(15))
            .unwrap_or(false) {
            self.flush_chart_history();
        }
        if self.last_poll.elapsed() > Duration::from_secs(2) { self.poll(); }
        // Idle repaint 1 s (clock tick); input events repaint immediately.
        // At 250 ms the software-GL frame cost dominated idle CPU in Xvfb.
        let audio_status = self.audio.state().status;
        let fast_repaint = matches!(audio_status.as_str(), "playing" | "loading")
            || self.simulate_drag.is_some() || self.screenshot_path.is_some()
            || self.sim_i < self.sim_steps.len();
        ctx.request_repaint_after(if fast_repaint {
            Duration::from_millis(if self.screenshot_path.is_some() { 16 } else { 120 })
        } else {
            Duration::from_millis(1000)
        });

        if self.logo.is_none() {
            if let Ok(img) = image::load_from_memory(
                include_bytes!("../assets/logo.png")) {
                let rgba = img.to_rgba8();
                let size = [rgba.width() as usize, rgba.height() as usize];
                let color = egui::ColorImage::from_rgba_unmultiplied(
                    size, rgba.as_raw());
                self.logo = Some(ctx.load_texture("logo", color,
                                                  egui::TextureOptions::LINEAR));
            }
        }

        // Screenshot mode for visual QA / measurement.
        if let Some(path) = &self.screenshot_path {
            let values_pending = self.values.values().any(|v| v.inflight)
                || self.tool_pending || !self.pending.is_empty();
            let wait_ok = self.wait_widget.as_ref()
                .map(|t| self.seen_widgets.contains(t))
                .unwrap_or(true);
            if self.frame_hash == self.last_hash {
                self.stable_frames = self.stable_frames.saturating_add(1);
            } else {
                self.stable_frames = 0;
                self.last_hash = self.frame_hash;
            }
            if std::env::var("CF_DEBUG_SHOT").is_ok() {
                let inflight: Vec<String> = self.values.iter()
                    .filter(|(_, v)| v.inflight).map(|(k, _)| k.clone()).collect();
                eprintln!("shot frames={} host_checked={} values_pending={} \
                           inflight={:?} pending={:?} tool_pending={} wait_ok={}",
                          self.frames, self.host_checked, values_pending,
                          inflight, self.pending, self.tool_pending, wait_ok);
            }
            if (self.frames >= 30 && self.host_checked && !values_pending
                    && self.stable_frames >= 2
                    && wait_ok
                    && self.sim_i >= self.sim_steps.len()
                    && !self.simulate_drag_done
                    && self.simulate_drag.is_none()
                    && (self.sim_steps.is_empty()
                        || self.frames >= 220 + self.sim_steps.len() as u32 * 40
                            + 30)
                    && (self.toolmenu
                            != Some(toolmenu::ToolMenu::Marketplace)
                        || self.marketplace.is_some()
                        || !self.connected))
                || (self.frames >= 60 && self.host_checked
                    && self.simulate_drag_done)
                || (self.frames == 400 && self.sim_steps.is_empty()
                    && self.wait_widget.is_none()) {
                ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(
                    egui::UserData::default()));
            }
            let shot = ctx.input(|i| i.events.iter().find_map(|e| match e {
                egui::Event::Screenshot { image, .. } => Some(image.clone()),
                _ => None,
            }));
            if let Some(img) = shot {
                let [w, h] = img.size;
                let raw: Vec<u8> = img.pixels.iter()
                    .flat_map(|p| [p.r(), p.g(), p.b(), p.a()]).collect();
                if let Some(buf) = image::RgbaImage::from_raw(w as u32, h as u32, raw) {
                    let _ = buf.save(path);
                    eprintln!("SCREENSHOT_SAVED={path}");
                }
                self.flush_chart_history();
                std::process::exit(0);
            }
            if self.frames > 1800 {
                self.flush_chart_history();
                std::process::exit(2);
            }
        }

        let mut style = (*ctx.style()).clone();
        style.visuals = egui::Visuals::dark();
        style.visuals.panel_fill = BG_PRIMARY;
        style.visuals.window_fill = BG_SECONDARY;
        style.visuals.extreme_bg_color = BG_PRIMARY;
        style.visuals.widgets.inactive.bg_fill = BG_TERTIARY;
        style.visuals.widgets.hovered.bg_fill = BG_TERTIARY;
        style.visuals.selection.bg_fill = alpha(ACCENT_CYAN, 90);
        style.spacing.item_spacing = egui::vec2(8.0, 8.0);
        ctx.set_style(style);

        if !self.term_focused
            && (ctx.input(|i| i.modifiers.ctrl && i.key_pressed(egui::Key::K))
                || ctx.input(|i| i.modifiers.alt
                             && i.key_pressed(egui::Key::Space))) {
            self.palette = !self.palette;
        }
        self.term_focused = false;

        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(BG_PRIMARY).inner_margin(0.0))
            .show(ctx, |ui| {
                let full = ui.max_rect();
                self.paint_background(ui.painter(), full);
                let main = egui::Rect::from_min_max(
                    egui::pos2(full.min.x, full.min.y + 40.0), full.max);
                // Z-order (web CSS): cards 11 / overlayable 5 under the
                // topbar 10 in their own grid area; painting the topbar
                // after the dashboard keeps it above any card that
                // overlaps it. The dragged card (9999) paints last,
                // inside dashboard(). Right-click is resolved in
                // dashboard() in one place: the old split (background
                // secondary_clicked on release overwriting the card
                // menu opened on press) showed the empty menu on cards.
                match self.view {
                    View::Dashboard => self.dashboard(ui, main),
                }
                self.topbar(ui, full);
                self.paint_scanlines(ui.painter(), full);
            });

        if self.edit_mode { self.edit_mode_bar(ctx); }
        if self.palette { self.palette_window(ctx); }
        self.toolmenu_window(ctx);
        self.status_pill(ctx);
        self.confirm_install_window(ctx);
        self.context_menu(ctx);
        self.icon_picker_window(ctx);
        self.size_editor_window(ctx);
        self.confirm_delete_scene_window(ctx);
        self.hidden_panel_window(ctx);
        self.result_panel_window(ctx);
        self.floating_window(ctx);
        self.dialog_window(ctx);
        self.confirm_window(ctx);
        self.escalation_window(ctx);
    }
}

impl App {
    /// core-effects.css body::before corner glows.
    fn paint_background(&self, p: &egui::Painter, full: egui::Rect) {
        p.rect_filled(full, 0.0, BG_PRIMARY);
        // radial-gradient(ellipse 400px 200px at 100% 0%, rgba(0,212,255,0.04))
        for i in (1..=6).rev() {
            let f = i as f32 / 6.0;
            p.add(egui::Shape::ellipse_filled(
                egui::pos2(full.max.x, full.min.y),
                egui::vec2(400.0 * f, 200.0 * f),
                alpha(ACCENT_CYAN, 3)));
        }
        // radial-gradient(ellipse 300px 200px at 0% 100%, rgba(0,136,255,0.06))
        for i in (1..=6).rev() {
            let f = i as f32 / 6.0;
            p.add(egui::Shape::ellipse_filled(
                egui::pos2(full.min.x, full.max.y),
                egui::vec2(300.0 * f, 200.0 * f),
                alpha(ACCENT_BLUE, 4)));
        }
    }

    /// core-effects.css body::after scanlines: 2px clear, 2px rgba(cyan,0.015).
    fn paint_scanlines(&self, p: &egui::Painter, full: egui::Rect) {
        let color = alpha(ACCENT_CYAN, 4);
        let mut y = full.min.y + 2.0;
        while y < full.max.y {
            p.line_segment([egui::pos2(full.min.x, y), egui::pos2(full.max.x, y)],
                           egui::Stroke::new(2.0_f32, color));
            y += 4.0;
        }
    }

    /// layout.css #topbar: 40px, --bg-secondary, bottom border, padding 0 16px.
    fn topbar(&mut self, ui: &mut egui::Ui, full: egui::Rect) {
        let bar = egui::Rect::from_min_max(full.min,
            egui::pos2(full.max.x, full.min.y + 40.0));
        let p = ui.painter().clone();
        p.rect_filled(bar, 0.0, BG_SECONDARY);
        p.line_segment([egui::pos2(bar.min.x, bar.max.y - 0.5),
                        egui::pos2(bar.max.x, bar.max.y - 0.5)],
                       egui::Stroke::new(1.0_f32, BORDER_COLOR));

        // Brand: 28px logo + title 14px mono 600 letter-spacing 3px cyan glow.
        let logo_rect = egui::Rect::from_min_size(
            egui::pos2(bar.min.x + 16.0, bar.min.y + 6.0), egui::vec2(28.0, 28.0));
        for i in 1..=3 {
            p.rect_filled(logo_rect.expand(i as f32 * 3.0), 0.0,
                          alpha(ACCENT_CYAN, 8));
        }
        if let Some(tex) = &self.logo {
            p.image(tex.id(), logo_rect,
                    egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                    egui::Color32::WHITE);
        }
        let title_pos = egui::pos2(bar.min.x + 54.0, bar.min.y + 11.0);
        for (dx, dy) in [(0.0, 0.0), (1.0, 0.0), (-1.0, 0.0), (0.0, 1.0)] {
            draw_spaced(&p, title_pos + egui::vec2(dx, dy), "COREFRAME",
                        mono(14.0), alpha(ACCENT_CYAN, 40), 3.0);
        }
        draw_spaced(&p, title_pos, "COREFRAME", mono(14.0), ACCENT_CYAN, 3.0);

        // Scene bar: 32px buttons, active scene + dashed add (layout.css).
        let scene_x = bar.min.x + 54.0
            + text_width(&p, "COREFRAME", mono(14.0), 3.0) + 24.0;
        let scene_list: Vec<(String, String, String, Option<String>)> =
            self.scenes.iter()
                .map(|sc| (sc.id.clone(), sc.name.clone(),
                           sc.label.clone(), sc.image.clone()))
                .collect();
        for (i, (id, name, label, image)) in scene_list.iter().enumerate() {
            let r = egui::Rect::from_min_size(
                egui::pos2(scene_x + i as f32 * 36.0, bar.min.y + 4.0),
                egui::vec2(32.0, 32.0));
            let active = *id == self.active_scene;
            // Uploaded image wins over the feather label (renderSceneBar).
            let texture = image.as_deref()
                .and_then(|path| self.host_image(path));
            let resp = icon_button_name(
                ui, r, &scene_icon_name(label), &format!("scene-{id}"),
                active, IconStyle::Scene, texture.as_ref());
            if resp.clicked() {
                self.switch_scene(id);
            }
            if resp.secondary_clicked() {
                if let Some(pos) = resp.interact_pointer_pos() {
                    self.ctx_menu = Some(CtxMenu {
                        pos, kind: MenuKind::Scene(id.clone()) });
                }
            }
            resp.on_hover_text(name);
        }
        let add_r = egui::Rect::from_min_size(
            egui::pos2(scene_x + scene_list.len() as f32 * 36.0, bar.min.y + 4.0),
            egui::vec2(32.0, 32.0));
        if icon_button(ui, add_r, Icon::Plus, "scene-add", false,
                       IconStyle::SceneAdd).clicked() {
            self.add_scene();
        }

        // Right info: hud dot, clock, install/package/reload/settings/minimize.
        // Every tool opens its toolmenu over the dashboard (web shell:
        // install choice, package dialog, settings dropdown); reload is
        // Restart server, minimize really minimizes.
        let mut x = bar.max.x - 16.0;
        let mut btn = |ui: &mut egui::Ui, icon: Icon, id: &str,
                       active: bool| -> (bool, egui::Pos2) {
            x -= 28.0;
            let r = egui::Rect::from_min_size(
                egui::pos2(x, bar.min.y + 6.0), egui::vec2(28.0, 28.0));
            let clicked = icon_button(ui, r, icon, id, active,
                                      IconStyle::Topbar).clicked();
            x -= 12.0;
            (clicked, egui::pos2(r.max.x, r.max.y))
        };
        let settings_open = matches!(self.toolmenu,
            Some(toolmenu::ToolMenu::Settings)
            | Some(toolmenu::ToolMenu::Window)
            | Some(toolmenu::ToolMenu::Engine)
            | Some(toolmenu::ToolMenu::Autostart));
        if btn(ui, Icon::Minus, "btn-min", false).0 {
            ui.ctx().send_viewport_cmd(
                egui::ViewportCommand::Minimized(true));
        }
        let (clicked, anchor) = btn(ui, Icon::Gear, "btn-settings",
                                    settings_open);
        if clicked {
            if settings_open {
                self.close_toolmenu();
            } else {
                self.open_toolmenu(toolmenu::ToolMenu::Settings, anchor);
            }
        }
        if btn(ui, Icon::Refresh, "btn-reload", self.restarting).0 {
            self.restart_host();
        }
        let (clicked, anchor) = btn(ui, Icon::Package, "btn-package",
            self.toolmenu == Some(toolmenu::ToolMenu::Package));
        if clicked {
            self.tool_input.clear();
            self.open_toolmenu(toolmenu::ToolMenu::Package, anchor);
        }
        let (clicked, anchor) = btn(ui, Icon::Plus, "btn-install",
            matches!(self.toolmenu, Some(toolmenu::ToolMenu::Install)
                | Some(toolmenu::ToolMenu::Marketplace)
                | Some(toolmenu::ToolMenu::Providers)));
        if clicked {
            self.open_toolmenu(toolmenu::ToolMenu::Install, anchor);
        }

        let clock = self.clock();
        let cw = text_width(&p, &clock, mono(12.0), 0.0);
        x -= cw;
        p.text(egui::pos2(x, bar.min.y + 13.0), egui::Align2::LEFT_TOP,
               &clock, mono(12.0), TEXT_SECONDARY);
        // .hud-dot: green = host connected, yellow = offline mode
        let dot_color = if self.connected { ACCENT_GREEN } else { ACCENT_YELLOW };
        let dot = egui::pos2(x - 16.0, bar.center().y);
        p.circle_filled(dot, 7.0, alpha(dot_color, 36));
        p.circle_filled(dot, 4.0, dot_color);
        p.circle_stroke(dot, 4.0, egui::Stroke::new(2.0_f32,
                        egui::Color32::from_rgb(0x0d, 0x0d, 0x1a)));
    }

    /// Grid geometry: #main padding 8px 24px, gap 8px, scene cols/rows
    /// (12x6 default; the Size editor changes them per scene).
    fn grid(&self, main: egui::Rect) -> (f32, f32, f32, f32) {
        let (cols, rows) = self.active()
            .map(|sc| (sc.cols.clamp(1, 24), sc.rows.clamp(1, 24)))
            .unwrap_or((12, 6));
        let gx = main.min.x + 24.0;
        let gy = main.min.y + 8.0;
        let gw = main.width() - 48.0;
        let gh = main.height() - 16.0;
        let col = (gw - (cols - 1) as f32 * 8.0) / cols as f32;
        let row = (gh - (rows - 1) as f32 * 8.0) / rows as f32;
        (gx, gy, col, row)
    }
    fn cell(&self, main: egui::Rect, c: usize, r: usize,
            cs: usize, rs: usize) -> egui::Rect {
        let (gx, gy, col, row) = self.grid(main);
        egui::Rect::from_min_size(
            egui::pos2(gx + c as f32 * (col + 8.0), gy + r as f32 * (row + 8.0)),
            egui::vec2(cs as f32 * col + (cs - 1) as f32 * 8.0,
                       rs as f32 * row + (rs - 1) as f32 * 8.0))
    }

    /// Cards come from the active scene's real layout (host or local
    /// state). Drag a card by its header strip: ghost follows the pointer,
    /// the target cells light up, drop moves/swaps and persists.
    fn dashboard(&mut self, ui: &mut egui::Ui, main: egui::Rect) {
        let Some(scene) = self.active().cloned() else { return };
        // Z-order: overlayable 5, normal 11, overlayable in edit 50,
        // dragged 9999 (widget-control.css). Stable within a layer.
        let mut widgets: Vec<(String, WidgetPos)> = scene.widgets.iter()
            .filter(|(id, w)| !w.hidden && self.card_visible(id)).cloned().collect();
        let edit_mode = self.edit_mode;
        let drag_id = self.drag.as_ref().map(|d| d.ext_id.clone());
        let z_of = |id: &str| -> i32 {
            if drag_id.as_deref() == Some(id) {
                9999
            } else if self.ext(id).map(|e| e.overlayable).unwrap_or(false) {
                if edit_mode { 50 } else { 5 }
            } else {
                11
            }
        };
        widgets.sort_by_key(|(id, _)| z_of(id));

        if widgets.is_empty() {
            let p = ui.painter().clone();
            p.text(main.center() + egui::vec2(0.0, -30.0),
                   egui::Align2::CENTER_CENTER,
                   format!("Scene \u{201c}{}\u{201d} is empty", scene.name),
                   sans(14.0), TEXT_PRIMARY);
            let hint = if self.connected {
                "Place the installed extensions on this scene:"
            } else {
                "Offline: no extensions known. Start the CoreFrame host,                  or place the reference cards:"
            };
            p.text(main.center() + egui::vec2(0.0, -6.0),
                   egui::Align2::CENTER_CENTER, hint,
                   sans(12.0), TEXT_SECONDARY);
            let btn = egui::Rect::from_center_size(
                main.center() + egui::vec2(0.0, 28.0), egui::vec2(220.0, 28.0));
            if widget_button(ui, btn, "Place cards", "seed-scene") {
                self.seed_scene();
            }
            let secondary = ui.input(|i| {
                if i.pointer.button_pressed(egui::PointerButton::Secondary) {
                    i.pointer.interact_pos()
                } else {
                    None
                }
            });
            if let Some(pos) = secondary {
                if main.contains(pos) {
                    self.ctx_menu = Some(CtxMenu {
                        pos, kind: MenuKind::Empty });
                }
            }
            return;
        }

        // Edit mode grid overlay (drawGridOverlay: 1px cyan lines at gap midpoints).
        if edit_mode {
            let (gx, gy, col_w, row_h) = grid_metrics(main, scene.cols, scene.rows);
            let p = ui.painter().with_clip_rect(main);
            let col_line = alpha(ACCENT_CYAN, 38);
            let gw = main.width() - 48.0;
            let gh = main.height() - 16.0;
            for i in 1..scene.cols {
                let x = gx + i as f32 * (col_w + 8.0) - 4.0;
                p.line_segment([egui::pos2(x, gy),
                                egui::pos2(x, gy + gh)],
                               egui::Stroke::new(1.0, col_line));
            }
            for i in 1..scene.rows {
                let y = gy + i as f32 * (row_h + 8.0) - 4.0;
                p.line_segment([egui::pos2(gx, y),
                                egui::pos2(gx + gw, y)],
                               egui::Stroke::new(1.0, col_line));
            }
        }

        // Target-cell highlight under a moved (not resized) card.
        if let Some(drag) = &self.drag {
            if !drag.edges.any() {
                if let Some((col, row)) = drag_target_for(main, &scene, drag) {
                    let target = grid_cell_rect(main, scene.cols, scene.rows,
                                                col, row, drag.from.w, drag.from.h);
                    let p = ui.painter();
                    p.rect_filled(target, 4.0, alpha(ACCENT_CYAN, 26));
                    p.rect_stroke(target, 4.0,
                                  egui::Stroke::new(1.5_f32, ACCENT_CYAN),
                                  egui::StrokeKind::Inside);
                }
            }
        }

        let mut drop_move: Option<(String, usize, usize)> = None;
        let mut drop_resize: Option<(String, WidgetPos)> = None;
        for (ext_id, pos) in &widgets {
            if self.floating.as_ref()
                .map(|f| &f.ext_id == ext_id).unwrap_or(false) {
                continue;
            }
            let rect = grid_cell_rect(main, scene.cols, scene.rows,
                                      pos.col, pos.row, pos.w, pos.h);
            let drag_this = self.drag.as_ref()
                .filter(|d| &d.ext_id == ext_id).cloned();
            let dragging_this = drag_this.is_some();
            let draw_rect = match &drag_this {
                Some(d) if d.edges.any() => {
                    let c = &d.current;
                    grid_cell_rect(main, scene.cols, scene.rows,
                                   c.col, c.row, c.w, c.h)
                }
                Some(d) => egui::Rect::from_min_size(d.pointer - d.grab,
                                                    rect.size()),
                None => rect,
            };

            // Drag exists only in edit mode (web: Edit widget in the
            // card menu); outside it the card is inert to dragging and
            // its contents keep every click. In edit mode the whole
            // card is the handle and contents are inert, registered
            // after painting so it wins the hit test.
            self.card_by_id(ui, ext_id, draw_rect);
            if !edit_mode {
                continue;
            }
            let resp = ui.interact(draw_rect,
                egui::Id::new(format!("drag-{ext_id}")), egui::Sense::drag());
            if resp.drag_started() {
                // Edge is decided from the press origin, not the pointer
                // position after the drag threshold: pressing near the left
                // or bottom border and dragging inward used to leave the
                // 12px band before drag_started fired, so it became a move.
                let press = ui.input(|i| i.pointer.press_origin())
                    .or_else(|| resp.interact_pointer_pos());
                if let Some(origin) = press {
                    let pointer = resp.interact_pointer_pos().unwrap_or(origin);
                    let edges = Edges::at(rect, origin);
                    self.drag = Some(Drag {
                        ext_id: ext_id.clone(), from: *pos,
                        pointer, grab: origin - rect.min,
                        edges, current: *pos,
                    });
                }
            }
            if dragging_this {
                if let Some(mut d) = self.drag.take() {
                    if resp.drag_stopped() {
                        if d.edges.any() {
                            drop_resize = Some((d.ext_id.clone(), d.current));
                        } else if let Some((col, row)) =
                            drag_target_for(main, &scene, &d) {
                            drop_move = Some((d.ext_id.clone(), col, row));
                        }
                    } else {
                        if let Some(pointer) = resp.interact_pointer_pos() {
                            d.pointer = pointer;
                            if d.edges.any() {
                                d.current = resize_target_for(main, &scene,
                                                              &d, pointer);
                            }
                        }
                        self.drag = Some(d);
                    }
                }
            }
            if resp.hovered() {
                if let Some(pointer) = ui.ctx().pointer_latest_pos() {
                    let edges = Edges::at(rect, pointer);
                    let cursor = match &self.drag {
                        Some(d) if &d.ext_id == ext_id => {
                            if d.edges.any() { d.edges.cursor() }
                            else { egui::CursorIcon::Grabbing }
                        }
                        _ => edges.cursor(),
                    };
                    ui.ctx().set_cursor_icon(cursor);
                    // .widget-edge-hover: cyan outline before grabbing.
                    if edges.any() && !dragging_this {
                        ui.painter().rect_stroke(rect, 4.0,
                            egui::Stroke::new(2.0, alpha(ACCENT_CYAN, 150)),
                            egui::StrokeKind::Inside);
                    }
                }
            }
            if dragging_this {
                ui.painter().rect_stroke(draw_rect, 4.0,
                    egui::Stroke::new(1.5_f32, alpha(ACCENT_CYAN, 200)),
                    egui::StrokeKind::Inside);
            }
        }

        // Right-click, resolved once on press against the topmost card
        // in z-order; empty dashboard area gets the empty menu.
        let secondary = ui.input(|i| {
            if i.pointer.button_pressed(egui::PointerButton::Secondary) {
                i.pointer.interact_pos()
            } else {
                None
            }
        });
        if let Some(pos) = secondary {
            if main.contains(pos) {
                let hit = widgets.iter().rev().find(|(_, wpos)| {
                    self.cell(main, wpos.col, wpos.row, wpos.w, wpos.h)
                        .contains(pos)
                }).map(|(id, _)| id.clone());
                self.tool_scroll = 0.0;
                if let Some(id) = &hit {
                    let _ = self.act_tx.send(ActCmd::ActiveGet {
                        ext: id.clone() });
                }
                self.ctx_menu = Some(CtxMenu {
                    pos,
                    kind: match hit {
                        Some(id) => MenuKind::Card(id),
                        None => MenuKind::Empty,
                    },
                });
            }
        }

        if let Some((ext_id, col, row)) = drop_move {
            let active_id = self.active_scene.clone();
            let mut changed = false;
            if let Some(sc) = self.scenes.iter_mut()
                .find(|s| s.id == active_id) {
                changed = layout::try_move(sc, &ext_id, col, row);
            }
            if changed {
                self.persist_layout();
            } else {
                self.toast("cannot drop there (occupied)".into());
            }
        }
        if let Some((ext_id, next)) = drop_resize {
            let active_id = self.active_scene.clone();
            let mut changed = false;
            if let Some(sc) = self.scenes.iter_mut()
                .find(|s| s.id == active_id) {
                if let Some((_, p)) = sc.widgets.iter_mut()
                    .find(|(id, _)| id == &ext_id) {
                    if *p != next {
                        *p = next;
                        changed = true;
                    }
                }
            }
            if changed {
                self.persist_layout();
                self.toast(format!("{ext_id} now {}x{}", next.w, next.h));
            }
        }
    }

    /// Web renderWidgets skips slots with no installed extension, a disabled
    /// extension, or a manifest without widgets; mirror that so stale layout
    /// entries never cover a live card.
    fn card_visible(&self, ext_id: &str) -> bool {
        if !self.connected {
            return true;
        }
        match self.ext(ext_id) {
            Some(e) => !e.disabled && !e.widgets.is_empty(),
            None => false,
        }
    }

    /// Grid cell the dragged card's top-left would land on.
    fn drag_target(&self, main: egui::Rect, scene: &Scene, drag: &Drag)
                   -> Option<(usize, usize)> {
        let (gx, gy, col_w, row_h) = self.grid(main);
        let top_left = drag.pointer - drag.grab;
        let col = ((top_left.x - gx) / (col_w + 8.0)).round() as i32;
        let row = ((top_left.y - gy) / (row_h + 8.0)).round() as i32;
        let col = col.clamp(0, (scene.cols - drag.from.w.min(scene.cols)) as i32);
        let row = row.clamp(0, (scene.rows - drag.from.h.min(scene.rows)) as i32);
        Some((col as usize, row as usize))
    }

    /// Fill an empty scene: installed extensions at their manifest grid
    /// size (host), or the reference cards (offline).
    fn seed_scene(&mut self) {
        let active_id = self.active_scene.clone();
        let mut placed: Vec<(String, WidgetPos)> = Vec::new();
        if self.connected && !self.extensions.is_empty() {
            let (mut col, mut row, mut row_h) = (0usize, 0usize, 0usize);
            for ext in self.extensions.iter()
                .filter(|e| !e.disabled && !e.widgets.is_empty()) {
                let (w, h) = (ext.grid_w.max(1), ext.grid_h.max(1));
                if col + w > 12 { col = 0; row += row_h; row_h = 0; }
                if row + h > 6 { break; }
                placed.push((ext.id.clone(), WidgetPos {
                    col, row, w, h, hidden: false }));
                col += w;
                row_h = row_h.max(h);
            }
        } else {
            placed = layout::default_scene().widgets;
        }
        if let Some(sc) = self.scenes.iter_mut().find(|s| s.id == active_id) {
            sc.widgets = placed;
        }
        self.persist_layout();
    }

    fn card_by_id(&mut self, ui: &mut egui::Ui, ext_id: &str, rect: egui::Rect) {
        self.card_generic(ui, ext_id, rect);
    }

    /// Declarative generic card: renders extension.json widgets[] with
    /// live action values (docs/EXTENSIONS.md types), menu_items and
    /// click_action as real buttons, and a dignified fallback
    /// (description/status/meta/actions) when there is nothing to fetch.
    /// No card ever says "native card not built yet".
    fn card_generic(&mut self, ui: &mut egui::Ui, ext_id: &str, rect: egui::Rect) {
        let hovered = self.hover(ui, rect, &format!("card-{ext_id}"));
        let p = ui.painter().clone();
        let ext = self.ext(ext_id).cloned();
        // Full-bleed cards stripped the host chrome in web CSS
        // (transparent, borderless, padding 0): no card paint under
        // their own surface, which starts at the card edge.
        let full_bleed = ext.as_ref().map(|e| e.full_bleed).unwrap_or(false);
        if !full_bleed {
            paint_card(&p, rect, hovered);
        }
        let name = match &ext {
            Some(e) => e.name.clone(),
            None => ext_id.to_string(),
        };
        let hide_header = ext.as_ref().map(|e| e.hide_header).unwrap_or(false);
        // Web .widget-header: mono 9px uppercase, letter-spacing 1.5px,
        // --text-muted, margin-bottom 6px, name only (no icon/version).
        if !hide_header {
            let head = p.with_clip_rect(rect.shrink(1.0));
            let name_fit = fit_spaced(&p, &name.to_uppercase(), &mono(9.0),
                                      1.5, (rect.width() - 20.0).max(0.0));
            draw_spaced(&head, egui::pos2(rect.min.x + 10.0, rect.min.y + 10.0),
                        &name_fit, mono(9.0), TEXT_MUTED, 1.5);
            // Header widgets the web JS appends to .widget-header
            // (Metadata reset refresh-cw, 30x30 at the right edge).
            if let Some(e) = &ext {
                let mut hx = rect.max.x - 10.0;
                for hw in e.header_widgets.iter().rev() {
                    let hst = BoxStyle::parse(&hw.style);
                    let hw_w = hst.width.map(|w| w.resolve(rect.width()))
                        .unwrap_or(30.0);
                    let hw_h = hst.height.map(|h| h.resolve(rect.height()))
                        .unwrap_or(30.0);
                    hx -= hw_w;
                    // Web header flow: widget padding puts the 30px
                    // button ~11px below the card top, level with title.
                    let hr = egui::Rect::from_min_size(
                        egui::pos2(hx, rect.min.y + 11.0),
                        egui::vec2(hw_w, hw_h));
                    let resp = ui.interact(hr, ui.id().with(
                        ("hdr-widget", ext_id, &hw.id)), egui::Sense::click());
                    if resp.hovered() {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                    hst.paint_box(&p, hr, &hw.kind);
                    if resp.hovered() {
                        p.rect_stroke(hr, hst.radius.unwrap_or(6.0),
                            egui::Stroke::new(1.0, ACCENT_CYAN),
                            egui::StrokeKind::Inside);
                    }
                    let icon = feather::normalize(&hw.icon)
                        .unwrap_or_else(|| "refresh-cw".to_string());
                    // Same content-box fit as body icon buttons:
                    // the reset's 4px 10px padding squeezes the
                    // 16px feather svg to a 10px glyph on the web.
                    let glyph = icon_glyph_fit(
                        hr, &hst, hst.icon_size.unwrap_or(16.0));
                    feather::draw(&p, &icon, hr.center(), glyph,
                                  dim(hst.color.unwrap_or(TEXT_PRIMARY),
                                      hst.opacity));
                    if resp.clicked() {
                        let label = if hw.label.is_empty() {
                            hw.id.clone()
                        } else { hw.label.clone() };
                        self.trigger_widget_action(ext_id, hw, &label, None);
                    }
                    hx -= 6.0;
                }
            }
        }

        let inner = if full_bleed {
            rect
        } else if hide_header {
            // .widget padding 10px with the header absent (custom JS/UIs
            // hide .widget-header and the body fills the content box).
            egui::Rect::from_min_max(
                egui::pos2(rect.min.x + 10.0, rect.min.y + 10.0),
                egui::pos2(rect.max.x - 10.0, rect.max.y - 10.0))
        } else {
            // padding 10px, header line (~13.5px) + 6px margin-bottom.
            egui::Rect::from_min_max(
                egui::pos2(rect.min.x + 10.0, rect.min.y + 31.0),
                egui::pos2(rect.max.x - 10.0, rect.max.y - 10.0))
        };
        let clip = p.with_clip_rect(inner);

        // States with nothing to fetch: say so plainly, with the
        // description and whatever actions still make sense.
        let blocked: Option<(String, egui::Color32)> = match &ext {
            None => Some((
                if self.connected {
                    "not installed".to_string()
                } else {
                    "offline: start the CoreFrame host".to_string()
                },
                TEXT_SECONDARY)),
            Some(e) if e.load_error.is_some() => Some((
                format!("load error: {}", e.load_error.clone().unwrap()),
                ACCENT_RED)),
            Some(e) if e.disabled => Some(("disabled".into(), TEXT_SECONDARY)),
            Some(e) if e.pending => Some(("loading\u{2026}".into(), ACCENT_YELLOW)),
            _ => None,
        };
        if let Some((status, color)) = blocked {
            let mut y = inner.min.y;
            clip.circle_filled(egui::pos2(inner.min.x + 4.0, y + 6.0),
                               4.0, color);
            let status_font = sans(11.0);
            let max_lines = (((inner.max.y - y) / 15.0).floor() as usize)
                .clamp(1, 4);
            for line in wrap_text_px(&clip, &status, &status_font,
                                     (inner.width() - 14.0).max(20.0),
                                     max_lines) {
                clip.text(egui::pos2(inner.min.x + 14.0, y),
                          egui::Align2::LEFT_TOP, &line,
                          status_font.clone(), TEXT_SECONDARY);
                y += 15.0;
            }
            if let Some(e) = &ext {
                self.paint_description(&clip, inner, y + 4.0, e);
            }
            return;
        }
        let ext = ext.unwrap();

        // Custom-JS cards declare a placeholder text widget with no
        // action (custom-JS-only extensions): there is no
        // value to fetch, so show description + status + menu actions
        // instead of a permanent "--". Same for custom-JS placeholder
        // widgets whose action only returns an empty scalar.
        let custom_only = is_custom_only(&ext.widgets);
        if ext.widgets.is_empty() || custom_only
            || self.widgets_all_empty(&ext) {
            // No declarative widgets: description + meta + menu actions.
            let mut y = self.paint_description(&clip, inner, inner.min.y, &ext);
            y += 2.0;
            let status = if custom_only || ext.has_custom_ui {
                "custom interface (web shell)".to_string()
            } else {
                "running".to_string()
            };
            for (label, value) in [
                ("category", ext.category.clone()),
                ("author", ext.author.clone()),
                ("status", status),
            ] {
                if value.is_empty() || y > inner.max.y - 26.0 {
                    continue;
                }
                y = draw_meta_row(&clip, inner, y, label, &value);
            }
            y += 4.0;
            for mi in &ext.menu_items {
                if y > inner.max.y - 26.0 {
                    break;
                }
                let btn = egui::Rect::from_min_size(
                    egui::pos2(inner.min.x, y),
                    egui::vec2(inner.width(), 24.0));
                if widget_button(ui, btn, &mi.label,
                                 &format!("gen-menu-{ext_id}-{}", mi.action)) {
                    self.run_action(ext_id, &mi.action, None,
                                    &mi.label, true, None);
                }
                y += 30.0;
            }
            return;
        }

        // Nested declarative layout schema (extension-owned tree):
        // containers + CSS-like style props, rendered by the generic engine.
        if ext.widgets.iter().any(is_layout_widget) {
            self.paint_layout_root(ui, &clip, inner, &ext);
            return;
        }
        // Declarative widgets, stacked; each fetches its action value
        // on the manifest cadence through the action worker.
        let mut y = inner.min.y;
        for widget in &ext.widgets {
            if y > inner.max.y - 18.0 {
                if y + 11.0 <= inner.max.y {
                    clip.text(egui::pos2(inner.min.x, y),
                              egui::Align2::LEFT_TOP,
                              "+ more (resize the card)",
                              mono(9.0), TEXT_SECONDARY);
                }
                break;
            }
            let top = y;
            if !widget.label.is_empty() {
                // .widget-sub-label (uppercase 9px mono, letter-spacing 1.5)
                let label = fit_spaced(&clip, &widget.label.to_uppercase(),
                                       &mono(9.0), 1.5, inner.width());
                draw_spaced(&clip, egui::pos2(inner.min.x, y), &label,
                            mono(9.0), TEXT_SECONDARY, 1.5);
                y += 14.0;
            }
            y = self.paint_widget(ui, &clip, inner, y, &ext, widget);
            // click_action: whole sub-widget runs the menu action
            // (04-subwidget.js), except interactive kinds that own
            // their clicks.
            if let Some(click) = &widget.click_action {
                if !matches!(widget.kind.as_str(),
                             "button" | "input" | "form" | "dropdown") {
                    let block = egui::Rect::from_min_max(
                        egui::pos2(inner.min.x, top),
                        egui::pos2(inner.max.x, y.max(top + 18.0)));
                    let resp = ui.interact(
                        block,
                        egui::Id::new(format!(
                            "gen-click-{ext_id}-{}", widget.id)),
                        egui::Sense::click());
                    if resp.hovered() {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                    if resp.clicked() {
                        let label = ext.menu_items.iter()
                            .find(|m| &m.action == click)
                            .map(|m| m.label.clone())
                            .unwrap_or_else(|| click.clone());
                        self.run_action(ext_id, click, None,
                                        &label, true, None);
                    }
                }
            }
            y += 8.0;
        }
        // Menu actions belong on the card too (extensions can declare
        // widgets AND menu_items; the web card shows both).
        for mi in &ext.menu_items {
            if y > inner.max.y - 26.0 {
                break;
            }
            let btn = egui::Rect::from_min_size(
                egui::pos2(inner.min.x, y),
                egui::vec2(inner.width(), 24.0));
            if widget_button(ui, btn, &mi.label,
                             &format!("gen-menu-{ext_id}-{}", mi.action)) {
                self.run_action(ext_id, &mi.action, None,
                                &mi.label, true, None);
            }
            y += 30.0;
        }
    }

    /// True when every declared widget of a custom-JS extension has already
    /// resolved to an empty placeholder value, so the metadata fallback card
    /// says more than a bare "(no data yet)".
    fn widgets_all_empty(&self, ext: &Extension) -> bool {
        if !ext.has_custom_ui || ext.widgets.is_empty() {
            return false;
        }
        for widget in &ext.widgets {
            let action = if widget.kind == "form" {
                &widget.config_action
            } else {
                &widget.action
            };
            let Some(state) = self.value_of(&ext.id, action) else {
                return false;
            };
            let Some(value) = &state.value else {
                return false;
            };
            let empty = match value {
                serde_json::Value::String(s) => s.trim().is_empty(),
                serde_json::Value::Null => true,
                _ => false,
            };
            if !empty {
                return false;
            }
        }
        true
    }

    fn paint_description(&self, p: &egui::Painter, inner: egui::Rect,
                         mut y: f32, ext: &Extension) -> f32 {
        if ext.description.is_empty() {
            return y;
        }
        let font = sans(11.0);
        let max_lines = (((inner.max.y - y) / 15.0).floor() as usize)
            .clamp(1, 6);
        for line in wrap_text_px(p, &ext.description, &font,
                                 inner.width(), max_lines) {
            if y > inner.max.y - 14.0 {
                break;
            }
            p.text(egui::pos2(inner.min.x, y), egui::Align2::LEFT_TOP,
                   &line, font.clone(), TEXT_SECONDARY);
            y += 15.0;
        }
        y + 4.0
    }

    /// Paint one sub-widget at `y`, return the y below it.
    // ---- declarative layout renderer (extension-owned trees) ----

    fn paint_layout_root(&mut self, ui: &mut egui::Ui, p: &egui::Painter,
                         inner: egui::Rect, ext: &Extension) {
        let widgets = ext.widgets.clone();
        self.paint_widget_tree(ui, p, inner, ext, &widgets);
    }

    fn paint_widget_tree(&mut self, ui: &mut egui::Ui, p: &egui::Painter,
                         inner: egui::Rect, ext: &Extension,
                         widgets: &[WidgetDef]) {
        if widgets.is_empty() {
            return;
        }
        if widgets.len() == 1 && is_layout_widget(&widgets[0]) {
            self.paint_layout_node(ui, p, inner, ext, &widgets[0]);
            return;
        }
        let root = WidgetDef {
            kind: "column".into(),
            children: widgets.to_vec(),
            style: serde_json::json!({ "gap": 8.0 }),
            ..Default::default()
        };
        self.paint_layout_node(ui, p, inner, ext, &root);
    }

    fn paint_layout_node(&mut self, ui: &mut egui::Ui, p: &egui::Painter,
                         rect: egui::Rect, ext: &Extension, w: &WidgetDef) {
        if rect.width() <= 0.5 || rect.height() <= 0.5 {
            return;
        }
        if !self.node_visible(ext, w) {
            return;
        }
        let mut data_values: HashMap<String, serde_json::Value> = HashMap::new();
        if let Some(map) = sty_val(&w.style, &["style_when", "styleWhen"])
            .and_then(|x| x.as_object()) {
            for key in map.keys() {
                let Some(rest) = key.strip_prefix("$data:") else { continue };
                let (action, path) = rest.split_once('.').unwrap_or((rest, ""));
                self.ensure_value(ext, action, w.poll_interval_ms.or(Some(800)));
                let value = self.value_of(&ext.id, action)
                    .and_then(|s| s.value.clone())
                    .and_then(|v| {
                        resolve_path_templated(&v, path, &self.inputs, &ext.id)
                            .cloned()
                    })
                    .unwrap_or(serde_json::Value::Null);
                data_values.insert(key.clone(), value);
            }
        }
        let item_value = self.item_stack.last().map(|ctx| ctx.value.clone());
        let effective = merge_style_when(&w.style, &self.inputs, &ext.id,
                                         item_value.as_ref(), &data_values,
                                         &self.slots);
        let st = BoxStyle::parse(&effective);
        // Self-boxed leaves (button/field/select/badge...) paint their own
        // bg+border in the leaf painter; painting the box here too and
        // insetting by padding gave every editor button a double frame
        // and made it taller than the web button.
        let self_boxed = w.children.is_empty() && matches!(w.kind.as_str(),
            "button" | "icon_button" | "iconbutton" | "choice" | "field" |
            "text_entry" | "select" | "dropdown" | "badge" | "slider" |
            "range" | "checkbox" | "toggle" | "switch" | "textarea" | "dot");
        if !self_boxed {
            st.paint_box(p, rect, &w.kind);
        }
        let content = if self_boxed { rect } else {
            egui::Rect::from_min_max(
                egui::pos2(rect.min.x + st.pad_l, rect.min.y + st.pad_t),
                egui::pos2(rect.max.x - st.pad_r, rect.max.y - st.pad_b))
        };
        if content.width() <= 1.0 || content.height() <= 1.0 {
            return;
        }
        let clip = p.with_clip_rect(content);
        // Containers can be drop zones too (e.g. an upload section); the
        // per-frame guard keeps one drop from being handled twice by the
        // container and its children.
        self.handle_file_drop(ui, content, ext, w);
        let kind = if is_layout_kind(&w.kind) || !w.children.is_empty() {
            effective_layout_kind(w)
        } else { w.kind.as_str() };
        if std::env::var("CF_DEBUG_RECTS").is_ok() {
            self.path_stack.push(w.id.clone());
        }
        match kind {
            "row" => self.layout_row(ui, &clip, content, ext, w, &st),
            "column" => {
                self.layout_column(ui, &clip, content, ext, w, &st);
            }
            "center" => self.layout_center(ui, &clip, content, ext, w, &st),
            "card" | "section" => {
                let mut body = content;
                if !w.label.is_empty() {
                    let fs = st.font_size.unwrap_or(12.0);
                    let title = fit_text(&clip, &w.label,
                                         &sans(fs), body.width());
                    clip.text(egui::pos2(body.min.x, body.min.y),
                              egui::Align2::LEFT_TOP, &title,
                              sans(fs), st.color.unwrap_or(TEXT_PRIMARY));
                    body.min.y += fs * 1.4 + 5.0;
                    if body.height() > 6.0 {
                        let ly = body.min.y - 3.0;
                        clip.line_segment(
                            [egui::pos2(body.min.x, ly),
                             egui::pos2(body.max.x, ly)],
                            egui::Stroke::new(1.0, alpha(BORDER_COLOR, 200)));
                    }
                }
                if body.height() > 1.0 {
                    let body_clip = clip.with_clip_rect(body);
                    self.layout_column(ui, &body_clip, body, ext, w, &st);
                }
            }
            "grid" => self.layout_grid(ui, &clip, content, ext, w, &st),
            "tabs" => self.layout_tabs(ui, &clip, content, ext, w, &st),
            "details" => self.layout_details(ui, &clip, content, ext, w, &st),
            "repeat" => self.layout_repeat(ui, &clip, content, ext, w, &st),
            "divider" => {
                let y = content.center().y;
                clip.line_segment(
                    [egui::pos2(content.min.x, y),
                     egui::pos2(content.max.x, y)],
                    egui::Stroke::new(st.border_w.unwrap_or(1.0),
                                      st.border.unwrap_or(BORDER_COLOR)));
            }
            "spacer" => {}
            _ => {
                if std::env::var("CF_DEBUG_RECTS").is_ok()
                        && w.id.contains("cp-clip-input") {
                    eprintln!("leaf_chain {} {:?} rect={:?}",
                              ext.id, self.path_stack, rect);
                }
                self.paint_layout_leaf(ui, &clip, content, ext, w, &st);
                if std::env::var("CF_DEBUG_RECTS").is_ok() {
                    self.path_stack.pop();
                }
                return;
            }
        }
        if matches!(kind, "row" | "column" | "center" | "grid" |
                          "section" | "card" | "tabs" | "details") {
            self.paint_absolute_children(ui, &clip, content, ext, w);
        }
        if std::env::var("CF_DEBUG_RECTS").is_ok() {
            self.path_stack.pop();
        }
    }

    /// Drop descendants hidden by visible_when from a cloned flow
    /// child, so width/height estimates do not reserve space for
    /// them (a hidden Ordenar button pushed Abrir off the right edge).
    fn prune_hidden(&mut self, ext: &Extension, w: &mut WidgetDef) {
        // Inside a repeat template there is no item yet: `$item:` gates
        // resolve per item when the repeat paints, so pruning them here
        // (item_stack empty) deleted result-card badges/details/tags.
        let item_gated = |ch: &WidgetDef| {
            ["visible_when", "hide_when"].iter().any(|k| {
                sty_val(&ch.style, &[k]).and_then(|v| v.as_object())
                    .map(|o| o.keys().any(|key| key.starts_with("$item:")))
                    .unwrap_or(false)
            })
        };
        let mut kept = Vec::new();
        for mut ch in std::mem::take(&mut w.children) {
            if (self.item_stack.is_empty() && item_gated(&ch))
                || self.node_visible(ext, &ch) {
                self.prune_hidden(ext, &mut ch);
                kept.push(ch);
            }
        }
        w.children = kept;
    }

    fn layout_column(&mut self, ui: &mut egui::Ui, p: &egui::Painter,
                     rect: egui::Rect, ext: &Extension, w: &WidgetDef,
                     st: &BoxStyle) {
        let mut flow: Vec<WidgetDef> = w.children.iter()
            .filter(|c| !is_absolute(c) && self.node_visible(ext, c))
            .cloned().collect();
        for ch in &mut flow { self.prune_hidden(ext, ch); }
        let n = flow.len();
        if n == 0 { return; }
        let gap = st.gap.unwrap_or(6.0);
        let avail = rect.height();
        let gaps = gap * n.saturating_sub(1) as f32;
        // Scroll containers keep natural heights and offset their rows:
        // a grow child there bases on its content, not on zero.
        let scrollable = sty_val(&w.style, &["scroll", "overflow", "scroll_y"])
            .map(|v| v.as_bool()
                .unwrap_or_else(|| !matches!(v.as_str(), Some("hidden") | Some("visible"))))
            .unwrap_or(false);
        let mut heights = Vec::with_capacity(n);
        let mut grow = Vec::with_capacity(n);
        let mut shrink = Vec::with_capacity(n);
        for ch in &flow {
            let cst = BoxStyle::parse(&ch.style);
            let g = cst.grow.max(0.0);
            grow.push(g);
            shrink.push(cst.shrink.max(0.0));
            let basis = cst.height.or(cst.basis);
            if let Some(b) = basis {
                let mut h = b.resolve(avail).max(0.0);
                if let Some(minh) = cst.min_h { h = h.max(minh.resolve(avail)); }
                if let Some(maxh) = cst.max_h { h = h.min(maxh.resolve(avail)); }
                heights.push(h);
            } else if ch.kind == "image_grid" {
                let cols = sty_val(&ch.style, &["columns"]).and_then(|x| x.as_u64())
                    .unwrap_or(6).max(1) as f32;
                let rows = sty_val(&ch.style, &["rows"]).and_then(|x| x.as_u64())
                    .unwrap_or(3).max(1) as f32;
                let ggap = sty_val(&ch.style, &["gap"]).and_then(parse_f32_value)
                    .unwrap_or(5.0);
                let cell = ((rect.width() - ggap * (cols - 1.0)) / cols).max(6.0);
                let aspect = parse_aspect(&ch.style).unwrap_or(1.0);
                heights.push(cell / aspect * rows + ggap * (rows - 1.0));
            } else if g > 0.0 && !scrollable {
                heights.push(0.0);
            } else {
                let mut h = estimate_node_height(ch, avail);
                let text_h = self.text_measured_height(p, ext, ch, rect.width());
                if let Some(mh) = text_h {
                    h = h.max(mh);
                }
                if let Some(mh) = self.measured_container_height(
                        p, ext, ch, rect.width(), 0) {
                    // Measured beats estimated: the estimate prices a
                    // nested repeat at 60% of the available height,
                    // so a one-row table in a max-height scroll body
                    // reserved ~400px of empty dialog (network).
                    h = mh.max(text_h.unwrap_or(0.0));
                }
                if let Some(mh) = self.tiles_measured_height(ext, ch, rect.width()) {
                    h = mh;
                }
                if let Some(mh) = self.repeat_measured_height(ext, ch, rect.width()) {
                    h = mh;
                }
                if let Some(minh) = cst.min_h { h = h.max(minh.resolve(avail)); }
                if let Some(maxh) = cst.max_h { h = h.min(maxh.resolve(avail)); }
                heights.push(h.max(0.0));
            }
        }
        // Vertical margins: px margins consume space like gaps; auto
        // margins (margin-top:auto, pin_bottom) absorb what is left
        // after grow, pinning footers to the card bottom.
        let child_styles: Vec<BoxStyle> = flow.iter()
            .map(|ch| BoxStyle::parse(&ch.style)).collect();
        let margin_px: Vec<(f32, f32)> = child_styles.iter()
            .map(|c| (c.margin_t.px(), c.margin_b.px())).collect();
        let margin_total: f32 = margin_px.iter().map(|(t, b)| t + b).sum();
        let used: f32 = heights.iter().sum::<f32>() + gaps + margin_total;
        if std::env::var("CF_DEBUG_RECTS").is_ok() {
            let kids: Vec<&str> = w.children.iter().take(6)
                .map(|c| c.id.as_str()).collect();
            eprintln!("column {} {} kids={:?} rect={:?} heights={:?} used={} avail={}",
                      ext.id, w.id, kids, rect, heights, used, avail);
        }
        let leftover = (avail - used).max(0.0);
        let mins: Vec<f32> = flow.iter().map(|ch| {
            BoxStyle::parse(&ch.style).min_h.map(|m| m.resolve(avail)).unwrap_or(0.0)
        }).collect();
        resolve_column_heights(&mut heights, &grow, &shrink, &mins,
                               avail, gaps + margin_total, scrollable);
        let mut scroll_off = 0.0;
        if scrollable {
            let max_off = (used - avail).max(0.0);
            let skey = format!("{}/scroll/{}", ext.id, w.id);
            let mut off = self.scroll_off.get(&skey).copied().unwrap_or(0.0);
            if ui.rect_contains_pointer(rect) {
                let delta = ui.input(|i| i.smooth_scroll_delta.y);
                if delta != 0.0 { off = (off - delta).clamp(0.0, max_off); }
            }
            off = off.clamp(0.0, max_off);
            self.scroll_off.insert(skey, off);
            scroll_off = off;
            if std::env::var("CF_DEBUG_CELLS").is_ok() {
                eprintln!("scroll {} off={} max={} used={} avail={} delta={}",
                          w.id, off, max_off, used, avail,
                          ui.input(|i| i.smooth_scroll_delta.y));
            }
        }
        // flexbox never crosses a declared min/max, whatever the distribution
        for i in 0..n {
            let cst = BoxStyle::parse(&flow[i].style);
            if let Some(minh) = cst.min_h {
                heights[i] = heights[i].max(minh.resolve(avail));
            }
            if let Some(maxh) = cst.max_h {
                heights[i] = heights[i].min(maxh.resolve(avail));
            }
        }
        // Auto margins first (after grow), then justify-content with
        // whatever free space remains.
        let remaining = (avail - heights.iter().sum::<f32>()
            - gaps - margin_total).max(0.0);
        let mut auto_top: Vec<bool> = child_styles.iter()
            .map(|c| c.margin_t.is_auto() || c.pin_bottom).collect();
        let auto_bottom: Vec<bool> = child_styles.iter()
            .map(|c| c.margin_b.is_auto()).collect();
        let has_auto = auto_top.iter().chain(&auto_bottom).any(|a| *a);
        if !has_auto && !scrollable {
            let ids: Vec<String> = flow.iter().map(|c| c.id.clone()).collect();
            let justify_start = matches!(st.justify,
                None | Some(Justify::Start));
            if let Some(i) = footer_pin_index(
                    &ids, justify_start, scrollable,
                    false, remaining) {
                auto_top[i] = true;
            }
        }
        let mut auto_slots: Vec<bool> = Vec::with_capacity(2 * n);
        for i in 0..n {
            auto_slots.push(auto_top[i]);
            auto_slots.push(auto_bottom[i]);
        }
        let auto_extra = if scrollable {
            vec![0.0; 2 * n]
        } else {
            auto_margin_shares(remaining, &auto_slots)
        };
        let auto_used: f32 = auto_extra.iter().sum();
        let free = if scrollable { 0.0 }
            else { (remaining - auto_used).max(0.0) };
        let _ = leftover;
        let (mut y, add_gap) = if scrollable {
            (rect.min.y - scroll_off, 0.0)
        } else {
            match st.justify.unwrap_or(Justify::Start) {
                Justify::Center => (rect.min.y + free / 2.0, 0.0),
                Justify::End => (rect.min.y + free, 0.0),
                Justify::SpaceBetween if n > 1 => (rect.min.y, free / (n - 1) as f32),
                Justify::SpaceAround => {
                    let extra = free / n as f32;
                    (rect.min.y + extra / 2.0, extra)
                }
                Justify::SpaceEvenly => {
                    let extra = free / (n + 1) as f32;
                    (rect.min.y + extra, extra)
                }
                _ => (rect.min.y, 0.0),
            }
        };
        let parent_align = st.align.unwrap_or(Align::Stretch);
        for (i, ch) in flow.iter().enumerate() {
            let cst = BoxStyle::parse(&ch.style);
            let align = cst.align_self.unwrap_or(parent_align);
            let cw = match align {
                Align::Stretch => rect.width(),
                _ => cst.width.map(|x| x.resolve(rect.width()))
                    .unwrap_or_else(|| self.natural_node_width(p, ext, ch, rect.width()))
                    .clamp(0.0, rect.width()),
            };
            let cx = match align {
                Align::Center => rect.min.x + (rect.width() - cw) / 2.0,
                Align::End => rect.max.x - cw,
                _ => rect.min.x,
            };
            let h = heights[i].max(0.0);
            y += margin_px[i].0 + auto_extra[2 * i];
            if y > rect.max.y { break; }
            let draw_h = h.min((rect.max.y - y).max(0.0));
            if draw_h > 0.5 && cw > 0.5 {
                // Horizontal px margins inset a stretched child.
                let (mx, mw) = if align == Align::Stretch {
                    (cx + cst.margin_l.px(),
                     (cw - cst.margin_l.px() - cst.margin_r.px()).max(0.0))
                } else { (cx, cw) };
                let r = egui::Rect::from_min_size(
                    egui::pos2(mx, y), egui::vec2(mw, draw_h));
                let cr = p.with_clip_rect(r.intersect(rect));
                self.paint_layout_node(ui, &cr, r, ext, ch);
            }
            y += h + margin_px[i].1 + auto_extra[2 * i + 1]
                + gap + add_gap;
        }
    }

    fn layout_center(&mut self, ui: &mut egui::Ui, p: &egui::Painter,
                     rect: egui::Rect, ext: &Extension, w: &WidgetDef,
                     st: &BoxStyle) {
        let mut flow: Vec<WidgetDef> = w.children.iter()
            .filter(|c| !is_absolute(c) && self.node_visible(ext, c))
            .cloned().collect();
        for ch in &mut flow { self.prune_hidden(ext, ch); }
        if flow.is_empty() { return; }
        let gap = st.gap.unwrap_or(6.0);
        let mut heights = Vec::with_capacity(flow.len());
        for ch in &flow {
            let cst = BoxStyle::parse(&ch.style);
            let h = cst.height.map(|x| x.resolve(rect.height()))
                .unwrap_or_else(|| estimate_node_height(ch, rect.height()));
            heights.push(h.max(0.0));
        }
        let total: f32 = heights.iter().sum::<f32>()
            + gap * flow.len().saturating_sub(1) as f32;
        let mut y = rect.min.y + (rect.height() - total).max(0.0) / 2.0;
        for (i, ch) in flow.iter().enumerate() {
            let cst = BoxStyle::parse(&ch.style);
            let cw = cst.width.map(|x| x.resolve(rect.width()))
                .unwrap_or_else(|| self.natural_node_width(p, ext, ch, rect.width()))
                .clamp(0.0, rect.width());
            let cx = rect.min.x + (rect.width() - cw) / 2.0;
            let r = egui::Rect::from_min_size(
                egui::pos2(cx, y), egui::vec2(cw, heights[i]));
            if r.width() > 0.5 && r.height() > 0.5 {
                let cr = p.with_clip_rect(r.intersect(rect));
                self.paint_layout_node(ui, &cr, r, ext, ch);
            }
            y += heights[i] + gap;
        }
    }

    fn paint_absolute_children(&mut self, ui: &mut egui::Ui,
                               p: &egui::Painter, base: egui::Rect,
                               ext: &Extension, w: &WidgetDef) {
        if std::env::var("CF_DEBUG_RECTS").is_ok() {
            let count = w.children.iter()
                .filter(|c| BoxStyle::parse(&c.style).absolute).count();
            if count > 0 {
                eprintln!("absolute {} {} n={} base={:?}", ext.id, w.id, count, base);
            }
        }
        for ch in &w.children {
            let cst = BoxStyle::parse(&ch.style);
            if !cst.absolute || !self.node_visible(ext, ch) { continue; }
            let mut cw = match cst.width {
                Some(Len::Px(v)) => v,
                Some(Len::Pct(p)) => base.width() * p / 100.0,
                None => base.width(),
            };
            let mut chh = match cst.height {
                Some(Len::Px(v)) => v,
                Some(Len::Pct(p)) => base.height() * p / 100.0,
                None => estimate_node_height(ch, base.height()),
            };
            if let Some(r) = cst.right {
                cw = cw.max(0.0);
                let _ = r;
            }
            // No offsets: the static position of an abspos child of a
            // flex container follows align/justify (the capture
            // empty-state is centred by its canvas box on the web,
            // and painted top-left here).
            let pst = BoxStyle::parse(&w.style);
            let (dx, dy) = absolute_static_offset(
                &w.kind, pst.align, pst.justify,
                base.width(), base.height(), cw, chh);
            let x = if let Some(l) = cst.left {
                base.min.x + l.resolve(base.width())
            } else if let Some(r) = cst.right {
                base.max.x - r.resolve(base.width()) - cw
            } else {
                base.min.x + dx
            };
            let y = if let Some(t) = cst.top {
                base.min.y + t.resolve(base.height())
            } else if let Some(b) = cst.bottom {
                base.max.y - b.resolve(base.height()) - chh
            } else {
                base.min.y + dy
            };
            cw = cw.clamp(0.0, base.width());
            chh = chh.max(0.0);
            let r = egui::Rect::from_min_size(egui::pos2(x, y), egui::vec2(cw, chh))
                .intersect(base);
            if r.width() > 0.5 && r.height() > 0.5 {
                let cr = p.with_clip_rect(r);
                self.paint_layout_node(ui, &cr, r, ext, ch);
            }
        }
    }

    fn layout_row(&mut self, ui: &mut egui::Ui, p: &egui::Painter,
                  rect: egui::Rect, ext: &Extension, w: &WidgetDef,
                  st: &BoxStyle) {
        let mut flow: Vec<WidgetDef> = w.children.iter()
            .filter(|c| !is_absolute(c) && self.node_visible(ext, c))
            .cloned().collect();
        for ch in &mut flow { self.prune_hidden(ext, ch); }
        let n = flow.len();
        if n == 0 { return; }
        let gap = st.gap.unwrap_or(6.0);
        let avail_w = rect.width();
        let row_styles: Vec<BoxStyle> = flow.iter()
            .map(|ch| BoxStyle::parse(&ch.style)).collect();
        let margin_px_w: f32 = row_styles.iter()
            .map(|c| c.margin_l.px() + c.margin_r.px()).sum();
        let usable = (avail_w - gap * n.saturating_sub(1) as f32
            - margin_px_w).max(0.0);
        let mut fixed = Vec::with_capacity(n);
        let mut weights = Vec::with_capacity(n);
        let mut fixed_sum = 0.0f32;
        for ch in &flow {
            let cst = BoxStyle::parse(&ch.style);
            let basis = cst.width.or(cst.basis);
            let zero_basis = matches!(basis, Some(Len::Px(v)) if v <= 0.01)
                || matches!(basis, Some(Len::Pct(v)) if v <= 0.01);
            if let Some(wd) = basis {
                if zero_basis && cst.grow > 0.0 {
                    fixed.push(None);
                    weights.push(cst.grow);
                } else {
                    let mut fw = wd.resolve(avail_w).clamp(0.0, avail_w);
                    if let Some(minw) = cst.min_w { fw = fw.max(minw.resolve(avail_w)); }
                    if let Some(maxw) = cst.max_w { fw = fw.min(maxw.resolve(avail_w)); }
                    fixed.push(Some(fw));
                    // `flex: 1 1 60px`: the basis is the base size,
                    // grow still absorbs the leftover (the SpotZero
                    // seek bar shrank to its 60px basis).
                    let weight = if cst.basis.is_some() && cst.grow > 0.0 {
                        cst.grow
                    } else { 0.0 };
                    weights.push(weight);
                    fixed_sum += fw;
                }
            } else if cst.grow > 0.0 {
                fixed.push(None);
                weights.push(cst.grow);
            } else {
                // CSS flex:0 1 auto -> intrinsic content width.
                let iw = self.natural_node_width(p, ext, ch, avail_w).clamp(0.0, avail_w);
                fixed.push(Some(iw));
                weights.push(0.0);
                fixed_sum += iw;
            }
        }
        // Flex-shrink: items with shrink > 0 absorb the overflow (a
        // status line truncates like the web) instead of the last button
        // being clipped off the row. Intrinsic-width items only shrink
        // when CSS lets them below content size (min-width: 0 /
        // ellipsis), so buttons keep their label width.
        if fixed_sum > usable {
            let mut overflow = fixed_sum - usable;
            for _ in 0..4 {
                if overflow <= 0.0 { break; }
                let capacity: f32 = flow.iter().enumerate().map(|(i, ch)| {
                    let cst = BoxStyle::parse(&ch.style);
                    match fixed[i] {
                        Some(fw) if cst.shrink > 0.0
                            && (cst.width.is_some() || cst.basis.is_some()
                                || cst.ellipsis
                                || matches!(cst.min_w, Some(Len::Px(v)) if v <= 0.01)) => {
                            let floor = cst.min_w.map(|m| m.resolve(avail_w))
                                .unwrap_or(0.0);
                            (fw - floor).max(0.0) * cst.shrink
                        }
                        _ => 0.0,
                    }
                }).sum();
                if capacity <= 0.0 { break; }
                for (i, ch) in flow.iter().enumerate() {
                    let cst = BoxStyle::parse(&ch.style);
                    if let Some(fw) = fixed[i] {
                        if cst.shrink > 0.0
                            && (cst.width.is_some() || cst.basis.is_some()
                                || cst.ellipsis
                                || matches!(cst.min_w, Some(Len::Px(v)) if v <= 0.01)) {
                            let floor = cst.min_w.map(|m| m.resolve(avail_w))
                                .unwrap_or(0.0);
                            let reducible = (fw - floor).max(0.0);
                            fixed[i] = Some((fw - overflow * reducible
                                * cst.shrink / capacity).max(floor));
                        }
                    }
                }
                fixed_sum = fixed.iter().flatten().sum();
                overflow = (fixed_sum - usable).max(0.0);
            }
        }
        let remaining = (usable - fixed_sum).max(0.0);
        let widths = flex_row_widths(&fixed, &weights, remaining);
        let total_w: f32 = widths.iter().sum::<f32>()
            + gap * n.saturating_sub(1) as f32 + margin_px_w;
        // margin-left:auto pushes a toolbar item to the right edge.
        let mut auto_slots_w: Vec<bool> = Vec::with_capacity(2 * n);
        for c in &row_styles {
            auto_slots_w.push(c.margin_l.is_auto());
            auto_slots_w.push(c.margin_r.is_auto());
        }
        let auto_extra_w = auto_margin_shares(
            (avail_w - total_w).max(0.0), &auto_slots_w);
        let free = (avail_w - total_w
            - auto_extra_w.iter().sum::<f32>()).max(0.0);
        let has_grow = weights.iter().any(|w| *w > 0.0);
        // justify-content only distributes free space when no item grew.
        let (mut x, between) = if has_grow {
            (rect.min.x, gap)
        } else {
            match st.justify.unwrap_or(Justify::Start) {
                Justify::Center => (rect.min.x + free / 2.0, gap),
                Justify::End => (rect.min.x + free, gap),
                Justify::SpaceBetween if n > 1 => {
                    (rect.min.x, gap + free / (n - 1) as f32)
                }
                Justify::SpaceAround => {
                    let extra = free / n as f32;
                    (rect.min.x + extra / 2.0, gap + extra)
                }
                Justify::SpaceEvenly => {
                    let extra = free / (n + 1) as f32;
                    (rect.min.x + extra, gap + extra)
                }
                _ => (rect.min.x, gap),
            }
        };
        let parent_align = st.align.unwrap_or(Align::Stretch);
        for (i, ch) in flow.iter().enumerate() {
            let cst = BoxStyle::parse(&ch.style);
            x += cst.margin_l.px() + auto_extra_w[2 * i];
            let cw = widths[i].min((rect.max.x - x).max(0.0));
            if x > rect.max.x { break; }
            let align = cst.align_self.unwrap_or(parent_align);
            // Stretch only fills an auto cross size: an explicit height
            // (8px level bar in a 42px row) keeps its own box.
            let ch_h = match align {
                Align::Stretch if cst.height.is_none() => rect.height(),
                _ => {
                    let natural = if let Some(h) = cst.height {
                        h.resolve(rect.height())
                    } else {
                        estimate_node_height(ch, rect.height())
                    };
                    natural.clamp(0.0, rect.height())
                }
            };
            let cy = match align {
                Align::Center => rect.center().y - ch_h / 2.0,
                Align::End => rect.max.y - ch_h,
                _ => rect.min.y,
            };
            let r = egui::Rect::from_min_size(
                egui::pos2(x, cy), egui::vec2(cw, ch_h));
            if r.width() > 0.5 && r.height() > 0.5 {
                let cr = p.with_clip_rect(r.intersect(rect));
                self.paint_layout_node(ui, &cr, r, ext, ch);
            }
            x += cw + cst.margin_r.px() + auto_extra_w[2 * i + 1]
                + between;
        }
    }

    fn layout_grid(&mut self, ui: &mut egui::Ui, p: &egui::Painter,
                   rect: egui::Rect, ext: &Extension, w: &WidgetDef,
                   st: &BoxStyle) {
        let children: Vec<WidgetDef> = w.children.iter()
            .filter(|c| !is_absolute(c) && self.node_visible(ext, c))
            .cloned().collect();
        if children.is_empty() { return; }
        let n = children.len();
        let cols = st.columns.unwrap_or(2).clamp(1, 24);
        let rows = st.rows.unwrap_or_else(|| (n + cols - 1) / cols).max(1);
        let gap = st.gap.unwrap_or(6.0);
        let cw = ((rect.width() - gap * (cols as f32 - 1.0)) / cols as f32).max(0.0);
        let estimates: Vec<f32> = children.iter().map(|c| {
            let cst = BoxStyle::parse(&c.style);
            cst.height.map(|h| h.resolve(rect.height()))
                .unwrap_or_else(|| estimate_node_height(c, rect.height()))
        }).collect();
        let grows: Vec<f32> = children.iter()
            .map(|c| BoxStyle::parse(&c.style).grow.max(0.0)).collect();
        let row_heights = grid_row_heights(
            &estimates, &grows, cols, rows, rect.height(), gap);
        let mut row_y = Vec::with_capacity(rows);
        let mut y = rect.min.y;
        for h in &row_heights {
            row_y.push(y);
            y += h + gap;
        }
        for (i, child) in children.iter().enumerate().take(cols * rows) {
            let col = i % cols;
            let row = i / cols;
            let r = egui::Rect::from_min_size(
                egui::pos2(rect.min.x + col as f32 * (cw + gap),
                           row_y[row]),
                egui::vec2(cw, row_heights[row]));
            if r.width() > 0.5 && r.height() > 0.5 {
                let cr = p.with_clip_rect(r.intersect(rect));
                self.paint_layout_node(ui, &cr, r, ext, child);
            }
        }
    }

    fn layout_tabs(&mut self, ui: &mut egui::Ui, p: &egui::Painter,
                   rect: egui::Rect, ext: &Extension, w: &WidgetDef,
                   st: &BoxStyle) {
        let children: Vec<&WidgetDef> = w.children.iter()
            .filter(|c| !is_absolute(c)).collect();
        if children.is_empty() { return; }
        let header_h = 30.0f32.min(rect.height());
        let key = format!("{}/tabs/{}", ext.id,
                          if w.id.is_empty() { "root" } else { &w.id });
        let mut active: usize = self.inputs.get(&key)
            .and_then(|s| s.parse::<usize>().ok()).unwrap_or(0);
        if active >= children.len() { active = children.len() - 1; }
        let mut x = rect.min.x;
        let tab_font = sans(12.5);
        for (i, child) in children.iter().enumerate() {
            let label = if child.label.is_empty() { &child.id } else { &child.label };
            let tw = (text_width(p, label, tab_font.clone(), 0.0) + 22.0).max(36.0);
            let tr = egui::Rect::from_min_size(
                egui::pos2(x, rect.min.y),
                egui::vec2(tw.min((rect.max.x - x).max(0.0)), header_h - 3.0));
            if tr.width() <= 1.0 { break; }
            if std::env::var("CF_DEBUG_RECTS").is_ok() {
                eprintln!("tab {} {} {} {} {} {} {}", ext.id, w.id, i,
                          tr.min.x, tr.min.y, tr.max.x, tr.max.y);
            }
            let resp = ui.interact(
                tr, ui.id().with(("lay-tab", ext.id.as_str(), &key, i)),
                egui::Sense::click());
            if resp.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            let selected = i == active;
            if selected {
                p.rect_filled(tr, 4.0, alpha(ACCENT_CYAN, 18));
            } else if resp.hovered() {
                p.rect_filled(tr, 4.0, alpha(TEXT_PRIMARY, 14));
            }
            p.rect_stroke(tr, 4.0, egui::Stroke::new(1.0,
                if selected { alpha(ACCENT_CYAN, 170) } else { BORDER_COLOR }),
                egui::StrokeKind::Inside);
            p.text(tr.center(), egui::Align2::CENTER_CENTER,
                   fit_text(p, label, &tab_font, tr.width() - 8.0),
                   tab_font.clone(),
                   if selected { ACCENT_CYAN } else { TEXT_SECONDARY });
            if selected {
                p.rect_filled(
                    egui::Rect::from_min_size(
                        egui::pos2(tr.min.x + 4.0, tr.max.y),
                        egui::vec2((tr.width() - 8.0).max(0.0), 2.0)),
                    1.0, ACCENT_CYAN);
            }
            if resp.clicked() {
                active = i;
                self.inputs.insert(key.clone(), i.to_string());
            }
            x += tw + 4.0;
        }
        p.line_segment(
            [egui::pos2(rect.min.x, rect.min.y + header_h - 1.0),
             egui::pos2(rect.max.x, rect.min.y + header_h - 1.0)],
            egui::Stroke::new(1.0, alpha(BORDER_COLOR, 200)));
        self.inputs.insert(key, active.to_string());
        let body = egui::Rect::from_min_max(
            egui::pos2(rect.min.x, rect.min.y + header_h + 4.0), rect.max);
        if body.height() > 1.0 {
            if let Some(child) = children.get(active) {
                let cr = p.with_clip_rect(body);
                self.paint_layout_node(ui, &cr, body, ext, child);
            }
        }
        let _ = st;
    }

    fn layout_details(&mut self, ui: &mut egui::Ui, p: &egui::Painter,
                      rect: egui::Rect, ext: &Extension, w: &WidgetDef,
                      st: &BoxStyle) {
        let header_h = 24.0f32.min(rect.height());
        let key = if !w.state_key.is_empty() {
            format!("{}/state/{}", ext.id, w.state_key)
        } else {
            format!("{}/details/{}", ext.id,
                    if w.id.is_empty() { "root" } else { &w.id })
        };
        let default_open = sty_val(&w.style, &["open"]).and_then(|x| x.as_bool())
            .unwrap_or(false);
        let mut open = self.inputs.get(&key)
            .map(|s| s == "1").unwrap_or(default_open);
        let hr = egui::Rect::from_min_size(rect.min, egui::vec2(rect.width(), header_h));
        let resp = ui.interact(hr, ui.id().with(("lay-det", ext.id.as_str(), &key)),
                               egui::Sense::click());
        if std::env::var("CF_DEBUG_RECTS").is_ok() {
            eprintln!("details {} {} {} {} {} {}", ext.id, w.id, hr.min.x,
                      hr.min.y, hr.max.x, hr.max.y);
        }
        if resp.hovered() { ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand); }
        if resp.clicked() {
            open = !open;
            self.inputs.insert(key, if open { "1".into() } else { "0".into() });
        }
        // Web UA marker is a filled triangle, not a chevron.
        let arrow = if open { "\u{25bc}" } else { "\u{25b6}" };
        p.text(egui::pos2(hr.min.x + 2.0, hr.center().y),
               egui::Align2::LEFT_CENTER, arrow, sans(9.0),
               TEXT_SECONDARY);
        let fs = st.font_size.unwrap_or(13.0);
        let raw_label = if let Some(ctx) = self.item_stack.last() {
            apply_item_template(&w.label, &ctx.value)
        } else {
            w.label.clone()
        };
        let label = fit_text(p, &raw_label, &sans(fs), (hr.width() - 24.0).max(10.0));
        p.text(egui::pos2(hr.min.x + 18.0, hr.center().y), egui::Align2::LEFT_CENTER,
               label, sans(fs), st.color.unwrap_or(TEXT_PRIMARY));
        if !open || rect.height() <= header_h + 2.0 { return; }
        let body = egui::Rect::from_min_max(
            egui::pos2(rect.min.x, rect.min.y + header_h + 2.0), rect.max);
        let flow: Vec<&WidgetDef> = w.children.iter()
            .filter(|c| !is_absolute(c)).collect();
        if flow.is_empty() { return; }
        let gap = st.gap.unwrap_or(4.0);
        let avail = body.height();
        let total: f32 = flow.iter().map(|c| estimate_node_height(c, avail)).sum::<f32>()
            + gap * flow.len().saturating_sub(1) as f32;
        let mut y = body.min.y;
        for ch in flow {
            let h = estimate_node_height(ch, avail);
            if y + h > body.max.y && y > body.min.y { break; }
            let r = egui::Rect::from_min_size(egui::pos2(body.min.x, y),
                                              egui::vec2(body.width(), h.min(body.max.y-y)));
            if r.height() > 0.5 {
                let cr = p.with_clip_rect(r);
                self.paint_layout_node(ui, &cr, r, ext, ch);
            }
            y += h + gap;
            if y >= body.max.y { break; }
        }
        let _ = total;
    }

    /// `repeat`: one render of the child template per item of an action
    /// value. Every item gets its own state scope (`@item`) and a
    /// `$item:` context for paths and `{field}` labels.
    /// Bottom-up content height: containers sum their children before any
    /// top-down distribution, so nested columns get their real rect.
    fn intrinsic_height(&self, w: &WidgetDef, avail_w: f32) -> f32 {
        let st = BoxStyle::parse(&w.style);
        let gap = st.gap.unwrap_or(4.0);
        let body = match w.kind.as_str() {
            "row" => w.children.iter()
                .map(|c| self.intrinsic_height(c, avail_w)).fold(0.0, f32::max),
            "column" | "section" | "card" | "details" | "repeat" | "tabs" => {
                let (sum, n) = variant_children_height(
                    &w.children, avail_w,
                    &|c, a| self.intrinsic_height(c, a));
                sum + gap * n.saturating_sub(1) as f32
            }
            "grid" => {
                let cols = st.columns.unwrap_or(1).max(1);
                let mut rows = 0.0f32;
                for chunk in w.children.chunks(cols) {
                    rows += chunk.iter()
                        .map(|c| self.intrinsic_height(c, avail_w))
                        .fold(0.0, f32::max);
                }
                rows + gap * w.children.len().div_ceil(cols).saturating_sub(1) as f32
            }
            // estimate_node_height already adds the leaf's own padding
            // once; adding it again below made a padded chip 24.5px
            // tall inside a 20.5px row-repeat rect, so the row repeat
            // broke before painting its first item (workspace chips).
            _ => (estimate_node_height(w, avail_w.max(1.0))
                  - st.pad_t - st.pad_b).max(0.0),
        };
        let mut total = body + st.pad_t + st.pad_b;
        if let Some(h) = st.height {
            total = h.resolve(avail_w.max(total));
        }
        if let Some(minh) = st.min_h {
            total = total.max(minh.resolve(avail_w.max(total)));
        }
        if let Some(maxh) = st.max_h {
            total = total.min(maxh.resolve(avail_w.max(total)));
        }
        total
    }

    fn layout_repeat(&mut self, ui: &mut egui::Ui, p: &egui::Painter,
                     rect: egui::Rect, ext: &Extension, w: &WidgetDef,
                     st: &BoxStyle) {
        if w.children.is_empty()
            || (w.action.is_empty() && w.from_slot.is_empty()
                && w.data_key.is_empty()) {
            return;
        }
        let arr = if w.action.is_empty() && w.from_slot.is_empty() {
            // Nested repeat over an item field (`removed` tags inside
            // a result card): the parent repeat's item is the source.
            match self.item_stack.last()
                .and_then(|ctx| resolve_path(&ctx.value, &w.data_key)) {
                Some(serde_json::Value::Array(a)) => a.clone(),
                Some(v) => vec![v.clone()],
                None => Vec::new(),
            }
        } else if !w.from_slot.is_empty() {
            match self.slots.get(&format!("{}/{}", ext.id, w.from_slot)) {
                Some(v) if !w.data_key.is_empty() =>
                    data_array(v, &w.data_key, &w.style).unwrap_or_default(),
                Some(serde_json::Value::Array(a)) => a.clone(),
                Some(v) => vec![v.clone()],
                None => Vec::new(),
            }
        } else {
            // A query-bound repeat re-POSTs with the sibling inputs;
            // GET polling would overwrite the typed query's results
            // with backend defaults every poll tick.
            if w.query_inputs.is_empty() {
                self.ensure_value(ext, &w.action, w.poll_interval_ms);
            } else {
                self.ensure_query(ext, w);
            }
            let Some(value) = self.value_of(&ext.id, &w.action)
                .and_then(|s| s.value.clone()) else { return };
            data_array(&value, &w.data_key, &w.style).unwrap_or_default()
        };
        let arr = if w.filter_input.is_empty() { arr } else {
            let query = self.inputs
                .get(&format!("{}/{}", ext.id, w.filter_input))
                .cloned().unwrap_or_default();
            filter_data_rows(arr, &query)
        };
        if arr.is_empty() {
            // Result-empty copy speaks only once the click result
            // landed; the static empty copy owns the initial paint.
            let slot_present = !w.from_slot.is_empty() && self.slots
                .contains_key(&format!("{}/{}", ext.id, w.from_slot));
            let keys: &[&str] = if slot_present {
                &["empty_text_result", "empty_text", "emptyText"]
            } else { &["empty_text", "emptyText"] };
            if let Some(text) = sty_val(&w.style, keys)
                .and_then(|x| x.as_str()) {
                if !text.is_empty() {
                    self.paint_empty_text(ui, p, rect, text, &w.style);
                }
            }
            return;
        }
        let id_field = sty_val(&w.style, &["item_id", "itemId"])
            .and_then(|x| x.as_str()).unwrap_or("id");
        let max_items = sty_val(&w.style, &["max_items", "maxItems"])
            .and_then(parse_f32_value).unwrap_or(50.0) as usize;
        let gap = st.gap.unwrap_or(4.0);
        // Row repeat (tag chips): items flow left-to-right and wrap,
        // like the web flex-wrap tag row, not a vertical list.
        if sty_val(&w.style, &["direction"]).and_then(|x| x.as_str())
            == Some("row") {
            let mut x = rect.min.x;
            let mut y = rect.min.y;
            let mut row_h = 0.0f32;
            for (index, item) in arr.iter().take(max_items).enumerate() {
                let mut children = w.children.clone();
                for child in &mut children {
                    scope_item_ids(child, &index.to_string());
                    if child.label.contains('{') {
                        child.label = apply_item_template(&child.label, item);
                    }
                }
                let width: f32 = children.iter()
                    .map(|c| estimate_node_width(p, c, rect.width()))
                    .sum::<f32>()
                    + gap * children.len().saturating_sub(1) as f32;
                let height: f32 = children.iter()
                    .map(|c| self.intrinsic_height(c, rect.width()))
                    .fold(0.0f32, f32::max).max(16.0);
                if x + width > rect.max.x + 0.5 && x > rect.min.x {
                    x = rect.min.x;
                    y += row_h + gap;
                    row_h = 0.0;
                }
                if y + height > rect.max.y + 0.5 { break; }
                let item_rect = egui::Rect::from_min_size(
                    egui::pos2(x, y), egui::vec2(width, height));
                self.item_stack.push(ItemCtx {
                    id: index.to_string(), value: item.clone() });
                let template = WidgetDef {
                    kind: "row".into(), children,
                    style: serde_json::json!({ "gap": gap }),
                    ..Default::default()
                };
                let inner_style = BoxStyle::parse(&template.style);
                self.layout_row(ui, p, item_rect, ext, &template,
                                &inner_style);
                self.item_stack.pop();
                x += width + gap;
                row_h = row_h.max(height);
            }
            return;
        }
        let avail = rect.height();
        let mut y = rect.min.y;
        for (index, item) in arr.iter().take(max_items).enumerate() {
            if y >= rect.max.y - 1.0 { break; }
            let item_id = resolve_path(item, id_field).map(scalar_text)
                .filter(|s| !s.is_empty()).unwrap_or_else(|| index.to_string());
            let suffix: String = item_id.chars()
                .map(|c| if c.is_alphanumeric() || c == '-' || c == '_' { c } else { '_' })
                .collect();
            let mut children = w.children.clone();
            for child in &mut children {
                scope_item_ids(child, &suffix);
            }
            let height: f32 = children.iter()
                .map(|c| self.intrinsic_height(c, rect.width())).sum::<f32>()
                + gap * children.len().saturating_sub(1) as f32;
            let h = height.max(24.0);
            let item_rect = egui::Rect::from_min_size(
                egui::pos2(rect.min.x, y), egui::vec2(rect.width(), h));
            // Row click stores the item in a slot (history row loads
            // the capture into the editor). Registered before the
            // children so a delete button inside wins its own rect.
            if let Some(slot) = sty_val(&w.style, &["item_slot"])
                .and_then(|x| x.as_str()) {
                let resp = ui.interact(item_rect,
                    ui.id().with(("repeat-item", ext.id.as_str(), &w.id, index)),
                    egui::Sense::click());
                if resp.hovered() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                if resp.clicked() {
                    self.slots.insert(
                        format!("{}/{}", ext.id, slot), item.clone());
                }
            }
            self.item_stack.push(ItemCtx { id: item_id, value: item.clone() });
            if std::env::var("CF_DEBUG_RECTS").is_ok() && index < 6 {
                eprintln!("repeat {} rect={:?} item={} intrinsic={} allocated={}",
                          w.id, rect, index, height, h);
            }
            let template = WidgetDef {
                kind: "column".into(),
                children,
                style: serde_json::json!({ "gap": gap }),
                ..Default::default()
            };
            let inner_style = BoxStyle::parse(&template.style);
            self.layout_column(ui, p, item_rect, ext, &template, &inner_style);
            self.item_stack.pop();
            y += h + gap;
        }
    }

    fn color_when(&self, ext_id: &str, w: &WidgetDef,
                  fallback: egui::Color32) -> egui::Color32 {
        resolve_color_when(&w.style, &self.inputs, ext_id, fallback)
    }

    fn paint_layout_leaf(&mut self, ui: &mut egui::Ui, p: &egui::Painter,
                         rect: egui::Rect, ext: &Extension, w: &WidgetDef,
                         st: &BoxStyle) {
        self.handle_file_drop(ui, rect, ext, w);
        let mix = (rect.min.x.to_bits() as u64) << 32
            ^ (rect.min.y.to_bits() as u64)
            ^ ((rect.width().to_bits() as u64).rotate_left(13))
            ^ (rect.height().to_bits() as u64).rotate_left(29);
        self.frame_hash = (self.frame_hash ^ mix).wrapping_mul(1099511628211);
        let kind = w.kind.as_str();
        self.seen_widgets.insert(format!("{}/{}", ext.id, w.id));
        if std::env::var("CF_DEBUG_RECTS").is_ok() {
            eprintln!("leaf {} {} {} {} {} {} {}", ext.id, w.id, kind,
                      rect.min.x, rect.min.y, rect.max.x, rect.max.y);
        }
        let content = rect;
        let custom_text = matches!(kind, "heading" | "title" | "paragraph" |
                                         "subtitle" | "muted" | "caption");
        let no_sublabel = custom_text || matches!(kind, "button" | "image" |
                                             "textarea" |
                                             "checkbox" | "toggle" | "switch" |
                                             "icon" | "icon_button" | "iconbutton" |
                                             "count" | "choice" | "audio_time" |
                                             "media_list" | "image_grid" | "dot" |
                                             "badge");
        let mut body = content;
        if !no_sublabel && !w.label.is_empty() {
            let lf = mono(8.5);
            let label = fit_spaced(p, &w.label.to_uppercase(), &lf, 1.5, body.width());
            // Web .widget-sub-label is always --text-secondary; a
            // chart's style color is the line color, not the label.
            let label_color = if kind == "chart" {
                TEXT_SECONDARY
            } else {
                st.color.unwrap_or(TEXT_SECONDARY)
            };
            draw_spaced(p, egui::pos2(body.min.x, body.min.y), &label,
                        lf, label_color, 1.5);
            body.min.y += 14.0;
            if body.height() <= 1.0 { return; }
        }
        match kind {
            "button" => {
                let busy = self.is_pending(&ext.id, &w.action);
                let slot_label = if w.from_slot.is_empty()
                    || !w.slot_payload.is_empty()
                    || !w.local_action.is_empty() { String::new() } else {
                    self.slots.get(&format!("{}/{}", ext.id, w.from_slot))
                        .and_then(|v| {
                            let target = if w.value_path.is_empty() { v.clone() }
                                else { resolve_path(v, &w.value_path).cloned()
                                       .unwrap_or(serde_json::Value::Null) };
                            let txt = scalar_text(&target);
                            if txt.is_empty() { None } else { Some(txt) }
                        }).unwrap_or_default()
                };
                // Live label from a watched action (table header
                // totals: `<strong id=cpu-total>` inside the th).
                let watch_label = if w.watch_action.is_empty() {
                    String::new()
                } else {
                    self.ensure_value(ext, &w.watch_action,
                                      w.poll_interval_ms);
                    self.value_of(&ext.id, &w.watch_action)
                        .and_then(|sv| {
                            let base = if w.value_path.starts_with("$response") {
                                sv.response.clone()
                            } else { sv.value.clone() };
                            base.and_then(|v| leaf_value_text(w, &v))
                        }).unwrap_or_default()
                };
                // Sort header arrow follows the state once clicked
                // (converter bakes the web's initial ▾/▴ in the label).
                let sort_arrow_label = |text: String| -> String {
                    if w.state_key.is_empty() || w.state_cycle.len() != 2 {
                        return text;
                    }
                    let cur = self.inputs.get(&format!(
                        "{}/state/{}", ext.id, w.state_key))
                        .cloned().unwrap_or_default();
                    if cur.is_empty() || cur == "0" { return text; }
                    let base = text.trim_end_matches(['\u{25be}', '\u{25b4}'])
                        .trim_end().to_string();
                    if cur == w.state_cycle[0] {
                        format!("{base} \u{25b4}")
                    } else if cur == w.state_cycle[1] {
                        format!("{base} \u{25be}")
                    } else { base }
                };
                let label = if busy { "…".to_string() }
                    else if !watch_label.is_empty() {
                        sort_arrow_label(watch_label)
                    }
                    else if !slot_label.is_empty() {
                        format!("{slot_label} {}", w.label).trim().to_string()
                    }
                    else if w.label.is_empty() { w.action.clone() }
                    else {
                        // Repeat-row button labels carry item
                        // templates (`{pinned?Unpin:Pin}`); painting
                        // the raw template truncated it to `{pinne…`.
                        let raw = match self.item_stack.last() {
                            Some(ctx) if w.label.contains('{') =>
                                apply_item_template(&w.label, &ctx.value),
                            _ => w.label.clone(),
                        };
                        sort_arrow_label(raw)
                    };
                let resp = ui.interact(
                    body, ui.id().with(("lay-btn", ext.id.as_str(), &w.id,
                                         body.min.x as i32, body.min.y as i32)),
                    egui::Sense::click());
                // Web :disabled: only the declared :disabled opacity
                // dims (none declared = full opacity); no hover lift,
                // no fire while disabled.
                let disabled = self.widget_disabled(ext, w);
                let opacity = button_opacity(&st, disabled);
                let hovered = resp.hovered() && !disabled;
                if hovered {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                if std::env::var("CF_DEBUG_TEXT").is_ok() {
                    eprintln!("btn {} hovered={} clicked={} down_on={}",
                              w.id, resp.hovered(), resp.clicked(),
                              resp.is_pointer_button_down_on());
                }
                let held = self.hold_button(&ext.id, w, &resp, &label);
                let fg = dim(st.color.unwrap_or(ACCENT_CYAN), opacity);
                let bg = dim(st.bg.unwrap_or_else(|| alpha(ACCENT_CYAN, 15)),
                             opacity);
                let border = dim(st.border
                    .unwrap_or_else(|| alpha(ACCENT_CYAN, 38)), opacity);
                let radius = st.radius.unwrap_or(2.0);
                let no_box = st.border_w == Some(0.0) && bg.a() == 0;
                if !no_box {
                    p.rect_filled(body, radius, if held {
                        alpha(fg, 64)
                    } else if hovered {
                        alpha(fg, 38)
                    } else { bg });
                }
                if st.border_w != Some(0.0) {
                    if st.border_dashed {
                        paint_dashed_rect(p, body, st.border_w.unwrap_or(1.0),
                            radius, if hovered { fg } else { border });
                    } else {
                        p.rect_stroke(body, radius,
                            egui::Stroke::new(st.border_w.unwrap_or(1.0),
                                if hovered { fg } else { border }),
                            egui::StrokeKind::Inside);
                    }
                }
                let fs = st.font_size.unwrap_or(11.0);
                let font = button_font(&st, fs);
                // Inline painted runs (kbd chips) replace the flat
                // label only while it is the static label, not a
                // busy/watch/slot replacement.
                if !w.label_segments.is_empty() && label == w.label {
                    let base_mono = st.mono.unwrap_or(true);
                    let total = label_segments_width(
                        p, &w.label_segments, fs, base_mono);
                    let start_x = match st.text_align {
                        Some(Align::Start) => body.min.x + st.pad_l.max(7.0),
                        Some(Align::End) =>
                            body.max.x - st.pad_r.max(7.0) - total,
                        _ => body.center().x - total / 2.0,
                    };
                    paint_label_segments(p, start_x, body.center().y,
                        &w.label_segments, fs, base_mono, fg, opacity);
                } else {
                // A one-glyph button (↑, ↻) never ellipsizes to dots.
                let txt = if label.chars().count() <= 2 { label.clone() }
                    else { fit_text(p, &label, &font, (body.width() - 8.0).max(0.0)) };
                // CSS text-align: a pick button reads left, not centred.
                match st.text_align {
                    Some(Align::Start) => self.draw_rich_text(
                        ui, p, egui::pos2(body.min.x + st.pad_l.max(7.0),
                                          body.center().y),
                        egui::Align2::LEFT_CENTER, &txt, font, fg),
                    Some(Align::End) => self.draw_rich_text(
                        ui, p, egui::pos2(body.max.x - st.pad_r.max(7.0),
                                          body.center().y),
                        egui::Align2::RIGHT_CENTER, &txt, font, fg),
                    _ => self.draw_rich_text(
                        ui, p, body.center(), egui::Align2::CENTER_CENTER,
                        &txt, font, fg),
                }
                }
                // A hold button's phases replace the click action.
                if resp.clicked() && !disabled
                    && w.press_action.is_empty() && w.release_action.is_empty() {
                    self.trigger_widget_action(&ext.id, w, &label, None);
                }
                // Debounced autosave: run the action when a mapped input
                // changes, so editors save without an explicit press.
                if w.auto_run && !w.input_map.is_empty() {
                    let mut sig = String::new();
                    for (k, wid) in &w.input_map {
                        sig.push_str(k);
                        sig.push('=');
                        sig.push_str(self.inputs
                            .get(&format!("{}/{}", ext.id, wid))
                            .map(|s| s.as_str()).unwrap_or(""));
                        sig.push(';');
                    }
                    let key = format!("{}/autorun/{}", ext.id, w.id);
                    let (cur, at, last) = match self.autorun.get(&key).cloned() {
                        Some(v) => v,
                        None => {
                            self.autorun.insert(key.clone(),
                                (sig.clone(), self.frames, sig.clone()));
                            (sig.clone(), self.frames, sig.clone())
                        }
                    };
                    let mut fire = false;
                    if cur != sig {
                        if std::env::var("CF_DEBUG_TEXT").is_ok() {
                            eprintln!("autorun-change {} {cur:?} -> {sig:?}", w.id);
                        }
                        self.autorun.insert(key, (sig.clone(), self.frames, last));
                    } else if last != sig && self.frames.saturating_sub(at) > 24 {
                        self.autorun.insert(key, (sig.clone(), at, sig.clone()));
                        fire = true;
                    }
                    if fire {
                        if std::env::var("CF_DEBUG_TEXT").is_ok() {
                            eprintln!("autorun {} {sig}", w.id);
                        }
                        self.trigger_widget_action(&ext.id, w, &label, None);
                    }
                }
                return;
            }
            "icon_button" | "iconbutton" => {
                let disabled = self.widget_disabled(ext, w);
                let resp = ui.interact(
                    body, ui.id().with(("lay-iconbtn", ext.id.as_str(), &w.id,
                                         body.min.x as i32, body.min.y as i32)),
                    egui::Sense::click());
                if resp.hovered() && !disabled {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                let hovered = resp.hovered() && !disabled;
                // Live disabled (slot/data gate) dims only by the
                // declared :disabled opacity; enabled paints base.
                let opacity = button_opacity(&st, disabled);
                let fg = dim(st.color.unwrap_or(
                    if hovered { ACCENT_CYAN } else { TEXT_SECONDARY }),
                    opacity);
                let bg = dim(st.bg.unwrap_or(if hovered {
                    alpha(ACCENT_CYAN, 30)
                } else { egui::Color32::TRANSPARENT }), opacity);
                let border = dim(st.border.unwrap_or(if hovered {
                    ACCENT_CYAN
                } else { alpha(ACCENT_CYAN, 38) }), opacity);
                let radius = st.radius.unwrap_or(4.0);
                if bg.a() > 0 || hovered {
                    p.rect_filled(body, radius, bg);
                }
                if st.border.is_some() || hovered || st.border_w.is_some() {
                    p.rect_stroke(body, radius,
                        egui::Stroke::new(st.border_w.unwrap_or(1.0), border),
                        egui::StrokeKind::Inside);
                }
                let icon_name = if w.audio_action == "toggle_pause" {
                    let st_audio = self.audio.state();
                    if st_audio.status == "playing" { "pause".to_string() }
                    else { "play".to_string() }
                } else if w.audio_action == "mute" {
                    if self.audio.state().muted { "volume-x".to_string() }
                    else { "volume-2".to_string() }
                } else if w.window_action == "toggle"
                    && self.floating.as_ref().map(|f| f.ext_id.as_str())
                        == Some(ext.id.as_str()) {
                    "minimize-2".to_string()
                } else if w.window_action == "toggle" && w.icon == "maximize-2" {
                    "maximize-2".to_string()
                } else {
                    w.icon.clone()
                };
                let icon = feather::normalize(&icon_name)
                    .unwrap_or_else(|| "settings".to_string());
                // Explicit icon_size is the feather width attribute
                // (16 in the web markup); only fall back to a scaled
                // font-size when the manifest declares neither.
                let sz = st.icon_size.unwrap_or_else(||
                        st.font_size.unwrap_or(15.0) * 0.85);
                if self.is_pending(&ext.id, &w.action) {
                    p.text(body.center(), egui::Align2::CENTER_CENTER, "…",
                           sans(sz.max(11.0)), fg);
                } else {
                    let g = icon_glyph_fit(body, &st, sz);
                    feather::draw_wh(p, &icon, body.center(), g, g, fg);
                }
                let label = if w.label.is_empty() { w.action.clone() } else { w.label.clone() };
                self.hold_button(&ext.id, w, &resp, &label);
                if resp.clicked() && !disabled
                    && w.press_action.is_empty() && w.release_action.is_empty() {
                    self.trigger_widget_action(&ext.id, w, &label, None);
                }
                return;
            }
            "choice" => {
                let key = format!("{}/{}", ext.id, w.id);
                let opts = &w.options;
                if opts.is_empty() {
                    p.text(egui::pos2(body.min.x, body.center().y),
                           egui::Align2::LEFT_CENTER, "(no options)",
                           mono(10.5), TEXT_SECONDARY);
                    return;
                }
                let opt_val = |v: &serde_json::Value| match v {
                    serde_json::Value::String(s) => s.clone(),
                    other => other.to_string(),
                };
                if !self.inputs.contains_key(&key) {
                    let init = if !w.default_value.is_empty() {
                        let dv = w.default_value.clone();
                        if opts.iter().any(|(_, v)| opt_val(v) == dv) {
                            dv
                        } else {
                            opts.iter().find(|(l, _)| l == &dv)
                                .map(|(_, v)| opt_val(v))
                                .unwrap_or_else(|| opt_val(&opts[0].1))
                        }
                    } else { opt_val(&opts[0].1) };
                    self.inputs.insert(key.clone(), init);
                }
                if !w.from_slot.is_empty() {
                    if let Some(v) = self.slots.get(
                            &format!("{}/{}", ext.id, w.from_slot)) {
                        let target = if w.value_path.is_empty() { v.clone() }
                            else { resolve_path(v, &w.value_path).cloned()
                                   .unwrap_or(serde_json::Value::Null) };
                        let txt = scalar_text(&target);
                        if !txt.is_empty() {
                            self.inputs.insert(key.clone(), txt);
                        }
                    }
                }
                let cur_val = self.inputs.get(&key).cloned().unwrap_or_default();
                let mut idx = opts.iter().position(|(l, v)| {
                    opt_val(v) == cur_val || l == &cur_val
                }).unwrap_or(0);
                let cur_label = opts[idx].0.clone();
                let resp = ui.interact(
                    body, ui.id().with(("lay-choice", ext.id.as_str(), &w.id)),
                    egui::Sense::click());
                if resp.hovered() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                let fg = st.color.unwrap_or(TEXT_PRIMARY);
                let bg = st.bg.unwrap_or(BG_PRIMARY);
                let border = if resp.hovered() { ACCENT_CYAN }
                    else { st.border.unwrap_or(BORDER_COLOR) };
                let radius = st.radius.unwrap_or(4.0);
                p.rect_filled(body, radius, bg);
                p.rect_stroke(body, radius,
                    egui::Stroke::new(st.border_w.unwrap_or(1.0), border),
                    egui::StrokeKind::Inside);
                let fs = st.font_size.unwrap_or(11.0);
                let font = button_font(&st, fs);
                // UA select text starts ~5.5px inside the padding
                // edge (buscador pad 6 -> ink at 11, dictado pad 5
                // -> 11); a fixed 8px inset started it 3px early.
                p.text(egui::pos2(body.min.x + st.pad_l + 5.5, body.center().y),
                       egui::Align2::LEFT_CENTER,
                       fit_text(p, &cur_label, &font,
                                (body.width() - st.pad_l - 24.0).max(10.0)),
                       font, fg);
                draw_select_arrow(p, body, fg);
                if resp.clicked() {
                    idx = (idx + 1) % opts.len();
                    self.inputs.insert(key, opt_val(&opts[idx].1));
                }
                return;
            }
            "audio_time" => {
                let ast = self.audio.state();
                let txt = format!("{} / {}", fmt_audio_time(ast.position),
                                  fmt_audio_time(ast.duration));
                let fs = st.font_size.unwrap_or(11.0);
                let font = sans(fs);
                let col = st.color.unwrap_or(TEXT_MUTED);
                p.text(egui::pos2(body.min.x, body.center().y),
                       egui::Align2::LEFT_CENTER,
                       fit_text(p, &txt, &font, body.width()), font, col);
                return;
            }
            "media_list" => {
                self.paint_media_list(ui, p, body, ext, w, st);
                return;
            }
            "qr" => {
                // QR rendered from an SVG string (rect modules in a path):
                // a generic primitive for any extension that returns qr_svg.
                if !w.action.is_empty() {
                    self.ensure_value(ext, &w.action, w.poll_interval_ms);
                }
                let target = self.value_of(&ext.id, &w.action)
                    .and_then(|s| s.value.clone())
                    .map(|v| {
                        if w.value_path.is_empty() { v }
                        else { resolve_path(&v, &w.value_path).cloned().unwrap_or(v) }
                    })
                    .unwrap_or(serde_json::Value::Null);
                // A matrix of modules (rows of 0/1) draws directly; a string
                // is an SVG.
                if let Some(rows) = target.as_array() {
                    let n = rows.len();
                    let cols = rows.iter()
                        .map(|r| r.as_array().map(|a| a.len()).unwrap_or(0))
                        .max().unwrap_or(0);
                    if n == 0 || cols == 0 {
                        p.text(body.center(), egui::Align2::CENTER_CENTER,
                               "(sin QR)", mono(10.0), TEXT_SECONDARY);
                        return;
                    }
                    let side = body.width().min(body.height());
                    let qr = egui::Rect::from_min_size(body.min, egui::vec2(side, side));
                    p.rect_filled(qr, 2.0, egui::Color32::WHITE);
                    let cell = side / cols.max(n) as f32;
                    let fg = st.color.unwrap_or(egui::Color32::BLACK);
                    for (ri, row) in rows.iter().enumerate() {
                        let Some(cells) = row.as_array() else { continue };
                        for (ci, v) in cells.iter().enumerate() {
                            let on = v.as_i64().unwrap_or(0) != 0
                                || v.as_bool().unwrap_or(false);
                            if on {
                                p.rect_filled(egui::Rect::from_min_size(
                                    egui::pos2(qr.min.x + ci as f32 * cell,
                                               qr.min.y + ri as f32 * cell),
                                    egui::vec2(cell, cell)), 0.0, fg);
                            }
                        }
                    }
                    if std::env::var("CF_DEBUG_RECTS").is_ok() {
                        eprintln!("qr_matrix {n}x{cols} side={side} at {} {}",
                                  qr.min.x, qr.min.y);
                    }
                    return;
                }
                let svg = target.as_str().map(|s| s.to_string()).unwrap_or_default();
                if svg.trim().is_empty() {
                    p.text(body.center(), egui::Align2::CENTER_CENTER,
                           "(sin QR)", mono(10.0), TEXT_SECONDARY);
                    return;
                }
                if std::env::var("CF_DEBUG_RECTS").is_ok() {
                    eprintln!("qr_svg len={} head={:?}", svg.len(),
                              &svg[..svg.len().min(60)]);
                }
                let dim = |key: &str| -> f32 {
                    let pat = format!("{key}=\"");
                    svg.find(&pat).and_then(|i| {
                        let rest = &svg[i + pat.len()..];
                        rest.split('"').next()
                            .and_then(|v| v.split_whitespace().last())
                            .and_then(|v| v.parse::<f32>().ok())
                    }).unwrap_or(0.0)
                };
                let (vw, vh) = if svg.contains("viewBox") {
                    let pat = "viewBox=\"";
                    svg.find(pat).and_then(|i| {
                        let rest = &svg[i + pat.len()..];
                        let vals: Vec<f32> = rest.split('"').next().unwrap_or("")
                            .split_whitespace().filter_map(|x| x.parse().ok()).collect();
                        if vals.len() == 4 { Some((vals[2], vals[3])) } else { None }
                    }).unwrap_or((dim("width"), dim("height")))
                } else { (dim("width"), dim("height")) };
                if vw <= 0.0 || vh <= 0.0 { return; }
                let side = body.width().min(body.height());
                // Anchor left: a QR is more useful fully visible than centered
                // in a rect the layout may have sized oddly.
                let origin = egui::pos2(body.min.x, body.min.y);
                let scale = side / vw.max(vh);
                let qr_rect = egui::Rect::from_min_size(origin, egui::vec2(vw * scale, vh * scale));
                p.rect_filled(qr_rect, 2.0, egui::Color32::WHITE);
                let fg = st.color.unwrap_or(egui::Color32::BLACK);
                // Every <path d="..."> subpath is an axis-aligned module.
                for part in svg.split("<path").skip(1) {
                    let Some(dstart) = part.find("d=\"") else { continue };
                    let d = &part[dstart + 3..];
                    for r in qr_rects(d.split('"').next().unwrap_or("")) {
                        p.rect_filled(egui::Rect::from_min_max(
                            origin + r.min.to_vec2() * scale,
                            origin + r.max.to_vec2() * scale), 0.0, fg);
                    }
                }
                return;
            }
            "file_list" => {
                // Native file browser: dirs navigate, files fill `fill_input`
                // and leave {name, data_url, path} in `slot`.
                let dir_key = format!("{}/{}", ext.id,
                    if w.path_input.is_empty() { &w.id } else { &w.path_input });
                let mut dir = self.inputs.get(&dir_key).cloned().unwrap_or_default();
                if dir.is_empty() {
                    dir = std::env::var("USERPROFILE")
                        .or_else(|_| std::env::var("HOME"))
                        .unwrap_or_else(|_| "C:\\".into());
                    self.inputs.insert(dir_key.clone(), dir.clone());
                }
                let scroll_key = format!("{}/scroll/{}", ext.id, w.id);
                let mut scroll = self.inputs.get(&scroll_key)
                    .and_then(|s| s.parse::<f32>().ok()).unwrap_or(0.0);
                let row_h = 20.0f32;
                let clip = p.with_clip_rect(body);
                // Up row.
                let up_rect = egui::Rect::from_min_size(body.min,
                    egui::vec2(body.width(), row_h));
                let up = ui.interact(up_rect,
                    ui.id().with(("fl-up", ext.id.as_str(), &w.id)),
                    egui::Sense::click());
                if up.hovered() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                    clip.rect_filled(up_rect, 3.0, alpha(TEXT_PRIMARY, 12));
                }
                feather::draw(&clip, "corner-up-left",
                    egui::pos2(up_rect.min.x + 8.0, up_rect.center().y), 11.0, TEXT_SECONDARY);
                clip.text(egui::pos2(up_rect.min.x + 20.0, up_rect.center().y),
                    egui::Align2::LEFT_CENTER,
                    fit_text(&clip, "..", &mono(10.5), up_rect.width() - 24.0),
                    mono(10.5), TEXT_SECONDARY);
                if up.clicked() {
                    if let Some(parent) = std::path::Path::new(&dir).parent() {
                        self.inputs.insert(dir_key.clone(), parent.to_string_lossy().into_owned());
                    }
                }
                // Entries: dirs first, then files.
                let mut entries: Vec<(String, String, bool, u64)> = Vec::new();
                if let Ok(rd) = std::fs::read_dir(&dir) {
                    for e in rd.flatten() {
                        let path = e.path();
                        let name = e.file_name().to_string_lossy().into_owned();
                        if name.starts_with('.') { continue; }
                        let is_dir = path.is_dir();
                        let size = e.metadata().map(|m| m.len()).unwrap_or(0);
                        entries.push((name, path.to_string_lossy().into_owned(), is_dir, size));
                    }
                }
                entries.sort_by(|a, b| b.2.cmp(&a.2).then(a.0.to_lowercase().cmp(&b.0.to_lowercase())));
                if ui.rect_contains_pointer(body) {
                    let delta = ui.input(|i| i.smooth_scroll_delta.y);
                    if delta != 0.0 {
                        scroll = (scroll - delta).max(0.0);
                        self.inputs.insert(scroll_key.clone(), format!("{scroll}"));
                    }
                }
                let list_top = body.min.y + row_h + 2.0;
                let avail = (body.max.y - list_top).max(row_h);
                let max_scroll = (entries.len() as f32 * row_h - avail).max(0.0);
                scroll = scroll.clamp(0.0, max_scroll);
                for (i, (name, path, is_dir, size)) in entries.iter().enumerate() {
                    let y = list_top + i as f32 * row_h - scroll;
                    if y + row_h < list_top || y > body.max.y { continue; }
                    let r = egui::Rect::from_min_size(egui::pos2(body.min.x, y),
                        egui::vec2(body.width(), row_h - 1.0));
                    if std::env::var("CF_DEBUG_RECTS").is_ok() {
                        eprintln!("file {} {} {i} {name} {} {} {} {}", ext.id,
                                  w.id, r.min.x, r.min.y, r.max.x, r.max.y);
                    }
                    let resp = ui.interact(r,
                        ui.id().with(("fl-row", ext.id.as_str(), &w.id, i)),
                        egui::Sense::click());
                    if resp.hovered() {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                        clip.rect_filled(r, 3.0, alpha(TEXT_PRIMARY, 12));
                    }
                    feather::draw(&clip, if *is_dir { "folder" } else { "file" },
                        egui::pos2(r.min.x + 8.0, r.center().y), 11.0,
                        if *is_dir { ACCENT_CYAN } else { TEXT_SECONDARY });
                    let size_lbl = if *is_dir { String::new() } else { fmt_bytes(*size as f32) };
                    let name_w = r.width() - 24.0
                        - if size_lbl.is_empty() { 0.0 } else { 58.0 };
                    clip.text(egui::pos2(r.min.x + 20.0, r.center().y),
                        egui::Align2::LEFT_CENTER,
                        fit_text(&clip, name, &mono(10.5), name_w),
                        mono(10.5), if *is_dir { TEXT_PRIMARY } else { TEXT_SECONDARY });
                    if !size_lbl.is_empty() {
                        clip.text(egui::pos2(r.max.x - 6.0, r.center().y),
                            egui::Align2::RIGHT_CENTER, size_lbl, mono(9.0),
                            alpha(TEXT_SECONDARY, 170));
                    }
                    if resp.clicked() {
                        if *is_dir {
                            self.inputs.insert(dir_key.clone(), path.clone());
                        } else {
                            if std::env::var("CF_DEBUG_TEXT").is_ok() {
                                eprintln!("file clicked {} slot={} fill={}",
                                          path, w.slot, w.fill_input);
                            }
                            if !w.fill_input.is_empty() {
                                self.inputs.insert(format!("{}/{}", ext.id, w.fill_input),
                                                   path.clone());
                            }
                            if !w.slot.is_empty() {
                                if let Ok(bytes) = std::fs::read(path) {
                                    let data_url = format!("data:{};base64,{}",
                                        mime_for_name(name), encode_base64(&bytes));
                                    self.slots.insert(format!("{}/{}", ext.id, w.slot),
                                        serde_json::json!({"name": name, "path": path,
                                                           "data_url": data_url}));
                                }
                            }
                        }
                    }
                }
                if entries.is_empty() {
                    clip.text(egui::pos2(body.min.x + 4.0, list_top),
                        egui::Align2::LEFT_TOP, "(carpeta vacía o sin acceso)",
                        mono(10.0), TEXT_SECONDARY);
                }
                return;
            }
            "terminal_live" => {
                // Focused typing polls fast so PTY echo feels direct;
                // idle terminals keep the converter's cadence.
                let poll = if self.term_focused {
                    Some(120)
                } else { w.poll_interval_ms };
                if !w.action.is_empty() && w.method == "POST" {
                    let body = if w.data.is_null() {
                        serde_json::json!({})
                    } else { w.data.clone() };
                    self.ensure_value_post(ext, &w.action, body, poll);
                } else if !w.action.is_empty() {
                    self.ensure_value(ext, &w.action, poll);
                }
                let val = self.value_of(&ext.id, &w.action)
                    .and_then(|s| s.value.clone());
                if let Some(v) = val.as_ref() {
                    // PTY polls deliver incremental output: append each new
                    // (seq, gen) chunk to a local scrollback instead of
                    // replacing what is already on screen.
                    let seq = v.get("seq").and_then(|x| x.as_i64()).unwrap_or(0);
                    let gen = v.get("gen").and_then(|x| x.as_u64()).unwrap_or(0);
                    let reset = v.get("reset").and_then(|x| x.as_bool()).unwrap_or(false);
                    let key = format!("{}/{}", ext.id, w.id);
                    let prev = self.term_last.get(&key).copied();
                    let path = if w.value_path.is_empty() { "output" } else { &w.value_path };
                    let chunk = resolve_path(v, path).and_then(|x| x.as_str())
                        .unwrap_or("");
                    // The PTY sends the whole screen state with `reset`: replay
                    // it into a fresh VT grid to get exactly what the shell has
                    // painted (deltas are fed into the same grid).
                    let cols = sty_val(&w.style, &["cols"]).and_then(parse_f32_value)
                        .unwrap_or(80.0) as usize;
                    let rows = sty_val(&w.style, &["rows"]).and_then(parse_f32_value)
                        .unwrap_or(24.0) as usize;
                    if reset || prev.map(|(_, g, _)| g != gen).unwrap_or(false) {
                        self.vt.insert(key.clone(), VtScreen::new(cols, rows));
                    }
                    let changed = prev.map(|(s, g, l)| {
                        s != seq || g != gen || l != chunk.len()
                    }).unwrap_or(true);
                    if !chunk.is_empty() && (reset || changed) {
                        let screen = self.vt.entry(key.clone())
                            .or_insert_with(|| VtScreen::new(cols, rows));
                        if reset { screen.clear(); }
                        screen.feed(chunk);
                        self.term_last.insert(key.clone(), (seq, gen, chunk.len()));
                    }
                }
                let key = format!("{}/{}", ext.id, w.id);
                let (lines, cursor, screen_cursor_initialized) =
                    match self.vt.get(&key) {
                        Some(screen) => (screen.paint_rows(),
                            screen.cursor_visible
                                .then_some((screen.cx, screen.cy)),
                            screen.cursor_initialized),
                        None => (Vec::new(), None, false),
                    };
                let fs = st.font_size.unwrap_or(11.0);
                let font = terminal_font(fs);
                let row_h = terminal_row_height(fs,
                    sty_val(&w.style, &["line_height"])
                        .and_then(parse_f32_value));
                let fg = st.color.unwrap_or(ACCENT_GREEN);
                // Direct typing like xterm: click focuses the grid and
                // every keystroke goes to the write action at once, no
                // bottom input line eating a row of the screen.
                let mut focused = false;
                if !w.write_action.is_empty() {
                    let resp = ui.interact(body, ui.id().with(
                        ("lay-term", ext.id.as_str(), &w.id)),
                        egui::Sense::click());
                    if resp.clicked() {
                        resp.request_focus();
                    }
                    if resp.hovered() {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::Text);
                    }
                    focused = resp.has_focus();
                    if focused {
                        self.term_focused = true;
                        self.term_cursor_initialized.insert(key.clone());
                        let mut batch = String::new();
                        ui.input(|i| {
                            for event in &i.events {
                                match event {
                                    egui::Event::Text(text) => {
                                        batch.push_str(text);
                                    }
                                    egui::Event::Paste(text) => {
                                        batch.push_str(text);
                                    }
                                    egui::Event::Key { key, pressed: true,
                                                       modifiers, .. } => {
                                        if let Some(bytes) =
                                            terminal_key_bytes(*key, *modifiers) {
                                            batch.push_str(&bytes);
                                        }
                                    }
                                    _ => {}
                                }
                            }
                        });
                        if !batch.is_empty() {
                            self.run_action(&ext.id, &w.write_action,
                                Some(serde_json::json!({ "data": batch })),
                                &w.write_action, false, None);
                            // Echo comes back on the next poll: make it due.
                            self.term_polled.remove(
                                &format!("{}\0{}", ext.id, w.action));
                            ui.ctx().request_repaint();
                        }
                    }
                }
                let max_lines = ((body.height() / row_h).floor() as usize).max(1);
                // Keep the cursor row in view when the card is shorter
                // than the VT grid.
                let start = match cursor {
                    Some((_, cy)) if cy >= max_lines => cy + 1 - max_lines,
                    _ => lines.len().saturating_sub(max_lines)
                        .min(cursor.map(|(_, cy)| cy).unwrap_or(usize::MAX)),
                };
                let clip = p.with_clip_rect(body);
                for (i, line) in lines.iter().skip(start).take(max_lines)
                        .enumerate() {
                    clip.text(egui::pos2(body.min.x, body.min.y + i as f32 * row_h),
                              egui::Align2::LEFT_TOP,
                              fit_line_raw(&clip, line, &font, body.width()),
                              font.clone(), fg);
                }
                if let Some((cx, cy)) = cursor {
                    if cy >= start && cy < start + max_lines {
                        let char_w = text_width(&clip, "M", font.clone(), 0.0)
                            .max(1.0);
                        let rect = egui::Rect::from_min_size(
                            egui::pos2(body.min.x + cx as f32 * char_w,
                                       body.min.y + (cy - start) as f32 * row_h),
                            egui::vec2(char_w, row_h));
                        let cursor_color = sty_val(&w.style, &["cursor_color"])
                            .and_then(|x| x.as_str())
                            .and_then(parse_css_color).unwrap_or(fg);
                        let cursor_accent =
                            sty_val(&w.style, &["cursor_accent"])
                                .and_then(|x| x.as_str())
                                .and_then(parse_css_color)
                                .unwrap_or_else(|| st.bg.unwrap_or(BG_PRIMARY));
                        let blink = sty_val(&w.style, &["cursor_blink"])
                            .and_then(|x| x.as_bool()).unwrap_or(false);
                        let phase_on =
                            (ui.ctx().input(|i| i.time) * 2.0) % 2.0 < 1.0;
                        let cursor_style =
                            sty_val(&w.style, &["cursor_style"])
                                .and_then(|x| x.as_str()).unwrap_or("block");
                        let inactive_style =
                            sty_val(&w.style, &["cursor_inactive_style"])
                                .and_then(|x| x.as_str()).unwrap_or("outline");
                        let initialized = screen_cursor_initialized
                            || self.term_cursor_initialized.contains(&key);
                        let paint = terminal_cursor_paint(focused, initialized,
                            blink, phase_on, cursor_style, inactive_style);
                        let cursor_width =
                            sty_val(&w.style, &["cursor_width"])
                                .and_then(parse_f32_value).unwrap_or(1.0)
                                .clamp(1.0, char_w);
                        match paint {
                            Some("bar") => {
                                let bar = egui::Rect::from_min_size(
                                    rect.min,
                                    egui::vec2(cursor_width, rect.height()));
                                clip.rect_filled(bar, 0.0, cursor_color);
                            }
                            Some("underline") => {
                                let line = egui::Rect::from_min_size(
                                    egui::pos2(rect.min.x,
                                               rect.max.y - cursor_width),
                                    egui::vec2(rect.width(), cursor_width));
                                clip.rect_filled(line, 0.0, cursor_color);
                            }
                            Some("outline") => {
                                clip.rect_stroke(rect, 0.0,
                                    egui::Stroke::new(1.0, cursor_color),
                                    egui::StrokeKind::Inside);
                            }
                            Some(_) => {
                                // Block cursor over the cell, glyph in
                                // the theme's cursorAccent colour.
                                clip.rect_filled(rect, 0.0, cursor_color);
                                if let Some(ch) = lines.get(cy)
                                    .and_then(|l| l.chars().nth(cx)) {
                                    if ch != ' ' {
                                        clip.text(rect.min,
                                                  egui::Align2::LEFT_TOP,
                                                  ch.to_string(), font.clone(),
                                                  cursor_accent);
                                    }
                                }
                            }
                            None => {}
                        }
                        if blink && focused {
                            ui.ctx().request_repaint_after(
                                std::time::Duration::from_millis(500));
                        }
                    }
                }
                if focused {
                    p.rect_stroke(body, 0.0,
                        egui::Stroke::new(1.0, alpha(fg, 120)),
                        egui::StrokeKind::Inside);
                }
                return;
            }
            "dot" => {
                let mut on: Option<bool> = None;
                if !w.action.is_empty() {
                    self.ensure_value(ext, &w.action, w.poll_interval_ms);
                    if let Some(v) = self.value_of(&ext.id, &w.action)
                        .and_then(|s| s.value.clone()) {
                        let target = if w.value_path.is_empty() { v }
                            else { resolve_path(&v, &w.value_path).cloned()
                                .unwrap_or(serde_json::Value::Null) };
                        on = Some(match target {
                            serde_json::Value::Bool(b) => b,
                            serde_json::Value::Number(n) => n.as_f64().unwrap_or(0.0) > 0.0,
                            serde_json::Value::String(s) => {
                                !s.is_empty() && s != "false" && s != "0"
                            }
                            serde_json::Value::Null => false,
                            _ => true,
                        });
                    }
                }
                // A converted status dot carries its CSS colour in
                // bg (per state variant) and no action: paint that
                // flat, full-size circle like the web, not a grey
                // halo dot over a square bg box.
                if w.action.is_empty() {
                    if let Some(bg) = st.bg {
                        let r = body.height().min(body.width()) / 2.0;
                        p.circle_filled(body.center(), r, bg);
                        return;
                    }
                }
                let color_on = st.color.unwrap_or(ACCENT_GREEN);
                let color_off = sty_val(&w.style, &["off_color", "offColor"])
                    .and_then(|x| x.as_str()).and_then(parse_css_color)
                    .unwrap_or(ACCENT_RED);
                let col = match on {
                    Some(true) => color_on,
                    Some(false) => color_off,
                    None => alpha(TEXT_SECONDARY, 140),
                };
                let r = (body.height().min(body.width()) * 0.28).clamp(3.0, 5.0);
                let c = egui::pos2(body.min.x + r + 1.0, body.center().y);
                p.circle_filled(c, r + 2.0, alpha(col, 60));
                p.circle_filled(c, r, col);
                return;
            }
            "array_editor" => {
                self.paint_array_editor(ui, p, body, ext, w, st);
                return;
            }
            "canvas" => {
                // Freeform canvas: absolute nodes from a slot, drag to move,
                // pan on the background, wheel zoom. Edited nodes and
                // connections are published as JSON inputs for a save button.
                let st_key = format!("{}/{}", ext.id, w.id);
                let source = if w.from_slot.is_empty() { None }
                    else { self.slots.get(&format!("{}/{}", ext.id, w.from_slot))
                        .cloned() };
                let sig = source.as_ref().map(|v| v.to_string()).unwrap_or_default();
                let stale = self.canvas_state.get(&st_key)
                    .map(|c| c.source != sig).unwrap_or(true);
                if stale {
                    let elements = source.as_ref().and_then(|v| v.get("elements"))
                        .and_then(|e| e.as_array()).cloned().unwrap_or_default();
                    let connections = source.as_ref()
                        .and_then(|v| v.get("connections")).cloned()
                        .unwrap_or(serde_json::json!([]));
                    self.inputs.insert(st_key.clone(),
                        serde_json::Value::Array(elements.clone()).to_string());
                    self.inputs.insert(format!("{st_key}:connections"),
                        connections.to_string());
                    self.canvas_state.insert(st_key.clone(), CanvasState {
                        source: sig, pan: egui::Vec2::ZERO, zoom: 1.0,
                        elements, connections, drag: None, sel: None,
                        edit_sig: String::new(), link: None,
                        link_pos: egui::Pos2::ZERO, resize: None, cell: None });
                }
                let Some(mut cs) = self.canvas_state.remove(&st_key) else {
                    return;
                };
                let clip = p.with_clip_rect(body);
                // Dot grid background.
                let step = 24.0 * cs.zoom;
                if step > 6.0 {
                    let mut gx = body.min.x + cs.pan.x.rem_euclid(step);
                    while gx < body.max.x {
                        let mut gy = body.min.y + cs.pan.y.rem_euclid(step);
                        while gy < body.max.y {
                            clip.circle_filled(egui::pos2(gx, gy), 1.0,
                                alpha(TEXT_SECONDARY, 40));
                            gy += step;
                        }
                        gx += step;
                    }
                }
                let bg = ui.interact(body,
                    ui.id().with(("cv-bg", ext.id.as_str(), &w.id)),
                    egui::Sense::click_and_drag());
                if ui.rect_contains_pointer(body) {
                    let d = ui.input(|i| i.smooth_scroll_delta.y);
                    if d != 0.0 {
                        cs.zoom = (cs.zoom * (1.0 + d * 0.002)).clamp(0.15, 3.0);
                    }
                }
                let origin = body.min + cs.pan;
                // Connections under the nodes: bezier from source anchor to
                // target anchor (offsets relative to each node origin).
                let node_pos = |id: &str| -> Option<(f32, f32)> {
                    cs.elements.iter()
                        .find(|e| e.get("id").and_then(|x| x.as_str()) == Some(id))
                        .map(|e| (e.get("x").and_then(scalar_f32).unwrap_or(0.0),
                                  e.get("y").and_then(scalar_f32).unwrap_or(0.0)))
                };
                for (ci, cn) in cs.connections.as_array().cloned()
                    .unwrap_or_default().iter().enumerate() {
                    let src = cn.get("source").and_then(|x| x.as_str()).unwrap_or("");
                    let tgt = cn.get("target").and_then(|x| x.as_str()).unwrap_or("");
                    let (Some((sx0, sy0)), Some((tx0, ty0))) =
                        (node_pos(src), node_pos(tgt)) else { continue };
                    let a = origin + egui::vec2(
                        sx0 + cn.get("sx").and_then(scalar_f32).unwrap_or(0.0),
                        sy0 + cn.get("sy").and_then(scalar_f32).unwrap_or(0.0)) * cs.zoom;
                    let b = origin + egui::vec2(
                        tx0 + cn.get("tx").and_then(scalar_f32).unwrap_or(0.0),
                        ty0 + cn.get("ty").and_then(scalar_f32).unwrap_or(0.0)) * cs.zoom;
                    let dx = ((b.x - a.x).abs() * 0.5).max(30.0);
                    clip.add(egui::epaint::CubicBezierShape::from_points_stroke(
                        [a, egui::pos2(a.x + dx, a.y),
                         egui::pos2(b.x - dx, b.y), b],
                        false, egui::Color32::TRANSPARENT,
                        egui::Stroke::new(1.6_f32, alpha(ACCENT_CYAN, 160))));
                    if std::env::var("CF_DEBUG_RECTS").is_ok() {
                        eprintln!("canvas_conn {ci} {src} ({:.0},{:.0}) -> {tgt} ({:.0},{:.0})",
                                  a.x, a.y, b.x, b.y);
                    }
                }
                let mut order: Vec<usize> = (0..cs.elements.len()).collect();
                order.sort_by_key(|i| cs.elements[*i].get("z")
                    .and_then(|z| z.as_i64()).unwrap_or(0));
                let mut changed = false;
                let mut top_z = order.last()
                    .and_then(|i| cs.elements[*i].get("z"))
                    .and_then(|z| z.as_i64()).unwrap_or(0);
                for i in order {
                    let el = cs.elements[i].clone();
                    let x = el.get("x").and_then(scalar_f32).unwrap_or(0.0);
                    let y = el.get("y").and_then(scalar_f32).unwrap_or(0.0);
                    let ew = el.get("width").and_then(scalar_f32).unwrap_or(200.0);
                    let eh = el.get("height").and_then(scalar_f32).unwrap_or(80.0);
                    let r = egui::Rect::from_min_size(
                        origin + egui::vec2(x, y) * cs.zoom,
                        egui::vec2(ew, eh) * cs.zoom);
                    if !r.intersects(body) { continue; }
                    let resp = ui.interact(r,
                        ui.id().with(("cv-node", ext.id.as_str(), &w.id, i)),
                        egui::Sense::click_and_drag());
                    let hovered = resp.hovered();
                    clip.rect_filled(r, 6.0, if hovered {
                        alpha(BG_TERTIARY, 245)
                    } else { alpha(BG_SECONDARY, 235) });
                    clip.rect_stroke(r, 6.0, egui::Stroke::new(1.0,
                        if hovered { ACCENT_CYAN } else { alpha(ACCENT_CYAN, 70) }),
                        egui::StrokeKind::Inside);
                    let title = el.get("title").and_then(|t| t.as_str())
                        .unwrap_or("Nota");
                    let content = el.get("content").and_then(|t| t.as_str())
                        .unwrap_or("");
                    let fs = (11.0 * cs.zoom).clamp(7.0, 13.0);
                    clip.text(egui::pos2(r.min.x + 6.0, r.min.y + 4.0),
                        egui::Align2::LEFT_TOP,
                        fit_text(&clip, title, &sans(fs), r.width() - 12.0),
                        sans(fs), TEXT_PRIMARY);
                    if r.height() > 30.0 {
                        let cfs = (9.5 * cs.zoom).clamp(6.0, 11.0);
                        clip.text(
                            egui::pos2(r.min.x + 6.0, r.min.y + 6.0 + fs * 1.4),
                            egui::Align2::LEFT_TOP,
                            fit_text(&clip, content, &sans(cfs), r.width() - 12.0),
                            sans(cfs), TEXT_SECONDARY);
                    }
                    // image_grid nodes: draw their cell images (data URLs
                    // or host paths).
                    let gs = el.get("gridSize").and_then(scalar_f32).unwrap_or(0.0) as usize;
                    let imgs: Vec<serde_json::Value> = el.get("images")
                        .and_then(|x| x.as_array()).cloned().unwrap_or_default();
                    if gs > 0 && r.height() > 46.0 {
                        let area = egui::Rect::from_min_max(
                            egui::pos2(r.min.x + 4.0, r.min.y + 20.0),
                            egui::pos2(r.max.x - 4.0, r.max.y - 4.0));
                        let cell = (area.width().min(area.height()) / gs as f32).max(4.0);
                        for ci in 0..gs * gs {
                            let cr = egui::Rect::from_min_size(
                                egui::pos2(area.min.x + (ci % gs) as f32 * cell,
                                           area.min.y + (ci / gs) as f32 * cell),
                                egui::vec2((cell - 1.0).max(2.0), (cell - 1.0).max(2.0)));
                            let cresp = ui.interact(cr,
                                ui.id().with(("cv-cell", ext.id.as_str(), &w.id, i, ci)),
                                egui::Sense::click());
                            if std::env::var("CF_DEBUG_RECTS").is_ok() {
                                eprintln!("canvas_cell {i} {ci} {cr:?}");
                            }
                            if cresp.clicked() {
                                cs.cell = Some(ci);
                                // Selecting a cell selects its node too.
                                cs.sel = Some(i);
                                cs.edit_sig.clear();
                            }
                            let selected = cs.cell == Some(ci);
                            clip.rect_filled(cr, 2.0, BG_TERTIARY);
                            clip.rect_stroke(cr, 2.0,
                                egui::Stroke::new(
                                    if selected { 2.0 } else { 1.0 },
                                    if selected { ACCENT_CYAN } else { BORDER_COLOR }),
                                egui::StrokeKind::Inside);
                            let src = imgs.get(ci).and_then(|v| v.as_str()).unwrap_or("");
                            if src.is_empty() { continue; }
                            let tex = if src.starts_with("data:") {
                                self.data_image(src, ui.ctx())
                            } else if src.starts_with('/') {
                                self.host_image(src)
                            } else { None };
                            if let Some(tex) = tex {
                                clip.image(tex.id(), cr,
                                    egui::Rect::from_min_max(egui::pos2(0.0, 0.0),
                                                             egui::pos2(1.0, 1.0)),
                                    egui::Color32::WHITE);
                            }
                        }
                    }
                    if std::env::var("CF_DEBUG_RECTS").is_ok() {
                        eprintln!("canvas_node {i} {} {} {} {} {}",
                                  r.min.x, r.min.y, r.max.x, r.max.y, title);
                    }
                    if resp.drag_started() {
                        // egui reports drag_started after the threshold, so
                        // the pointer has already moved: anchor on the press
                        // origin instead.
                        let press = ui.input(|i| i.pointer.press_origin())
                            .or_else(|| resp.interact_pointer_pos());
                        if let Some(pos) = press {
                            let ox = cs.elements[i].get("x")
                                .and_then(scalar_f32).unwrap_or(0.0);
                            let oy = cs.elements[i].get("y")
                                .and_then(scalar_f32).unwrap_or(0.0);
                            cs.drag = Some((i, pos, egui::vec2(ox, oy)));
                        }
                    }
                    // Anchor to the pointer, not per-frame deltas: the last
                    // move before the release would otherwise be lost.
                    if resp.dragged() || resp.drag_stopped() {
                        if let Some((di, p0, o0)) = cs.drag {
                            // On the release frame interact_pointer_pos is
                            // gone; the raw pointer still holds the end.
                            let pos = resp.interact_pointer_pos()
                                .or_else(|| ui.ctx().pointer_latest_pos());
                            if let Some(pos) = pos {
                                if let Some(o) = cs.elements[di].as_object_mut() {
                                    o.insert("x".into(), serde_json::json!(
                                        o0.x + (pos.x - p0.x) / cs.zoom));
                                    o.insert("y".into(), serde_json::json!(
                                        o0.y + (pos.y - p0.y) / cs.zoom));
                                    changed = true;
                                }
                            }
                        }
                    }
                    if resp.drag_stopped() {
                        if std::env::var("CF_DEBUG_TEXT").is_ok() {
                            eprintln!("canvas drag stop interact={:?} latest={:?}",
                                      resp.interact_pointer_pos(),
                                      ui.ctx().pointer_latest_pos());
                        }
                        cs.drag = None;
                    }
                    if resp.clicked() {
                        top_z += 1;
                        if let Some(o) = cs.elements[i].as_object_mut() {
                            o.insert("z".into(), serde_json::json!(top_z));
                            changed = true;
                        }
                        cs.sel = Some(i);
                        cs.edit_sig.clear();
                    }
                    // Dragging from the right edge creates a connection.
                    let link_zone = egui::Rect::from_min_max(
                        egui::pos2(r.max.x - 8.0, r.min.y),
                        egui::pos2(r.max.x + 4.0, r.max.y));
                    let lr = ui.interact(link_zone,
                        ui.id().with(("cv-link", ext.id.as_str(), &w.id, i)),
                        egui::Sense::drag());
                    if std::env::var("CF_DEBUG_RECTS").is_ok() {
                        eprintln!("canvas_link {i} {link_zone:?}");
                    }
                    if lr.drag_started() { cs.link = Some(i); }
                    if cs.link == Some(i) && (lr.dragged() || lr.drag_stopped()) {
                        if let Some(pos) = lr.interact_pointer_pos()
                            .or_else(|| ui.ctx().pointer_latest_pos()) {
                            cs.link_pos = pos;
                            if lr.drag_stopped() {
                                let target = (0..cs.elements.len()).find(|j| {
                                    if *j == i { return false; }
                                    let e = &cs.elements[*j];
                                    let ex = e.get("x").and_then(scalar_f32).unwrap_or(0.0);
                                    let ey = e.get("y").and_then(scalar_f32).unwrap_or(0.0);
                                    let ew = e.get("width").and_then(scalar_f32).unwrap_or(200.0);
                                    let eh = e.get("height").and_then(scalar_f32).unwrap_or(80.0);
                                    egui::Rect::from_min_size(
                                        origin + egui::vec2(ex, ey) * cs.zoom,
                                        egui::vec2(ew, eh) * cs.zoom).contains(pos)
                                });
                                if let Some(ti) = target {
                                    let sid = cs.elements[i].get("id")
                                        .and_then(|x| x.as_str()).unwrap_or("").to_string();
                                    let tid = cs.elements[ti].get("id")
                                        .and_then(|x| x.as_str()).unwrap_or("").to_string();
                                    let sw = cs.elements[i].get("width")
                                        .and_then(scalar_f32).unwrap_or(200.0);
                                    let sh = cs.elements[i].get("height")
                                        .and_then(scalar_f32).unwrap_or(80.0);
                                    let th = cs.elements[ti].get("height")
                                        .and_then(scalar_f32).unwrap_or(80.0);
                                    let dup = cs.connections.as_array().map(|a| {
                                        a.iter().any(|c| {
                                            c.get("source").and_then(|x| x.as_str()) == Some(sid.as_str())
                                            && c.get("target").and_then(|x| x.as_str()) == Some(tid.as_str())
                                        })
                                    }).unwrap_or(false);
                                    if !sid.is_empty() && !tid.is_empty()
                                        && sid != tid && !dup {
                                        let n = cs.connections.as_array()
                                            .map(|a| a.len()).unwrap_or(0) + 1;
                                        let conn = serde_json::json!({
                                            "id": format!("c{n}"),
                                            "source": sid, "sx": sw, "sy": sh / 2.0,
                                            "target": tid, "tx": 0.0, "ty": th / 2.0 });
                                        match cs.connections.as_array_mut() {
                                            Some(a) => a.push(conn),
                                            None => cs.connections =
                                                serde_json::json!([conn]),
                                        }
                                        changed = true;
                                        if std::env::var("CF_DEBUG_RECTS").is_ok() {
                                            eprintln!("canvas_new_conn {sid} -> {tid}");
                                        }
                                    }
                                }
                                cs.link = None;
                            }
                        }
                    }
                    // Bottom-right grip resizes the node (anchored to the
                    // press origin like the move).
                    let grip = egui::Rect::from_min_size(
                        egui::pos2(r.max.x - 12.0, r.max.y - 12.0),
                        egui::vec2(12.0, 12.0));
                    let rr = ui.interact(grip,
                        ui.id().with(("cv-size", ext.id.as_str(), &w.id, i)),
                        egui::Sense::drag());
                    clip.line_segment(
                        [egui::pos2(grip.min.x + 4.0, grip.max.y - 3.0),
                         egui::pos2(grip.max.x - 3.0, grip.min.y + 4.0)],
                        egui::Stroke::new(1.0, alpha(TEXT_SECONDARY, 160)));
                    if std::env::var("CF_DEBUG_RECTS").is_ok() {
                        eprintln!("canvas_grip {i} {grip:?}");
                    }
                    if rr.drag_started() {
                        let press = ui.input(|i| i.pointer.press_origin())
                            .or_else(|| rr.interact_pointer_pos());
                        if let Some(pos) = press {
                            let ow = cs.elements[i].get("width")
                                .and_then(scalar_f32).unwrap_or(200.0);
                            let oh = cs.elements[i].get("height")
                                .and_then(scalar_f32).unwrap_or(80.0);
                            cs.resize = Some((i, pos, egui::vec2(ow, oh)));
                        }
                    }
                    if rr.dragged() || rr.drag_stopped() {
                        if let Some((ri, p0, o0)) = cs.resize {
                            let pos = rr.interact_pointer_pos()
                                .or_else(|| ui.ctx().pointer_latest_pos());
                            if let Some(pos) = pos {
                                let zoom = cs.zoom;
                                if let Some(o) = cs.elements[ri].as_object_mut() {
                                    o.insert("width".into(), serde_json::json!(
                                        (o0.x + (pos.x - p0.x) / zoom).max(120.0)));
                                    o.insert("height".into(), serde_json::json!(
                                        (o0.y + (pos.y - p0.y) / zoom).max(60.0)));
                                    changed = true;
                                }
                            }
                        }
                    }
                    if rr.drag_stopped() { cs.resize = None; }
                }
                if cs.drag.is_none() && bg.dragged() {
                    cs.pan += bg.drag_delta();
                }
                // Live rubber band while linking.
                if let Some(li) = cs.link {
                    if li < cs.elements.len() {
                        let el = &cs.elements[li];
                        let x = el.get("x").and_then(scalar_f32).unwrap_or(0.0);
                        let y = el.get("y").and_then(scalar_f32).unwrap_or(0.0);
                        let ew = el.get("width").and_then(scalar_f32).unwrap_or(200.0);
                        let eh = el.get("height").and_then(scalar_f32).unwrap_or(80.0);
                        let a = origin + egui::vec2(x + ew, y + eh / 2.0) * cs.zoom;
                        clip.line_segment([a, cs.link_pos],
                            egui::Stroke::new(1.6_f32, ACCENT_YELLOW));
                    }
                }
                if cs.drag.is_none() && bg.clicked() {
                    cs.sel = None;
                    cs.edit_sig.clear();
                }
                // Toolbar: add a note and edit the selected one.
                let tb = egui::Rect::from_min_size(body.min,
                    egui::vec2(body.width(), 22.0));
                clip.rect_filled(tb, 0.0, alpha(BG_SECONDARY, 220));
                let add_r = egui::Rect::from_min_size(tb.min,
                    egui::vec2(58.0, 20.0));
                if std::env::var("CF_DEBUG_RECTS").is_ok() {
                    eprintln!("canvas_add {add_r:?}");
                }
                let add = ui.interact(add_r,
                    ui.id().with(("cv-add", ext.id.as_str(), &w.id)),
                    egui::Sense::click());
                clip.rect_filled(add_r, 3.0,
                    if add.hovered() { alpha(ACCENT_CYAN, 40) }
                    else { alpha(TEXT_PRIMARY, 10) });
                clip.text(add_r.center(), egui::Align2::CENTER_CENTER, "+ Nota",
                          sans(10.0), TEXT_PRIMARY);
                if add.clicked() {
                    let cx = (body.center().x - origin.x) / cs.zoom - 100.0;
                    let cy = (body.center().y - origin.y) / cs.zoom - 40.0;
                    let n = cs.elements.len() + 1;
                    top_z += 1;
                    cs.elements.push(serde_json::json!({
                        "id": format!("n{n}"), "type": "note",
                        "title": "Nota nueva", "content": "",
                        "x": cx, "y": cy, "width": 200, "height": 80,
                        "z": top_z }));
                    cs.sel = Some(cs.elements.len() - 1);
                    cs.edit_sig.clear();
                    changed = true;
                }
                if let Some(si) = cs.sel {
                    if si < cs.elements.len() {
                        let el = cs.elements[si].clone();
                        let title = el.get("title").and_then(|t| t.as_str())
                            .unwrap_or("").to_string();
                        let content = el.get("content").and_then(|t| t.as_str())
                            .unwrap_or("").to_string();
                        let tkey = format!("{st_key}:title");
                        let ckey = format!("{st_key}:content");
                        let esig = format!("{si}|{title}|{content}");
                        if cs.edit_sig != esig {
                            self.inputs.insert(tkey.clone(), title.clone());
                            self.inputs.insert(ckey.clone(), content.clone());
                            cs.edit_sig = esig;
                        }
                        let fw = ((body.width() - 190.0) / 2.0).max(60.0);
                        let er = egui::Rect::from_min_size(
                            egui::pos2(tb.min.x + 62.0, tb.min.y),
                            egui::vec2(fw, 20.0));
                        let cr = egui::Rect::from_min_size(
                            egui::pos2(er.max.x + 4.0, tb.min.y),
                            egui::vec2(fw, 20.0));
                        let del_r = egui::Rect::from_min_size(
                            egui::pos2(body.max.x - 54.0, tb.min.y),
                            egui::vec2(50.0, 20.0));
                        if std::env::var("CF_DEBUG_RECTS").is_ok() {
                            eprintln!("canvas_tb add={add_r:?} title={er:?} content={cr:?} del={del_r:?}");
                        }
                        let mut tt = self.inputs.get(&tkey).cloned()
                            .unwrap_or_default();
                        let mut cc = self.inputs.get(&ckey).cloned()
                            .unwrap_or_default();
                        let rt = text_input(ui, er, &mut tt, "t\u{ed}tulo", false,
                                            "cv-edit-title");
                        let rc = text_input(ui, cr, &mut cc, "contenido", false,
                                            "cv-edit-content");
                        if rt.changed() || rc.changed() {
                            self.inputs.insert(tkey, tt.clone());
                            self.inputs.insert(ckey, cc.clone());
                            if let Some(o) = cs.elements[si].as_object_mut() {
                                o.insert("title".into(), serde_json::json!(tt));
                                o.insert("content".into(), serde_json::json!(cc));
                            }
                            cs.edit_sig = format!("{si}|{tt}|{cc}");
                            changed = true;
                        }
                        let del = ui.interact(del_r,
                            ui.id().with(("cv-del", ext.id.as_str(), &w.id)),
                            egui::Sense::click());
                        clip.rect_filled(del_r, 3.0,
                            if del.hovered() { alpha(ACCENT_RED, 40) }
                            else { alpha(TEXT_PRIMARY, 10) });
                        clip.text(del_r.center(), egui::Align2::CENTER_CENTER,
                                  "Borrar", sans(10.0),
                                  if del.hovered() { ACCENT_RED }
                                  else { TEXT_PRIMARY });
                        if del.clicked() {
                            cs.elements.remove(si);
                            cs.sel = None;
                            cs.edit_sig.clear();
                            changed = true;
                        }
                        // image_grid nodes: assign/clear one cell's image.
                        if cs.sel == Some(si)
                            && cs.elements.get(si)
                                .and_then(|e| e.get("gridSize"))
                                .and_then(scalar_f32).unwrap_or(0.0) > 0.0 {
                            let row2 = egui::Rect::from_min_size(
                                egui::pos2(tb.min.x, tb.max.y + 2.0),
                                egui::vec2(body.width(), 20.0));
                            let src_r = egui::Rect::from_min_size(row2.min,
                                egui::vec2((body.width() - 70.0).max(40.0), 20.0));
                            let as_r = egui::Rect::from_min_size(
                                egui::pos2(src_r.max.x + 4.0, row2.min.y),
                                egui::vec2(64.0, 20.0));
                            if std::env::var("CF_DEBUG_RECTS").is_ok() {
                                eprintln!("canvas_assign imgfield={src_r:?} assign={as_r:?} cell={:?}",
                                          cs.cell);
                            }
                            let ikey = format!("{st_key}:imgsrc");
                            let mut isrc =
                                self.inputs.get(&ikey).cloned().unwrap_or_default();
                            let ir = text_input(ui, src_r, &mut isrc,
                                "imagen de la celda (data URL o /ruta)", false,
                                "cv-img-src");
                            if ir.changed() {
                                self.inputs.insert(ikey, isrc.clone());
                            }
                            let ar = ui.interact(as_r,
                                ui.id().with(("cv-assign", ext.id.as_str(), &w.id)),
                                egui::Sense::click());
                            clip.rect_filled(as_r, 3.0,
                                if ar.hovered() { alpha(ACCENT_CYAN, 40) }
                                else { alpha(TEXT_PRIMARY, 10) });
                            clip.text(as_r.center(), egui::Align2::CENTER_CENTER,
                                "Asignar", sans(10.0), TEXT_PRIMARY);
                            if ar.clicked() {
                                if let Some(ci) = cs.cell {
                                    if let Some(o) = cs.elements[si].as_object_mut() {
                                        let mut imgs: Vec<serde_json::Value> =
                                            o.get("images").and_then(|x| x.as_array())
                                                .cloned().unwrap_or_default();
                                        while imgs.len() <= ci {
                                            imgs.push(serde_json::json!(""));
                                        }
                                        if isrc.trim().is_empty() { imgs.remove(ci); }
                                        else {
                                            imgs[ci] = serde_json::json!(isrc.trim());
                                        }
                                        o.insert("images".into(),
                                            serde_json::Value::Array(imgs));
                                        changed = true;
                                    }
                                }
                            }
                        }
                    }
                }
                if changed {
                    self.inputs.insert(st_key.clone(),
                        serde_json::Value::Array(cs.elements.clone()).to_string());
                    self.inputs.insert(format!("{st_key}:connections"),
                        cs.connections.to_string());
                }
                if std::env::var("CF_DEBUG_RECTS").is_ok() {
                    eprintln!("canvas {} {} {} {} {} {} nodes={} zoom={:.2} pan=({:.0},{:.0})",
                              ext.id, w.id, body.min.x, body.min.y, body.max.x,
                              body.max.y, cs.elements.len(), cs.zoom, cs.pan.x,
                              cs.pan.y);
                }
                self.canvas_state.insert(st_key, cs);
                return;
            }
            "image_viewer" => {
                // Full-size viewer over a list: prev/next, wheel zoom and
                // drag pan. The current item is published to `slot` and the
                // index kept in a state input shared with sibling widgets.
                let list: Vec<serde_json::Value> = if !w.action.is_empty() {
                    self.ensure_value(ext, &w.action, w.poll_interval_ms);
                    self.value_of(&ext.id, &w.action)
                        .and_then(|s| s.value.clone())
                        .and_then(|v| data_array(&v, &w.data_key, &w.style))
                        .unwrap_or_default()
                } else if !w.from_slot.is_empty() {
                    self.slots.get(&format!("{}/{}", ext.id, w.from_slot))
                        .cloned()
                        .and_then(|v| data_array(&v, "", &w.style))
                        .unwrap_or_default()
                } else { Vec::new() };
                if list.is_empty() {
                    p.text(body.center(), egui::Align2::CENTER_CENTER,
                           "(sin im\u{e1}genes)", mono(10.0), TEXT_SECONDARY);
                    return;
                }
                let n = list.len();
                let skey = if w.state_key.is_empty() {
                    format!("{}/{}", ext.id, w.id)
                } else { format!("{}/state/{}", ext.id, w.state_key) };
                // Follow the clicked item (slot) when it changes.
                let sel = self.slots.get(&format!("{}/{}", ext.id, w.from_slot))
                    .cloned();
                let sel_sig = sel.as_ref()
                    .map(|v| serde_json::to_string(v).unwrap_or_default())
                    .unwrap_or_default();
                let sig_key = format!("{skey}\u{1}sig");
                if self.inputs.get(&sig_key) != Some(&sel_sig) {
                    if let Some(s) = &sel {
                        let target = s.as_str().map(|x| x.to_string())
                            .unwrap_or_else(|| scalar_text(s));
                        if let Some(pos) = list.iter().position(|it| {
                            it.as_str().map(|x| x == target).unwrap_or(false)
                                || scalar_text(it) == target
                        }) {
                            self.inputs.insert(skey.clone(), pos.to_string());
                        }
                    }
                    self.inputs.insert(sig_key, sel_sig);
                }
                let mut idx = self.inputs.get(&skey)
                    .and_then(|s| s.parse::<usize>().ok())
                    .unwrap_or(0).min(n - 1);
                if !w.slot.is_empty() {
                    self.slots.insert(format!("{}/{}", ext.id, w.slot),
                                      list[idx].clone());
                }
                let bar_h = 20.0f32;
                let img_area = egui::Rect::from_min_max(body.min,
                    egui::pos2(body.max.x,
                               (body.max.y - bar_h - 2.0).max(body.min.y)));
                let prev_r = egui::Rect::from_min_size(
                    egui::pos2(body.min.x, img_area.max.y + 2.0),
                    egui::vec2(26.0, bar_h));
                let next_r = egui::Rect::from_min_size(
                    egui::pos2(prev_r.max.x + 4.0, prev_r.min.y),
                    egui::vec2(26.0, bar_h));
                let prev = ui.interact(prev_r,
                    ui.id().with(("iv-prev", ext.id.as_str(), &w.id)),
                    egui::Sense::click());
                let next = ui.interact(next_r,
                    ui.id().with(("iv-next", ext.id.as_str(), &w.id)),
                    egui::Sense::click());
                for (r, resp, icon) in [(&prev_r, &prev, "chevron-left"),
                                        (&next_r, &next, "chevron-right")] {
                    p.rect_filled(*r, 3.0,
                                  if resp.hovered() { alpha(ACCENT_CYAN, 30) }
                                  else { alpha(TEXT_PRIMARY, 8) });
                    feather::draw(p, icon, r.center(), 12.0, TEXT_PRIMARY);
                }
                if prev.clicked() { idx = (idx + n - 1) % n; }
                if next.clicked() { idx = (idx + 1) % n; }
                self.inputs.insert(skey.clone(), idx.to_string());
                // Zoom (wheel) and pan (drag) inside the image area.
                let vkey = format!("{}/imgview/{}", ext.id, w.id);
                let (mut zoom, mut pan) = self.img_view.get(&vkey)
                    .copied().unwrap_or((1.0, egui::Vec2::ZERO));
                if ui.rect_contains_pointer(img_area) {
                    let delta = ui.input(|i| i.smooth_scroll_delta.y);
                    if delta != 0.0 {
                        zoom = (zoom * (1.0 + delta * 0.002)).clamp(1.0, 8.0);
                    }
                }
                let resp = ui.interact(img_area,
                    ui.id().with(("iv-img", ext.id.as_str(), &w.id)),
                    egui::Sense::click_and_drag());
                if resp.dragged() && zoom > 1.0 {
                    pan += resp.drag_delta();
                }
                if zoom <= 1.0 { pan = egui::Vec2::ZERO; }
                let max_pan = egui::vec2(
                    img_area.width() * (zoom - 1.0) / 2.0,
                    img_area.height() * (zoom - 1.0) / 2.0);
                pan.x = pan.x.clamp(-max_pan.x, max_pan.x);
                pan.y = pan.y.clamp(-max_pan.y, max_pan.y);
                self.img_view.insert(vkey, (zoom, pan));
                let item = &list[idx];
                let url = if item.is_string() { scalar_text(item) } else {
                    ["url", "image", "file", "path", "cover"].iter()
                        .find_map(|k| item.get(*k)).map(scalar_text)
                        .unwrap_or_default()
                };
                let tex = if url.starts_with("data:") {
                    self.data_image(&url, ui.ctx())
                } else if url.starts_with('/') {
                    self.host_image(&url)
                } else { None };
                let clip = p.with_clip_rect(img_area);
                if let Some(tex) = tex {
                    let ts = tex.size_vec2();
                    let fit = (img_area.width() / ts.x.max(1.0))
                        .min(img_area.height() / ts.y.max(1.0));
                    let dst = egui::Rect::from_center_size(
                        img_area.center() + pan, ts * fit * zoom);
                    clip.image(tex.id(), dst,
                        egui::Rect::from_min_max(egui::pos2(0.0, 0.0),
                                                 egui::pos2(1.0, 1.0)),
                        egui::Color32::WHITE);
                } else {
                    clip.text(img_area.center(), egui::Align2::CENTER_CENTER,
                              "(cargando imagen\u{2026})", mono(10.0),
                              TEXT_SECONDARY);
                }
                let name = url.rsplit(['/', '\\']).next().unwrap_or(&url);
                p.text(egui::pos2(next_r.max.x + 8.0, next_r.center().y),
                       egui::Align2::LEFT_CENTER,
                       fit_text(p, &format!("{} / {}  {}", idx + 1, n, name),
                                &mono(10.0),
                                (body.max.x - next_r.max.x - 60.0).max(20.0)),
                       mono(10.0), TEXT_SECONDARY);
                if std::env::var("CF_DEBUG_RECTS").is_ok() {
                    eprintln!("imgviewer {} {} idx={}/{} zoom={:.2} pan=({:.0},{:.0}) prev={:?} next={:?}",
                              ext.id, w.id, idx + 1, n, zoom, pan.x, pan.y,
                              prev_r, next_r);
                }
                return;
            }
            "image_grid" => {
                if !w.action.is_empty() {
                    self.ensure_value(ext, &w.action, w.poll_interval_ms);
                }
                let val = if w.action.is_empty() { None }
                    else { self.value_of(&ext.id, &w.action)
                        .and_then(|s| s.value.clone()) };
                let map = val.as_ref().and_then(|v| v.as_object());
                // Photo-array payloads (gallery get_config
                // {per_row, images, thumbs}) vs map payloads (MSD
                // slots, icon packs): arrays win when present, or the
                // config keys themselves became grey named cells.
                let array_cells: Option<Vec<String>> = val.as_ref()
                    .and_then(|v| {
                        if w.data_key.is_empty() {
                            image_grid_array(v)
                        } else {
                            resolve_path(v, &w.data_key)
                                .and_then(image_grid_array)
                                .or_else(|| image_grid_array(v))
                        }
                    });
                let cols = val.as_ref().and_then(image_grid_columns)
                    .unwrap_or_else(|| st.columns.unwrap_or(6))
                    .clamp(1, 12);
                let gap = st.gap.unwrap_or(5.0);
                let max_key = map.map(|o| o.keys().filter_map(|k| {
                    if k.chars().all(|c| c.is_ascii_digit()) {
                        k.parse::<usize>().ok()
                    } else { None }
                }).max().unwrap_or(0) + 1).unwrap_or(0);
                // Named maps (e.g. a builtin icon pack `{name: dataURL}`)
                // when there are no numeric keys: cells follow sorted keys
                // and the payload context keeps the real name.
                let has_numeric = map.map(|o| o.keys().any(|k| {
                    k.chars().all(|c| c.is_ascii_digit())
                })).unwrap_or(false);
                let named: Vec<String> = if array_cells.is_some() {
                    Vec::new()
                } else if !has_numeric {
                    let mut ks: Vec<String> = map.map(|o| o.keys().cloned()
                        .collect()).unwrap_or_default();
                    ks.sort();
                    ks
                } else { Vec::new() };
                let slots_style = sty_val(&w.style, &["slots"])
                    .and_then(|x| x.as_u64()).map(|n| n as usize);
                let slot_count = match &array_cells {
                    // Real photos are never truncated by a stale slots
                    // count; slots only pads an array grid with empties.
                    Some(cells) => cells.len()
                        .max(slots_style.unwrap_or(0)).min(240),
                    None => slots_style
                        .unwrap_or(if named.is_empty() { max_key }
                                   else { named.len() })
                        .min(96),
                };
                if slot_count == 0 { return; }
                if std::env::var("CF_DEBUG_RECTS").is_ok() {
                    let with_images = match &array_cells {
                        Some(cells) => cells.iter()
                            .filter(|c| is_image_url(c)).count(),
                        None => map.map(|o| o.values()
                            .filter(|v| v.as_str()
                                .map(|s| !s.is_empty()).unwrap_or(false))
                            .count()).unwrap_or(0),
                    };
                    eprintln!("image_grid {} {} cells={} images={} action={}",
                              ext.id, w.id, slot_count, with_images, w.action);
                }
                let rows = (slot_count + cols - 1) / cols;
                let cw = ((body.width() - gap * (cols as f32 - 1.0)) / cols as f32).max(4.0);
                let ch_avail = ((body.height() - gap * (rows as f32 - 1.0)) / rows as f32).max(4.0);
                // Photo cells keep their aspect (web aspect-ratio
                // 4/3 + object-fit cover); icon/slot maps stay square.
                let aspect = parse_aspect(&w.style)
                    .unwrap_or(if array_cells.is_some() { 4.0 / 3.0 }
                               else { 1.0 });
                let (cell_w, cell_h) =
                    match sty_val(&w.style, &["cell_size", "cellSize"])
                        .and_then(parse_f32_value) {
                        Some(v) => {
                            let wdt = v.max(6.0);
                            (wdt, (wdt / aspect).max(6.0))
                        }
                        None => {
                            // Fit every row inside the body: shrink
                            // keeping aspect instead of dropping the
                            // last row (6 placeholders became 4 tiles).
                            let h = (cw / aspect).min(ch_avail).max(4.0);
                            ((h * aspect).min(cw).max(4.0), h)
                        }
                    };
                let side = cell_w.min(cell_h);
                let cell_bg = sty_val(&w.style, &["cell_bg", "cellBg"])
                    .and_then(|x| x.as_str()).and_then(parse_css_color_loose)
                    .unwrap_or(egui::Color32::from_rgb(0x1b, 0x24, 0x30));
                let cell_colors: Option<serde_json::Value> = if w.cell_color_action.is_empty() {
                    None
                } else {
                    self.ensure_value(ext, &w.cell_color_action, w.poll_interval_ms);
                    self.value_of(&ext.id, &w.cell_color_action)
                        .and_then(|s| s.value.clone())
                };
                let cell_labels: Option<serde_json::Value> = if w.cell_label_action.is_empty() {
                    None
                } else {
                    self.ensure_value(ext, &w.cell_label_action, w.poll_interval_ms);
                    self.value_of(&ext.id, &w.cell_label_action)
                        .and_then(|s| s.value.clone())
                };
                let cell_border = sty_val(&w.style, &["cell_border", "cellBorder"])
                    .and_then(|x| x.as_str()).and_then(parse_css_color_loose)
                    .unwrap_or(BORDER_COLOR);
                let radius = sty_val(&w.style, &["cell_radius", "cellRadius"])
                    .and_then(parse_f32_value).unwrap_or(6.0);
                let cell_pad = sty_val(&w.style, &["cell_padding", "cellPadding"])
                    .and_then(parse_f32_value).unwrap_or(0.5);
                let clip = p.with_clip_rect(body);
                let grid_key = format!("{}/grid/{}", ext.id, w.id);
                for i in 0..slot_count {
                    let col = i % cols;
                    let row = i / cols;
                    let r = egui::Rect::from_min_size(
                        egui::pos2(body.min.x + col as f32 * (cell_w + gap),
                                   body.min.y + row as f32 * (cell_h + gap)),
                        egui::vec2(cell_w, cell_h));
                    if r.max.y > body.max.y + 1.0 { break; }
                    let cell_name = if named.is_empty() { i.to_string() }
                                    else { named.get(i).cloned().unwrap_or_default() };
                    let cell_key = if named.is_empty() {
                        serde_json::json!(i)
                    } else {
                        serde_json::json!(cell_name.clone())
                    };
                    let img_url_owned: String = match &array_cells {
                        Some(cells) => cells.get(i).cloned()
                            .unwrap_or_default(),
                        None => map.and_then(|o| o.get(&cell_name))
                            .and_then(|v| v.as_str())
                            .unwrap_or("").to_string(),
                    };
                    let img_url = img_url_owned.as_str();
                    // Optional per-cell click (`item_action` + `item_payload`
                    // templates over {index, key, image}).
                    let cell_resp = if w.item_action.is_empty() && w.drag_action.is_empty()
                        && w.open_dialog.is_empty() && w.slot.is_empty() {
                        None
                    } else {
                        let sense = if w.drag_action.is_empty() {
                            egui::Sense::click()
                        } else { egui::Sense::click_and_drag() };
                        let resp = ui.interact(
                            r, ui.id().with(("img-cell", ext.id.as_str(), &w.id, i)),
                            sense);
                        if resp.hovered() {
                            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                        }
                        Some(resp)
                    };
                    if std::env::var("CF_DEBUG_CELLS").is_ok() {
                        eprintln!("cell {} {} {i} rect {:?} hovered={} clicked={} pressed={} released={} down_on={}",
                                  ext.id, w.id,
                                  r,
                                  cell_resp.as_ref().map(|x| x.hovered()).unwrap_or(false),
                                  cell_resp.as_ref().map(|x| x.clicked()).unwrap_or(false),
                                  ui.input(|inp| inp.pointer.any_pressed()),
                                  ui.input(|inp| inp.pointer.any_released()),
                                  cell_resp.as_ref().map(|x| x.is_pointer_button_down_on()).unwrap_or(false));
                    }
                    let key_text = if named.is_empty() { i.to_string() } else { cell_name.clone() };
                    let per_cell = cell_color(cell_colors.as_ref(), &w.cell_color_path,
                                              &key_text, i, cell_bg);
                    clip.rect_filled(r, radius, per_cell);
                    if std::env::var("CF_DEBUG_CELLS").is_ok() {
                        let raw = cell_colors.as_ref().map(|v| {
                            let text = v.to_string();
                            text.chars().take(120).collect::<String>()
                        });
                        let path_filled = w.cell_color_path
                            .replace("{key}", &key_text)
                            .replace("{index}", &i.to_string());
                        let resolved = cell_colors.as_ref().and_then(|v| {
                            resolve_path(v.get("value").unwrap_or(v), &path_filled).cloned()
                        });
                        eprintln!("cell_bg {} {} {} {:?} action={} path={:?} filled={:?} resolved={:?} colors={} raw={:?}",
                                  ext.id, w.id, i, per_cell, w.cell_color_action,
                                  w.cell_color_path, path_filled, resolved,
                                  cell_colors.is_some(), raw);
                    }
                    let tex = if img_url.starts_with("data:") {
                        self.data_image(img_url, ui.ctx())
                    } else if img_url.starts_with('/') {
                        self.host_image(img_url)
                    } else { None };
                    if let Some(tex) = tex {
                        let inner = r.shrink(cell_pad);
                        let cr = clip.with_clip_rect(inner);
                        let cover = array_cells.is_some()
                            || sty_val(&w.style, &["object_fit", "objectFit"])
                                .and_then(|x| x.as_str()) == Some("cover");
                        let uv = if cover {
                            cover_uv(tex.size_vec2(), inner.size())
                        } else {
                            egui::Rect::from_min_max(egui::pos2(0.0, 0.0),
                                                     egui::pos2(1.0, 1.0))
                        };
                        cr.image(tex.id(), inner, uv,
                            egui::Color32::WHITE);
                        // The web key number overlays the thumbnail
                        // (.keynum absolute top-left); painting it only
                        // in the no-texture branch lost every number
                        // once cells carried LCD images.
                        if sty_val(&w.style, &["show_index"])
                            .and_then(|x| x.as_bool()).unwrap_or(false) {
                            let fs = (side * 0.22).clamp(7.0, 12.0);
                            clip.text(
                                egui::pos2(r.min.x + 5.0, r.min.y + 3.0),
                                egui::Align2::LEFT_TOP,
                                format!("{}", i + 1),
                                mono(fs * 0.8), alpha(TEXT_SECONDARY, 140));
                        }
                    } else {
                        let fs = (side * 0.22).clamp(7.0, 12.0);
                        let label = cell_label(cell_labels.as_ref(), &w.cell_label_path,
                                               &key_text, i);
                        let show_index = sty_val(&w.style, &["show_index"])
                            .and_then(|x| x.as_bool())
                            .unwrap_or(array_cells.is_none());
                        if label.is_empty() {
                            if show_index {
                                clip.text(egui::pos2(r.min.x + 5.0, r.min.y + 3.0),
                                          egui::Align2::LEFT_TOP, format!("{}", i + 1),
                                          mono(fs * 0.8), alpha(TEXT_SECONDARY, 130));
                            }
                        } else {
                            // Converter font_size is the CSS size; the
                            // web glyphs measure ~1.25x that in the card
                            // grid (Vol+ was visibly smaller natively).
                            let label_fs = st.font_size
                                .map(|f| (f * 1.25).min(side * 0.24))
                                .unwrap_or_else(|| (side * 0.18).clamp(9.0, 14.0));
                            clip.text(r.center(), egui::Align2::CENTER_CENTER, label,
                                      sans(label_fs),
                                      egui::Color32::from_rgb(220, 232, 245));
                            if show_index {
                                clip.text(egui::pos2(r.min.x + 5.0, r.min.y + 3.0),
                                          egui::Align2::LEFT_TOP, format!("{}", i + 1),
                                          mono(fs * 0.8), alpha(TEXT_SECONDARY, 150));
                            }
                            if let Some(strip) = sty_val(&w.style, &["mapped_strip"])
                                .and_then(|x| x.as_str()).and_then(parse_css_color_loose) {
                                let sr = egui::Rect::from_min_max(
                                    egui::pos2(r.min.x + 2.0, r.max.y - 3.0),
                                    egui::pos2(r.max.x - 2.0, r.max.y - 1.0));
                                clip.rect_filled(sr, 1.0, strip);
                            }
                        }
                    }
                    let hl = sty_val(&w.style, &["highlight_last_column"])
                        .and_then(|x| x.as_str()).and_then(parse_css_color_loose);
                    let border_col = if hl.is_some() && col == cols - 1 {
                        hl.unwrap()
                    } else { cell_border };
                    clip.rect_stroke(r, radius,
                        egui::Stroke::new(1.0_f32, border_col),
                        egui::StrokeKind::Inside);
                    // Selected cell (slot index): thick cyan frame, like
                    // the web editor's .sel key.
                    let selected = if w.slot.is_empty() { None } else {
                        self.slots.get(&format!("{}/{}", ext.id, w.slot))
                            .and_then(|v| v.get("index"))
                            .and_then(|v| v.as_u64())
                    };
                    if selected == Some(i as u64) {
                        clip.rect_stroke(r.shrink(1.0), radius,
                            egui::Stroke::new(2.0_f32, ACCENT_CYAN),
                            egui::StrokeKind::Inside);
                    }
                    if let Some(resp) = cell_resp {
                        if resp.hovered() {
                            clip.rect_stroke(r, radius,
                                egui::Stroke::new(1.0_f32, alpha(ACCENT_CYAN, 160)),
                                egui::StrokeKind::Inside);
                        }
                        if resp.clicked() {
                            let cell_obj = {
                                let root = cell_labels.as_ref()
                                    .map(|v| v.get("value").unwrap_or(v));
                                let active = root.and_then(|r| r.get("active"))
                                    .map(scalar_text).unwrap_or_default();
                                let tmpl = w.cell_label_path
                                    .strip_suffix(".label")
                                    .unwrap_or(&w.cell_label_path);
                                let path = tmpl.replace("{key}", &key_text)
                                    .replace("{index}", &i.to_string())
                                    .replace("{active}", &active);
                                root.and_then(|r| resolve_path(r, &path).cloned())
                                    .unwrap_or(serde_json::Value::Null)
                            };
                            let first_action = cell_obj.get("actions")
                                .and_then(|a| a.as_array())
                                .and_then(|a| a.first()).cloned()
                                .unwrap_or(serde_json::Value::Null);
                            let action_keys = first_action.get("keys")
                                .and_then(|k| k.as_array())
                                .map(|a| a.iter().map(scalar_text)
                                     .collect::<Vec<_>>().join("+"))
                                .unwrap_or_default();
                            let ctxv = serde_json::json!({
                                "index": i, "key": cell_key, "image": img_url,
                                "label": cell_label(cell_labels.as_ref(),
                                    &w.cell_label_path, &key_text, i),
                                "action_type": first_action.get("type")
                                    .map(scalar_text).unwrap_or_default(),
                                "action_keys": if action_keys.is_empty() {
                                    "Elegir teclas\u{2026}".to_string()
                                } else { action_keys },
                                "color": cell_obj.get("color")
                                    .map(scalar_text).unwrap_or_default(),
                                "has_icon": cell_obj.get("icon").is_some()
                                    || cell_obj.get("builtin").is_some() });
                            let mut obj = serde_json::Map::new();
                            if let Some(m) = w.data.as_object() {
                                for (k, v) in m { obj.insert(k.clone(), v.clone()); }
                            }
                            if let Some(m) = w.item_payload.as_object() {
                                for (k, tmpl) in m {
                                    let val = match tmpl {
                                        serde_json::Value::String(s) =>
                                            apply_item_value_template(s, &ctxv),
                                        other => other.clone(),
                                    };
                                    obj.insert(k.clone(), val);
                                }
                            }
                            // Typed fields join the payload like a button's
                            // `inputs` map (e.g. the target key of a gallery).
                            for (k, wid) in &w.input_map {
                                let text = self.inputs
                                    .get(&format!("{}/{}", ext.id, wid))
                                    .cloned().unwrap_or_default();
                                insert_nested(&mut obj, k, serde_json::Value::String(text));
                            }
                            let body = if obj.is_empty() { None }
                                else { Some(serde_json::Value::Object(obj)) };
                            // The click context also lands in the widget's
                            // slot, so other widgets (an editor, a label) can
                            // read {index, key, image} of the chosen cell.
                            if !w.slot.is_empty() {
                                self.slots.insert(
                                    format!("{}/{}", ext.id, w.slot), ctxv.clone());
                            }
                            if !w.open_dialog.is_empty() {
                                self.dialog_open = Some((ext.id.clone(),
                                                         w.open_dialog.clone()));
                                self.slots.insert(
                                    format!("{}/selected_key", ext.id), ctxv.clone());
                            }
                            if !w.item_action.is_empty() {
                                if w.confirm_text.is_empty() {
                                    self.run_action(&ext.id, &w.item_action, body,
                                                    &w.item_action, w.show_result, None);
                                } else {
                                    self.confirm_run = Some(ConfirmRun {
                                        ext_id: ext.id.clone(),
                                        action: w.item_action.clone(),
                                        body: body.unwrap_or(serde_json::Value::Null),
                                        label: w.item_action.clone(),
                                        prompt: w.confirm_text.clone(),
                                    });
                                }
                            }
                        }
                        if !w.drag_action.is_empty() {
                            if resp.drag_started() {
                                self.grid_drag.insert(grid_key.clone(), i);
                            }
                            if resp.drag_stopped() {
                                if let Some(from) = self.grid_drag.remove(&grid_key) {
                                    let pos = resp.interact_pointer_pos()
                                        .or_else(|| ui.ctx().pointer_latest_pos());
                                    if let Some(pos) = pos {
                                        let stride = side + gap;
                                        if let Some(to) = grid_cell_at(
                                            body.min, stride, cols, slot_count, pos) {
                                            if to != from {
                                                let ctxv = serde_json::json!({
                                                    "from": from, "to": to,
                                                    "index": to, "key": to,
                                                    "image": map.and_then(|o| o.get(&to.to_string()))
                                                        .and_then(|v| v.as_str()).unwrap_or(""),
                                                });
                                                let mut obj = serde_json::Map::new();
                                                if let Some(m) = w.data.as_object() {
                                                    for (k, v) in m { obj.insert(k.clone(), v.clone()); }
                                                }
                                                if let Some(m) = w.item_payload.as_object() {
                                                    for (k, tmpl) in m {
                                                        let val = match tmpl {
                                                            serde_json::Value::String(s) =>
                                                                apply_item_value_template(s, &ctxv),
                                                            other => other.clone(),
                                                        };
                                                        obj.insert(k.clone(), val);
                                                    }
                                                }
                                                let body = if obj.is_empty() { None }
                                                    else { Some(serde_json::Value::Object(obj)) };
                                                self.run_action(&ext.id, &w.drag_action, body,
                                                                &w.drag_action, w.show_result, None);
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                return;
            }
            "bars" | "bar_list" => {
                if !w.action.is_empty() {
                    self.ensure_value(ext, &w.action, w.poll_interval_ms);
                }
                let val = if w.action.is_empty() { None }
                    else { self.value_of(&ext.id, &w.action)
                        .and_then(|s| s.value.clone()) };
                let items = val.as_ref()
                    .and_then(|v| data_array(v, &w.data_key, &w.style))
                    .unwrap_or_default();
                if items.is_empty() {
                    p.text(egui::pos2(body.min.x, body.min.y + 2.0),
                           egui::Align2::LEFT_TOP, "(no data)",
                           sans(11.0), TEXT_SECONDARY);
                    return;
                }
                let field = |keys: &[&str]| -> Option<String> {
                    sty_val(&w.style, keys).and_then(|x| x.as_str())
                        .map(|s| s.to_string())
                };
                let label_field = field(&["label_field", "labelField"]);
                let value_field = field(&["value_field", "valueField"]);
                let value_format = field(&["value_format", "valueFormat"])
                    .unwrap_or_default();
                let label_w = sty_val(&w.style, &["label_width", "labelWidth"])
                    .and_then(parse_f32_value).unwrap_or(92.0)
                    .min(body.width() * 0.42);
                let row_h = sty_val(&w.style, &["row_height", "rowHeight"])
                    .and_then(parse_f32_value).unwrap_or(20.0)
                    .max(12.0);
                let gap = st.gap.unwrap_or(3.0);
                let bar_h = sty_val(&w.style, &["bar_height", "barHeight"])
                    .and_then(parse_f32_value).unwrap_or(6.0)
                    .min(row_h - 4.0).max(2.0);
                let color = sty_val(&w.style, &["color", "fill"])
                    .and_then(|x| x.as_str()).and_then(parse_css_color)
                    .unwrap_or(ACCENT_CYAN);
                let track = sty_val(&w.style, &["track", "track_color"])
                    .and_then(|x| x.as_str()).and_then(parse_css_color_loose)
                    .unwrap_or(BG_TERTIARY);
                let show_value = sty_val(&w.style, &["show_value", "showValue"])
                    .and_then(|x| x.as_bool()).unwrap_or(true);
                let value_w = if show_value { 62.0f32.min(body.width() * 0.28) } else { 0.0 };
                let label_color = sty_val(&w.style, &["label_color", "labelColor"])
                    .and_then(|x| x.as_str()).and_then(parse_css_color)
                    .unwrap_or(TEXT_SECONDARY);
                let value_color = sty_val(&w.style, &["value_color", "valueColor"])
                    .and_then(|x| x.as_str()).and_then(parse_css_color)
                    .unwrap_or(TEXT_MUTED);
                let num_of = |it: &serde_json::Value| -> f32 {
                    let target = match &value_field {
                        Some(f) => resolve_path(it, f).cloned()
                            .unwrap_or(serde_json::Value::Null),
                        None => ["value", "seconds", "count"]
                            .iter().find_map(|k| it.get(*k).cloned())
                            .unwrap_or(serde_json::Value::Null),
                    };
                    scalar_f32(&target).unwrap_or(0.0)
                };
                let max_style = sty_val(&w.style, &["max_value", "maxValue"])
                    .and_then(parse_f32_value);
                let max_val = max_style.unwrap_or_else(|| {
                    items.iter().map(num_of).fold(0.0f32, f32::max)
                }).max(0.0001);
                let clip = p.with_clip_rect(body);
                let bar_x0 = body.min.x + label_w + 6.0;
                let bar_x1 = (body.max.x - value_w - if show_value { 6.0 } else { 0.0 })
                    .max(bar_x0 + 4.0);
                for (i, it) in items.iter().enumerate() {
                    let y0 = body.min.y + i as f32 * (row_h + gap);
                    if y0 + row_h > body.max.y + 1.0 { break; }
                    let label = match &label_field {
                        Some(f) => resolve_path(it, f).map(scalar_text).unwrap_or_default(),
                        None => ["label", "app", "name", "key"].iter()
                            .find_map(|k| it.get(*k)).map(scalar_text)
                            .unwrap_or_default(),
                    };
                    clip.text(egui::pos2(body.min.x, y0 + row_h / 2.0),
                              egui::Align2::LEFT_CENTER,
                              fit_text(&clip, &label, &sans(10.5), label_w),
                              sans(10.5), label_color);
                    let cy = y0 + row_h / 2.0;
                    let tr = egui::Rect::from_min_max(
                        egui::pos2(bar_x0, cy - bar_h / 2.0),
                        egui::pos2(bar_x1, cy + bar_h / 2.0));
                    let radius = (bar_h / 2.0).min(4.0);
                    clip.rect_filled(tr, radius, track);
                    let v = num_of(it).max(0.0);
                    let frac = (v / max_val).clamp(0.0, 1.0);
                    if frac > 0.0 {
                        let fr = egui::Rect::from_min_size(
                            tr.min,
                            egui::vec2((tr.width() * frac).max(2.0), tr.height()));
                        clip.rect_filled(fr, radius, color);
                    }
                    if show_value {
                        let txt = match value_format.as_str() {
                            "duration" => fmt_duration(v),
                            "bytes" => fmt_bytes(v),
                            _ => if v.fract() == 0.0 {
                                format!("{v:.0}")
                            } else { format!("{v:.1}") },
                        };
                        clip.text(egui::pos2(body.max.x, cy),
                                  egui::Align2::RIGHT_CENTER,
                                  fit_text(&clip, &txt, &sans(10.0), value_w),
                                  sans(10.0), value_color);
                    }
                }
                return;
            }
            "image_editor" => {
                // Seed the default tool even with no image loaded: the
                // external tool buttons style themselves from this
                // state (web `.on` on Lápiz at rest), and the empty
                // return below used to skip the seed entirely.
                {
                    let tool_key =
                        format!("{}/state/img_tool_{}", ext.id, w.id);
                    if !self.inputs.contains_key(&tool_key) {
                        if let Some(def) = sty_val(&w.style, &["default_tool"])
                            .and_then(|x| x.as_str()) {
                            self.inputs.insert(tool_key, def.to_string());
                        }
                    }
                }
                // Source URL: style `src`, or a field of a shared slot.
                let mut src = sty_val(&w.style, &["src", "url"])
                    .and_then(|x| x.as_str()).unwrap_or("").to_string();
                if !w.from_slot.is_empty() {
                    if let Some(v) = self.slots.get(&format!("{}/{}", ext.id, w.from_slot)) {
                        let target = if w.value_path.is_empty() { v }
                            else { resolve_path(v, &w.value_path).unwrap_or(v) };
                        let s = target.as_str().map(|x| x.to_string())
                            .unwrap_or_else(|| scalar_text(target));
                        if !s.is_empty() {
                            src = if s.starts_with('/') || s.starts_with("data:") { s }
                                else {
                                    let pref = sty_val(&w.style,
                                        &["image_prefix", "imagePrefix"])
                                        .and_then(|x| x.as_str()).unwrap_or("");
                                    format!("{pref}{s}")
                                };
                        }
                    }
                }
                if src.is_empty() {
                    // Empty editor is transparent: the web canvas box
                    // shows its empty-state copy over it.
                    return;
                }
                if !src.starts_with("data:")
                    && !self.image_bytes.contains_key(&src) {
                    // The texture cache may already hold it (preview
                    // widget), so ask for the bytes directly - at most once
                    // per second per URL.
                    let due = self.img_byte_req.get(&src)
                        .map(|t| t.elapsed() > Duration::from_secs(1))
                        .unwrap_or(true);
                    if due {
                        self.img_byte_req.insert(src.clone(), Instant::now());
                        let _ = self.act_tx.send(ActCmd::Image { path: src.clone() });
                    }
                }
                let bytes: Option<Vec<u8>> = if src.starts_with("data:") {
                    decode_data_url(&src)
                } else { self.image_bytes.get(&src).cloned() };
                if std::env::var("CF_DEBUG_EDIT").is_ok() {
                    let tail = &src[src.len().saturating_sub(40)..];
                    eprintln!("edit len={} hash={} keys={} src={} tex={} bytes={} cache={}",
                              src.len(), src.bytes().map(|b| b as u32).sum::<u32>() % 100000,
                              self.images.len(), tail,
                              self.images.get(&src).map(|x| x.is_some()).unwrap_or(false),
                              bytes.as_ref().map(|b| b.len()).unwrap_or(0),
                              self.img_edit_cache.contains_key(&src));
                }
                if bytes.is_none() {
                    // Show the already loaded texture while the raw bytes
                    // for editing/export are on their way.
                    if let Some(tex) = self.images.get(&src).and_then(|x| x.as_ref()) {
                        let ts = tex.size_vec2();
                        let scale = (body.width() / ts.x.max(1.0))
                            .min(body.height() / ts.y.max(1.0));
                        let dst = egui::Rect::from_center_size(
                            body.center(), ts * scale);
                        p.image(tex.id(), dst,
                            egui::Rect::from_min_max(egui::pos2(0.0, 0.0),
                                                     egui::pos2(1.0, 1.0)),
                            egui::Color32::WHITE);
                        p.text(egui::pos2(body.min.x, body.max.y - 12.0),
                               egui::Align2::LEFT_BOTTOM, "preparando edición…",
                               mono(9.0), alpha(TEXT_SECONDARY, 180));
                    } else {
                        p.text(body.min, egui::Align2::LEFT_TOP, "cargando imagen…",
                               mono(10.0), TEXT_SECONDARY);
                    }
                    return;
                }
                let bytes = bytes.unwrap();
                if !self.img_edit_cache.contains_key(&src) {
                    if let Ok(img) = image::load_from_memory(&bytes) {
                        let rgba = img.to_rgba8();
                        let (iw0, ih0) = rgba.dimensions();
                        let color = egui::ColorImage::from_rgba_unmultiplied(
                            [iw0 as usize, ih0 as usize], rgba.as_raw());
                        let tex = ui.ctx().load_texture(format!("edit-{src}"),
                            color, egui::TextureOptions::LINEAR);
                        self.img_edit_cache.insert(src.clone(), ImgEditSrc {
                            tex, rgba: rgba.into_raw(),
                            w: iw0 as usize, h: ih0 as usize });
                    } else {
                        p.text(body.min, egui::Align2::LEFT_TOP,
                               "(imagen no soportada)", mono(10.0), TEXT_SECONDARY);
                        return;
                    }
                }
                let (tex_id, iw, ih) = {
                    let s = &self.img_edit_cache[&src];
                    (s.tex.id(), s.w as f32, s.h as f32)
                };
                // External tools: the web card carries its own tool
                // buttons / colour / save beside the canvas, so the
                // editor paints only the image and strokes.
                let external = sty_val(&w.style, &["external_tools"])
                    .and_then(|x| x.as_bool()).unwrap_or(false);
                let show_export = !w.export_action.is_empty() && !external;
                let exp_h = if show_export { 22.0 } else { 0.0 };
                let tool_h = if external { 0.0 } else { 22.0 };
                let img_rect = egui::Rect::from_min_max(
                    egui::pos2(body.min.x, body.min.y + tool_h + 2.0),
                    egui::pos2(body.max.x, body.max.y - exp_h - 2.0));
                if img_rect.height() <= 8.0 { return; }
                let scale = (img_rect.width() / iw).min(img_rect.height() / ih)
                    .max(0.0001);
                let disp = egui::vec2(iw * scale, ih * scale);
                let origin = img_rect.center() - disp / 2.0;
                let view = egui::Rect::from_min_size(origin, disp);
                p.image(tex_id, view,
                        egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                        egui::Color32::WHITE);
                let edit_key = format!("{}/{}", ext.id, w.id);
                let pen_color = sty_val(&w.style, &["pen_color", "penColor"])
                    .and_then(|x| x.as_str()).and_then(parse_css_color)
                    .unwrap_or(ACCENT_RED);
                {
                    let e = self.img_edit.entry(edit_key.clone()).or_default();
                    if e.src != src {
                        // New source image: web loadImage clears undo.
                        e.src = src.clone();
                        e.strokes.clear();
                        e.current = ImgStroke::default();
                    }
                    let tool_key =
                        format!("{}/state/img_tool_{}", ext.id, w.id);
                    if !self.inputs.contains_key(&tool_key) {
                        if let Some(def) = sty_val(&w.style, &["default_tool"])
                            .and_then(|x| x.as_str()) {
                            self.inputs.insert(tool_key.clone(),
                                               def.to_string());
                        }
                    }
                    if let Some(tool) = self.inputs.get(&tool_key) {
                        e.tool = match tool.as_str() {
                            "rect" => ImgTool::Rect,
                            "blur" => ImgTool::Blur,
                            "crop" => ImgTool::Crop,
                            _ => ImgTool::Pen,
                        };
                    }
                    if let Some(input) = sty_val(&w.style, &["color_input"])
                        .and_then(|x| x.as_str()) {
                        if let Some(col) = self.inputs
                            .get(&format!("{}/{}", ext.id, input))
                            .and_then(|v| parse_css_color_loose(v)) {
                            e.color = col;
                        }
                    }
                }
                let cur = self.img_edit.get(&edit_key).cloned().unwrap_or_default();
                // Tool buttons: rect / pen / blur / crop / undo.
                if !external {
                let tools = [("?", ImgTool::Rect), ("?", ImgTool::Pen),
                             ("¦", ImgTool::Blur), ("?", ImgTool::Crop)];
                let tool0 = egui::Rect::from_min_size(body.min, egui::vec2(26.0, 20.0));
                for (i, (label, tool)) in tools.iter().enumerate() {
                    let r = tool0.translate(egui::vec2(i as f32 * 28.0, 0.0));
                    let resp = ui.interact(r,
                        ui.id().with(("img-edit-tool", ext.id.as_str(), &w.id, i)),
                        egui::Sense::click());
                    let active = cur.tool == *tool;
                    p.rect_filled(r, 3.0, if active { alpha(ACCENT_CYAN, 40) }
                                  else { alpha(TEXT_PRIMARY, 8) });
                    p.rect_stroke(r, 3.0, egui::Stroke::new(1.0,
                        if active { ACCENT_CYAN } else { BORDER_COLOR }),
                        egui::StrokeKind::Inside);
                    p.text(r.center(), egui::Align2::CENTER_CENTER, *label,
                           sans(11.0), if active { ACCENT_CYAN } else { TEXT_SECONDARY });
                    if resp.clicked() {
                        self.img_edit.entry(edit_key.clone()).or_default().tool = *tool;
                    }
                }
                // Colour swatches (pen/rect), after the tool buttons.
                let palette = [ACCENT_RED, ACCENT_YELLOW, ACCENT_GREEN, ACCENT_CYAN];
                let palette_x0 = tool0.min.x + tools.len() as f32 * 28.0 + 12.0;
                for (i, col) in palette.iter().enumerate() {
                    let cx = palette_x0 + i as f32 * 20.0;
                    let r = egui::Rect::from_center_size(
                        egui::pos2(cx, tool0.center().y), egui::vec2(14.0, 14.0));
                    let resp = ui.interact(r,
                        ui.id().with(("img-edit-color", ext.id.as_str(), &w.id, i)),
                        egui::Sense::click());
                    p.circle_filled(r.center(), 6.0, *col);
                    if cur.color == *col || resp.hovered() {
                        p.circle_stroke(r.center(), 7.0,
                                        egui::Stroke::new(1.5, egui::Color32::WHITE));
                    }
                    if resp.clicked() {
                        self.img_edit.entry(edit_key.clone()).or_default().color = *col;
                    }
                }
                let undo_r = tool0.translate(egui::vec2((tools.len() as f32) * 28.0 + 84.0, 0.0));
                let undo = ui.interact(undo_r,
                    ui.id().with(("img-edit-undo", ext.id.as_str(), &w.id)),
                    egui::Sense::click());
                p.rect_filled(undo_r, 3.0, alpha(TEXT_PRIMARY, 8));
                p.text(undo_r.center(), egui::Align2::CENTER_CENTER, "?",
                       sans(11.0), TEXT_SECONDARY);
                if undo.clicked() {
                    self.img_edit.entry(edit_key.clone()).or_default().strokes.pop();
                }
                }
                // Drag on the image draws a stroke (image pixel coords).
                let resp = ui.interact(view,
                    ui.id().with(("img-edit-view", ext.id.as_str(), &w.id)),
                    egui::Sense::drag());
                if std::env::var("CF_DEBUG_RECTS").is_ok() {
                    eprintln!("editor_view {} {} {} {} {} {}", ext.id, w.id,
                              view.min.x, view.min.y, view.max.x, view.max.y);
                }
                self.seen_widgets.insert(format!("{}/{}", ext.id, w.id));
                if std::env::var("CF_DEBUG_EDIT").is_ok()
                    && (resp.drag_started() || resp.drag_stopped()) {
                    eprintln!("view f{} hover={} down_on={} dragged={} started={} stopped={} rect {:?}",
                              self.frames, resp.hovered(),
                              resp.is_pointer_button_down_on(), resp.dragged(),
                              resp.drag_started(), resp.drag_stopped(), view);
                }
                let to_img = |pos: egui::Pos2| egui::pos2(
                    ((pos.x - origin.x) / scale).clamp(0.0, iw),
                    ((pos.y - origin.y) / scale).clamp(0.0, ih));
                if resp.drag_started() {
                    if let Some(pos) = resp.interact_pointer_pos() {
                        let e = self.img_edit.entry(edit_key.clone()).or_default();
                        e.current = ImgStroke { tool: e.tool, pts: vec![to_img(pos)],
                                                color: e.color };
                        if std::env::var("CF_DEBUG_EDIT").is_ok() {
                            eprintln!("drag started at {pos:?} tool {:?}", e.tool);
                        }
                    } else if std::env::var("CF_DEBUG_EDIT").is_ok() {
                        eprintln!("drag started without pointer pos");
                    }
                }
                if resp.dragged() {
                    if let Some(pos) = resp.interact_pointer_pos() {
                        let e = self.img_edit.entry(edit_key.clone()).or_default();
                        if e.current.pts.len() < 400 { e.current.pts.push(to_img(pos)); }
                        if std::env::var("CF_DEBUG_EDIT").is_ok() {
                            eprintln!("dragged pts={} at {pos:?}", e.current.pts.len());
                        }
                    }
                }
                if resp.drag_stopped() {
                    let e = self.img_edit.entry(edit_key.clone()).or_default();
                    if std::env::var("CF_DEBUG_EDIT").is_ok() {
                        eprintln!("drag stopped pts={}", e.current.pts.len());
                    }
                    if e.current.pts.len() >= 2 {
                        if std::env::var("CF_DEBUG_EDIT").is_ok() {
                            eprintln!("stroke {:?} pts={} color={:?}",
                                      e.current.tool, e.current.pts.len(),
                                      e.current.color);
                        }
                        let done = std::mem::take(&mut e.current);
                        e.strokes.push(done);
                    } else { e.current = ImgStroke::default(); }
                }
                if let Some(e) = self.img_edit.get(&edit_key) {
                    let mut all: Vec<&ImgStroke> = e.strokes.iter().collect();
                    if e.current.pts.len() >= 2 { all.push(&e.current); }
                    for s in all {
                        let a = origin + s.pts[0].to_vec2() * scale;
                        let b = origin + s.pts[s.pts.len() - 1].to_vec2() * scale;
                        let r = egui::Rect::from_two_pos(a, b);
                        match s.tool {
                            ImgTool::Rect => {
                                p.rect_stroke(r, 0.0,
                                    egui::Stroke::new(2.0, s.color), egui::StrokeKind::Inside);
                            }
                            ImgTool::Pen => {
                                for pair in s.pts.windows(2) {
                                    p.line_segment([origin + pair[0].to_vec2() * scale,
                                                    origin + pair[1].to_vec2() * scale],
                                                   egui::Stroke::new(2.0, s.color));
                                }
                            }
                            ImgTool::Blur => {
                                p.rect_filled(r, 0.0, alpha(egui::Color32::WHITE, 30));
                                p.rect_stroke(r, 0.0, egui::Stroke::new(1.0,
                                    alpha(egui::Color32::WHITE, 120)), egui::StrokeKind::Inside);
                                p.text(r.center(), egui::Align2::CENTER_CENTER, "¦",
                                       sans(12.0), egui::Color32::WHITE);
                            }
                            ImgTool::Crop => {
                                let full = view;
                                let shade = alpha(egui::Color32::BLACK, 150);
                                for rr in [egui::Rect::from_min_max(full.min, egui::pos2(full.max.x, r.min.y)),
                                           egui::Rect::from_min_max(egui::pos2(full.min.x, r.max.y), full.max),
                                           egui::Rect::from_min_max(egui::pos2(full.min.x, r.min.y), egui::pos2(r.min.x, r.max.y)),
                                           egui::Rect::from_min_max(egui::pos2(r.max.x, r.min.y), egui::pos2(full.max.x, r.max.y))] {
                                    p.rect_filled(rr, 0.0, shade);
                                }
                                p.rect_stroke(r, 0.0, egui::Stroke::new(1.5, ACCENT_YELLOW),
                                              egui::StrokeKind::Inside);
                            }
                        }
                    }
                }
                if show_export {
                    let br = egui::Rect::from_min_size(
                        egui::pos2(body.max.x - 110.0, body.max.y - 20.0),
                        egui::vec2(110.0, 20.0));
                    let resp = ui.interact(br,
                        ui.id().with(("img-edit-export", ext.id.as_str(), &w.id)),
                        egui::Sense::click());
                    p.rect_filled(br, 3.0, if resp.hovered() { alpha(ACCENT_GREEN, 40) }
                                  else { alpha(ACCENT_GREEN, 18) });
                    p.rect_stroke(br, 3.0, egui::Stroke::new(1.0, alpha(ACCENT_GREEN, 140)),
                                  egui::StrokeKind::Inside);
                    p.text(br.center(), egui::Align2::CENTER_CENTER, "Exportar",
                           sans(10.5), ACCENT_GREEN);
                    if resp.clicked() {
                        let data_url = self.img_edit_cache.get(&src).and_then(|s| {
                            let strokes = self.img_edit.get(&edit_key)
                                .map(|e| e.strokes.clone()).unwrap_or_default();
                            let (buf, cw, ch) = draw_strokes(&s.rgba, s.w, s.h, &strokes);
                            encode_png(&buf, cw as u32, ch as u32).map(|png| {
                                format!("data:image/png;base64,{}", encode_base64(&png))
                            })
                        });
                        if let Some(data_url) = data_url {
                            let field = if w.input_name.is_empty() { "data_url" }
                                else { &w.input_name };
                            // Typed fields join the export, like a button's
                            // `inputs` map (e.g. the key an icon goes to).
                            let mut obj = serde_json::Map::new();
                            obj.insert(field.to_string(),
                                       serde_json::Value::String(data_url));
                            for (k, wid) in &w.input_map {
                                let text = self.inputs
                                    .get(&format!("{}/{}", ext.id, wid))
                                    .cloned().unwrap_or_default();
                                insert_nested(&mut obj, k,
                                              serde_json::Value::String(text));
                            }
                            // Optional crop fractions (the last Crop stroke),
                            // for actions that store a crop instead of pixels.
                            if std::env::var("CF_DEBUG_TEXT").is_ok() {
                                eprintln!("editor export strokes={:?}",
                                    self.img_edit.get(&edit_key).map(|e| {
                                        e.strokes.iter().map(|s| s.tool)
                                            .collect::<Vec<_>>()
                                    }));
                            }
                            if sty_val(&w.style, &["export_crop_fractions",
                                                   "exportCropFractions"])
                                .and_then(|x| x.as_bool()).unwrap_or(false) {
                                let crop = self.img_edit.get(&edit_key)
                                    .and_then(|e| e.strokes.iter().rev().find_map(|s| {
                                        if s.tool != ImgTool::Crop || s.pts.len() < 2 {
                                            return None;
                                        }
                                        Some((s.pts[0], *s.pts.last().unwrap()))
                                    }));
                                if let Some((a, b)) = crop {
                                    let (fx, fy, fs) = crop_fractions(
                                        a.x, a.y, b.x, b.y, iw, ih);
                                    insert_nested(&mut obj, "crop.fx",
                                                  serde_json::json!(fx));
                                    insert_nested(&mut obj, "crop.fy",
                                                  serde_json::json!(fy));
                                    insert_nested(&mut obj, "crop.fs",
                                                  serde_json::json!(fs));
                                }
                            }
                            // Slot fields join the export like a button's
                            // `slot_payload` (resolved from the editor's slot).
                            if !w.slot_payload.is_empty() && !w.from_slot.is_empty() {
                                if let Some(slotv) = self.slots.get(
                                        &format!("{}/{}", ext.id, w.from_slot)) {
                                    for (k, path) in &w.slot_payload {
                                        if let Some(v) = resolve_path_templated(
                                                slotv, path, &self.inputs, &ext.id) {
                                            insert_nested(&mut obj, k, v.clone());
                                        }
                                    }
                                }
                            }
                            let body = serde_json::Value::Object(obj);
                            let slot_key = if w.slot.is_empty() { None }
                                else { Some(format!("slot:{}", w.slot)) };
                            self.run_action(&ext.id, &w.export_action, Some(body),
                                            &w.export_action, false, slot_key);                        }
                    }
                }
                return;
            }
            "heading" | "title" | "paragraph" | "subtitle" | "muted" | "caption" => {
                let mut text = w.label.clone();
                // Selected-cell heading: style.slot_format over the
                // selected_key slot index, alt format on one column.
                if let Some(fmt) = sty_val(&w.style, &["slot_format"])
                    .and_then(|x| x.as_str()) {
                    let idx = self.slots
                        .get(&format!("{}/selected_key", ext.id))
                        .and_then(|v| v.get("index"))
                        .and_then(|v| v.as_i64()).unwrap_or(0);
                    let modulus = sty_val(&w.style, &["slot_format_mod"])
                        .and_then(|x| x.as_i64()).unwrap_or(0);
                    let eq = sty_val(&w.style, &["slot_format_eq"])
                        .and_then(|x| x.as_i64()).unwrap_or(-1);
                    let add = sty_val(&w.style, &["slot_format_add"])
                        .and_then(|x| x.as_i64()).unwrap_or(0);
                    let chosen = if modulus > 0 && idx % modulus == eq {
                        sty_val(&w.style, &["slot_format_alt"])
                            .and_then(|x| x.as_str()).unwrap_or(fmt)
                    } else { fmt };
                    text = chosen.replacen("{}", &(idx + add).to_string(), 1);
                }
                if let Some(ctx) = self.item_stack.last() {
                    if text.contains('{') {
                        text = apply_item_template(&text, &ctx.value);
                    }
                }
                if !w.from_slot.is_empty() {
                    // Text from a shared result slot (e.g. OCR text).
                    if let Some(v) = self.slots.get(&format!("{}/{}", ext.id, w.from_slot)) {
                        if let Some(s) = leaf_value_text(w, v) {
                            if !s.is_empty() { text = s; }
                        }
                    }
                } else if w.value_path.starts_with("$item") {
                    if let Some(ctx) = self.item_stack.last() {
                        let path = w.value_path.trim_start_matches("$item")
                            .trim_start_matches('.');
                        let v = if path.is_empty() { ctx.value.clone() }
                            else { resolve_path(&ctx.value, path).cloned()
                                .unwrap_or(serde_json::Value::Null) };
                        let s = leaf_value_text(w, &v).unwrap_or_else(|| scalar_text(&v));
                        if !s.is_empty() { text = s; }
                    }
                } else if !w.action.is_empty() {
                    if w.method == "POST" && !w.data.is_null() {
                        self.ensure_value_post(ext, &w.action, w.data.clone(),
                                               w.poll_interval_ms);
                    } else {
                        self.ensure_value(ext, &w.action, w.poll_interval_ms);
                    }
                    if let Some(sv) = self.value_of(&ext.id, &w.action) {
                        // `$response.` paths read metadata returned next to
                        // `value` (e.g. process_manager's `system` stats).
                        let base = if w.value_path.starts_with("$response") {
                            sv.response.clone()
                        } else { sv.value.clone() };
                        if let Some(v) = &base {
                            if !w.value_path.is_empty() || !w.format.is_empty() {
                                if let Some(s) = leaf_value_text_ctx(
                                    w, v, Some((&self.inputs, &ext.id))) {
                                    if !s.is_empty() { text = s; }
                                }
                            } else {
                                let s = if v.is_string() { scalar_text(v) }
                                        else { v.get("text").or_else(|| v.get("label"))
                                            .map(|x| scalar_text(x)).unwrap_or_else(|| scalar_text(v)) };
                                if !s.is_empty() { text = s; }
                            }
                        }
                    }
                }
                if std::env::var("CF_DEBUG_TEXT").is_ok() {
                    let act = if !w.watch_action.is_empty() { &w.watch_action } else { &w.action };
                    eprintln!("text id={} kind={} action={} vp={} fmt={} has_val={} text={:?}",
                              w.id, kind, act, w.value_path, w.format,
                              self.value_of(&ext.id, act).and_then(|s| s.value.as_ref()).is_some(),
                              text);
                }
                let heading = matches!(kind, "heading" | "title");
                if std::env::var("CF_DEBUG_TEXT").is_ok() {
                    let act = if !w.watch_action.is_empty() { &w.watch_action } else { &w.action };
                    eprintln!("text id={} kind={} action={} vp={} fmt={} has_val={} text={:?}",
                              w.id, kind, act, w.value_path, w.format,
                              self.value_of(&ext.id, act).and_then(|s| s.value.as_ref()).is_some(),
                              text);
                }
                let fs = st.font_size.unwrap_or(if heading { 16.0 } else { 12.0 });
                let mut font = if st.mono.unwrap_or(false) { mono(fs) } else { sans(fs) };
                if st.bold {
                    font = egui::FontId::new(fs, egui::FontFamily::Name("bold".into()));
                }
                let col = dim(self.color_when(&ext.id, w,
                    st.color.unwrap_or_else(|| text_default_color(kind))),
                    st.opacity);
                let row_h = ui.ctx().fonts(|fonts| fonts.row_height(&font));
                if std::env::var("CF_DEBUG_SHOT").is_ok() {
                    eprintln!("text_metric {} {} row={} fs={}", ext.id, w.id, row_h, fs);
                }
                let step = st.line_height.map(|h| h.max(row_h)).unwrap_or(row_h);
                // The rect is the real limit; a low cap truncated long
                // reports even inside a scroll container.
                let max_lines = ((body.height() / step).floor() as usize)
                    .clamp(1, 200);
                let mut yy = body.min.y;
                let talign = st.text_align.or(st.align).unwrap_or(Align::Start);
                // CSS nowrap + ellipsis: one line, truncated with a
                // single ellipsis, never wrapped onto a second line.
                let mut wrapped = if st.ellipsis {
                    vec![fit_text(p, &text, &font, body.width())]
                } else {
                    wrap_text_px(p, &text, &font, body.width(), max_lines)
                };
                // Clamp like the web: the last visible line ends with an ellipsis
                // when the text does not fit. Compare whitespace-normalised:
                // wrapped lines drop the spaces between words, so a raw
                // char count always looks truncated.
                let shown = wrapped.join(" ");
                let full = text.split_whitespace().collect::<Vec<_>>().join(" ");
                if !st.ellipsis && shown.chars().count() < full.chars().count() {
                    if let Some(last) = wrapped.last_mut() {
                        while last.chars().count() > 1
                            && p.layout_no_wrap(format!("{last}…"), font.clone(), col)
                                .size().x > body.width() {
                            last.pop();
                        }
                        last.push('…');
                    }
                }
                if std::env::var("CF_DEBUG_TEXT").is_ok() {
                    eprintln!("para {} lines={} max={}", w.id, wrapped.len(),
                              max_lines);
                }
                for line in wrapped {
                    match talign {
                        Align::Center => self.draw_rich_text(
                            ui, p, egui::pos2(body.center().x, yy),
                            egui::Align2::CENTER_TOP, &line, font.clone(), col),
                        Align::End => self.draw_rich_text(
                            ui, p, egui::pos2(body.max.x, yy),
                            egui::Align2::RIGHT_TOP, &line, font.clone(), col),
                        _ => self.draw_rich_text(
                            ui, p, egui::pos2(body.min.x, yy),
                            egui::Align2::LEFT_TOP, &line, font.clone(), col),
                    }
                    yy += step;
                }
                return;
            }
            "icon" => {
                let name = if w.icon.is_empty() { &w.label } else { &w.icon };
                let fs = st.font_size.unwrap_or(18.0);
                let col = st.color.unwrap_or(TEXT_SECONDARY);
                let resp = if w.action.is_empty() {
                    None
                } else {
                    Some(ui.interact(
                        body, ui.id().with(("lay-icon", ext.id.as_str(), &w.id,
                                             body.min.x as i32, body.min.y as i32)),
                        egui::Sense::click()))
                };
                if let Some(r) = &resp {
                    if r.hovered() {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                }
                if let Some(icon) = feather::normalize(name) {
                    feather::draw(p, &icon, body.center(), fs, col);
                } else {
                    p.text(body.center(), egui::Align2::CENTER_CENTER,
                           fit_text(p, name, &sans(fs), body.width() - 4.0),
                           sans(fs), col);
                }
                if let Some(r) = resp {
                    if r.clicked() {
                        let label = if w.label.is_empty() { &w.action } else { &w.label };
                        self.trigger_widget_action(&ext.id, w, label, None);
                    }
                }
                return;
            }
            "textarea" => {
                // Converted <textarea> in the layout tree: its CSS box
                // (bg/border/radius/padding/sans font) and allocated
                // rect, not the generic painter's tall mono slab.
                let key = format!("{}/{}", ext.id, w.id);
                if self.slot_field_text(ext, w).is_none()
                    && !self.inputs.contains_key(&key) {
                    if !w.watch_action.is_empty() {
                        self.ensure_value(ext, &w.watch_action.clone(),
                                          w.poll_interval_ms.or(Some(0)));
                        if let Some(v) = self.value_of(&ext.id, &w.watch_action)
                            .and_then(|s| s.value.clone()) {
                            if let Some(t) = leaf_value_text(w, &v) {
                                self.inputs.insert(key.clone(), t);
                            }
                        }
                    } else {
                        self.inputs.insert(key.clone(),
                                           w.default_value.clone());
                    }
                }
                let mut text = self.inputs.get(&key).cloned()
                    .unwrap_or_else(|| w.default_value.clone());
                let resp = text_area_styled(
                    ui, body, &mut text, &w.placeholder,
                    &format!("lay-textarea-{}-{}", ext.id, w.id), Some(st));
                if w.autofocus { self.autofocus(&key, &resp); }
                if resp.changed() || self.inputs.contains_key(&key) {
                    self.inputs.insert(key, text);
                }
                return;
            }
            "field" | "text_entry" => {
                let key = format!("{}/{}", ext.id, w.id);
                if self.slot_field_text(ext, w).is_none()
                    && !self.inputs.contains_key(&key) {
                    // Prefill only from a watch action: a field whose
                    // `action` is a command (search/download) must never be
                    // GET-fetched without its input.
                    let load_action = w.watch_action.as_str();
                    if !w.default_from_slot.is_empty() {
                        // Seed from a shared slot once (e.g. the selected
                        // MSD key's actions as pretty JSON).
                        if let Some(v) = self.slots.get(
                                &format!("{}/{}", ext.id, w.default_from_slot)) {
                            if let Some(t) = leaf_value_text(w, v) {
                                self.inputs.insert(key.clone(), t);
                            }
                        } else {
                            self.inputs.insert(key.clone(), w.default_value.clone());
                        }
                    } else if !load_action.is_empty() {
                        self.ensure_value(ext, load_action,
                                          w.poll_interval_ms.or(Some(0)));
                        if let Some(v) = self.value_of(&ext.id, load_action)
                            .and_then(|s| s.value.clone()) {
                            if let Some(t) = leaf_value_text(w, &v) {
                                self.inputs.insert(key.clone(), t);
                            }
                        }
                        // No value yet: leave the key unset so the next
                        // frame retries once get_state lands; caching an
                        // empty default painted blank forever.
                    } else {
                        self.inputs.insert(key.clone(), w.default_value.clone());
                    }
                }
                let mut text = self.inputs.get(&key).cloned()
                    .unwrap_or_else(|| w.default_value.clone());
                if w.input_type == "color" {
                    // <input type=color>: a swatch showing the current
                    // colour (web: green bar for the Play key), click
                    // opens a picker; the hex feeds inputs like a field.
                    if parse_css_color_loose(&text).is_none() {
                        text = if parse_css_color_loose(&w.default_value).is_some() {
                            w.default_value.clone()
                        } else { "#000000".to_string() };
                    }
                    let col = parse_css_color_loose(&text)
                        .unwrap_or(egui::Color32::BLACK);
                    let resp = ui.interact(
                        body, ui.id().with(("lay-color", ext.id.as_str(), &w.id)),
                        egui::Sense::click());
                    if resp.hovered() {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                    // Box from the converted CSS (bg/border/radius/
                    // padding), not the theme: web `.ce-bar input`
                    // is a bordered rounded box and the colour well
                    // sits inside its padding.
                    let radius = st.radius.unwrap_or(3.0);
                    p.rect_filled(body, radius, st.bg.unwrap_or(BG_SECONDARY));
                    p.rect_stroke(body, radius, egui::Stroke::new(
                        st.border_w.unwrap_or(1.0),
                        if resp.hovered() { ACCENT_CYAN }
                        else { st.border.unwrap_or(BORDER_COLOR) }),
                        egui::StrokeKind::Inside);
                    let inset_x = if st.pad_l > 0.0 { st.pad_l + 2.0 } else { 6.0 };
                    let bar = egui::Rect::from_min_max(
                        egui::pos2(body.min.x + inset_x, body.center().y - 2.0),
                        egui::pos2(body.max.x - inset_x, body.center().y + 2.0));
                    p.rect_filled(bar, 1.0, col);
                    let open_key = format!("{key}\u{1}color-open");
                    if resp.clicked() {
                        let open = self.inputs.get(&open_key)
                            .map(|v| v == "1").unwrap_or(false);
                        self.inputs.insert(open_key.clone(),
                                           if open { "0" } else { "1" }.into());
                    }
                    if self.inputs.get(&open_key).map(|v| v == "1").unwrap_or(false) {
                        let mut picked = col;
                        egui::Area::new(ui.id().with(("color-pop", ext.id.as_str(), &w.id)))
                            .order(egui::Order::Foreground)
                            .fixed_pos(egui::pos2(body.min.x, body.max.y + 4.0))
                            .show(ui.ctx(), |ui| {
                                egui::Frame::popup(ui.style()).show(ui, |ui| {
                                    if egui::color_picker::color_picker_color32(
                                            ui, &mut picked,
                                            egui::color_picker::Alpha::Opaque) {
                                        text = format!("#{:02x}{:02x}{:02x}",
                                                       picked.r(), picked.g(),
                                                       picked.b());
                                    }
                                });
                            });
                    }
                    self.inputs.insert(key.clone(), text);
                    return;
                }
                let resp = text_input_styled(
                    ui, body, &mut text, &w.placeholder,
                    w.input_type == "password",
                    &format!("lay-field-{}-{}", ext.id, w.id), Some(st));
                if w.autofocus { self.autofocus(&key, &resp); }
                if std::env::var("CF_DEBUG_TEXT").is_ok() {
                    eprintln!("field {} id={:?} mem={:?} focus={} clicked={} text={:?}",
                              w.id, resp.id,
                              ui.memory(|m| m.focused()),
                              resp.has_focus(),
                              resp.clicked(), text);
                }
                if resp.changed() || self.inputs.contains_key(&key) {
                    self.inputs.insert(key.clone(), text.clone());
                }
                if ui.input(|i| i.key_pressed(egui::Key::Enter))
                    && (resp.has_focus() || resp.lost_focus())
                    && !w.action.is_empty() {
                    let field = if w.input_name.is_empty() || w.input_name == "value" {
                        if w.id.is_empty() { "value".to_string() } else { w.id.clone() }
                    } else { w.input_name.clone() };
                    let mut obj = serde_json::Map::new();
                    obj.insert(field, serde_json::Value::String(text.trim().to_string()));
                    self.trigger_widget_action(&ext.id, w, &w.action,
                                               Some(serde_json::Value::Object(obj)));
                }
                return;
            }
            "bar" | "gauge" => {
                let is_seek = w.audio_action == "seek";
                let is_volume = w.audio_action == "volume";
                let mut frac: Option<f32> = None;
                if is_volume {
                    let ast = self.audio.state();
                    frac = Some(if ast.muted { 0.0 } else { ast.volume * 100.0 });
                } else if is_seek {
                    let ast = self.audio.state();
                    if ast.duration > 0.0 {
                        frac = Some((ast.position / ast.duration * 100.0).clamp(0.0, 100.0));
                    } else {
                        frac = Some(0.0);
                    }
                } else if !w.action.is_empty() {
                    self.ensure_value(ext, &w.action, w.poll_interval_ms);
                    if let Some(sv) = self.value_of(&ext.id, &w.action) {
                        if let Some(v) = &sv.value {
                            let val = if w.value_path.is_empty() { v }
                                else { resolve_path(v, &w.value_path).unwrap_or(v) };
                            frac = parse_percent_value(val)
                                .or_else(|| scalar_f32(val).map(|x| x.clamp(0.0, 100.0)));
                        }
                    }
                }
                let scale = sty_val(&w.style, &["scale"])
                    .and_then(parse_f32_value).unwrap_or(1.0);
                let frac = match frac {
                    Some(f) => (f * scale / 100.0).clamp(0.0, 1.0),
                    None => sty_val(&w.style, &["percent", "value"])
                        .and_then(parse_f32_value)
                        .map(|f| (f * scale / 100.0).clamp(0.0, 1.0))
                        .unwrap_or(0.0),
                };
                let track_col = sty_val(&w.style, &["track", "track_color", "bg"])
                    .and_then(|x| x.as_str()).and_then(parse_css_color_loose)
                    .unwrap_or(egui::Color32::from_rgb(0x1e, 0x23, 0x2c));
                let fill_col = sty_val(&w.style, &["fill", "fill_color", "color"])
                    .and_then(|x| x.as_str()).and_then(parse_css_color_loose)
                    .unwrap_or(ACCENT_CYAN);
                let radius = st.radius.unwrap_or(body.height().min(body.width()) / 2.0);
                p.rect_filled(body, radius, track_col);
                if frac > 0.0 {
                    let fill = egui::Rect::from_min_size(
                        body.min,
                        egui::vec2((body.width() * frac).max(2.0), body.height()));
                    p.rect_filled(fill, radius, fill_col);
                }
                if is_seek || is_volume {
                    let thumb_x = body.min.x + body.width() * frac;
                    p.circle_filled(egui::pos2(thumb_x.clamp(body.min.x, body.max.x),
                                               body.center().y),
                                    if is_volume { 4.0 } else { 6.0 }, fill_col);
                    let resp = ui.interact(
                        body.expand2(egui::vec2(2.0, 8.0)),
                        ui.id().with(("lay-seek", ext.id.as_str(), &w.id)),
                        egui::Sense::click_and_drag());
                    if resp.hovered() {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                    let apply = if is_volume {
                        resp.clicked() || resp.dragged() || resp.drag_stopped()
                    } else {
                        resp.clicked() || resp.drag_stopped()
                    };
                    if apply {
                        if let Some(pos) = resp.interact_pointer_pos() {
                            let f = ((pos.x - body.min.x) / body.width().max(1.0))
                                .clamp(0.0, 1.0);
                            if is_volume {
                                if std::env::var("CF_DEBUG_RECTS").is_ok() {
                                    eprintln!("volume set {f:.2}");
                                }
                                self.audio.set_volume(f);
                            } else {
                                let dur = self.audio.state().duration;
                                if dur > 0.0 { self.audio.seek(f * dur); }
                            }
                        }
                    }
                }
                return;
            }
            "count" => {
                let key_action = if !w.watch_action.is_empty() {
                    w.watch_action.clone()
                } else if !w.action.is_empty() {
                    w.action.clone()
                } else {
                    // Count children if no action is bound.
                    let n = w.children.len();
                    let cw = WidgetDef { value_path: "$count".into(),
                                          format: w.format.clone(), ..w.clone() };
                    let txt = leaf_value_text(&cw, &serde_json::json!(vec![0; n]))
                        .unwrap_or_else(|| n.to_string());
                    let fs = st.font_size.unwrap_or(10.0);
                    let col = st.color.unwrap_or(TEXT_SECONDARY);
                    p.text(egui::pos2(body.min.x, body.center().y),
                           egui::Align2::LEFT_CENTER, &txt, sans(fs), col);
                    return;
                };
                self.ensure_value(ext, &key_action, w.poll_interval_ms);
                let val = self.value_of(&ext.id, &key_action)
                    .and_then(|s| s.value.clone());
                let mut cw = w.clone();
                if cw.value_path.is_empty() { cw.value_path = "$count".into(); }
                let mut txt = val.as_ref().and_then(|v| leaf_value_text(&cw, v))
                    .unwrap_or_else(|| "0".into());
                if txt.starts_with("1 ") && w.format.trim_end().ends_with('s') {
                    txt.pop();
                }
                let fs = st.font_size.unwrap_or(10.0);
                let col = st.color.unwrap_or(TEXT_SECONDARY);
                let talign = st.text_align.or(st.align).unwrap_or(Align::Start);
                let font = sans(fs);
                let t = fit_text(p, &txt, &font, body.width());
                match talign {
                    Align::Center => p.text(egui::pos2(body.center().x, body.center().y),
                        egui::Align2::CENTER_CENTER, t, font, col),
                    Align::End => p.text(egui::pos2(body.max.x, body.center().y),
                        egui::Align2::RIGHT_CENTER, t, font, col),
                    _ => p.text(egui::pos2(body.min.x, body.center().y),
                        egui::Align2::LEFT_CENTER, t, font, col),
                };
                return;
            }
            "status_text" => {
                if !w.action.is_empty() {
                    self.ensure_value(ext, &w.action, w.poll_interval_ms);
                }
                let val = if !w.action.is_empty() {
                    self.value_of(&ext.id, &w.action)
                        .and_then(|s| s.value.clone())
                } else { None };
                let obj = val.as_ref().and_then(|v| v.as_object());
                let status = obj.and_then(|o| o.get("status"))
                    .and_then(|s| s.as_str()).unwrap_or("");
                if let Some(o) = obj {
                    let tmpl = if !w.format.is_empty() {
                        Some(w.format.as_str())
                    } else {
                        None
                    };
                    let (txt, color) = match status {
                        "completed" => {
                            let msg = if let Some(t) = tmpl {
                                apply_item_template(t, &serde_json::Value::Object(o.clone()))
                            } else {
                                let total = o.get("total").and_then(scalar_f32).unwrap_or(0.0);
                                format!("Done! {:.0} tracks downloaded.", total)
                            };
                            (msg, ACCENT_GREEN)
                        }
                        "error" => {
                            let err = o.get("error").and_then(|x| x.as_str()).unwrap_or("Unknown");
                            let msg = if let Some(t) = tmpl {
                                apply_item_template(t, &serde_json::Value::Object(o.clone()))
                            } else { format!("Error: {err}") };
                            (msg, ACCENT_RED)
                        }
                        "cancelled" | "canceled" => {
                            let msg = if let Some(t) = tmpl {
                                apply_item_template(t, &serde_json::Value::Object(o.clone()))
                            } else { "Download cancelled.".to_string() };
                            (msg, egui::Color32::from_rgb(0xff, 0xab, 0x40))
                        }
                        _ => (String::new(), TEXT_SECONDARY),
                    };
                    if !txt.is_empty() {
                        let fs = st.font_size.unwrap_or(11.0);
                        let font = sans(fs);
                        let max_lines = (((body.height()) / (fs * 1.4)).floor() as usize)
                            .clamp(1, 4);
                        let mut yy = body.min.y;
                        for line in wrap_text_px(p, &txt, &font, body.width(), max_lines) {
                            match st.text_align.or(st.align).unwrap_or(Align::Center) {
                                Align::Start => p.text(
                                    egui::pos2(body.min.x, yy), egui::Align2::LEFT_TOP,
                                    &line, font.clone(), color),
                                Align::End => p.text(
                                    egui::pos2(body.max.x, yy), egui::Align2::RIGHT_TOP,
                                    &line, font.clone(), color),
                                _ => p.text(
                                    egui::pos2(body.center().x, yy), egui::Align2::CENTER_TOP,
                                    &line, font.clone(), color),
                            };
                            yy += fs * 1.4;
                        }
                    }
                }
                return;
            }
            "image" => {
                let mut src = sty_val(&w.style, &["src", "url", "image"])
                    .and_then(|x| x.as_str()).unwrap_or("").to_string();
                // Repeat-row src template (`/ext-data/<id>/capturas/
                // {file}`) resolves against the current item.
                if src.contains('{') {
                    if let Some(ctx) = self.item_stack.last() {
                        src = apply_item_template(&src, &ctx.value);
                    }
                }
                if !w.from_slot.is_empty() {
                    // Image from a shared result slot (e.g. a capture item):
                    // `value_path` picks the field, `image_prefix` the URL.
                    if let Some(v) = self.slots.get(&format!("{}/{}", ext.id, w.from_slot)) {
                        let target = if w.value_path.is_empty() { v }
                            else { resolve_path(v, &w.value_path).unwrap_or(v) };
                        let s = target.as_str().map(|x| x.to_string())
                            .unwrap_or_else(|| scalar_text(target));
                        if !s.is_empty() {
                            src = if s.starts_with('/') || s.starts_with("data:") { s }
                                else {
                                    let pref = sty_val(&w.style,
                                        &["image_prefix", "imagePrefix"])
                                        .and_then(|x| x.as_str()).unwrap_or("");
                                    format!("{pref}{s}")
                                };
                        }
                    }
                }
                if !w.action.is_empty() {
                    self.ensure_value(ext, &w.action, w.poll_interval_ms);
                    if let Some(sv) = self.value_of(&ext.id, &w.action) {
                        if let Some(v) = &sv.value {
                            if let Some(s) = v.as_str() {
                                if !s.is_empty() { src = s.to_string(); }
                            }
                        }
                    }
                }
                let tex_any = if src.starts_with("data:") {
                    self.data_image(&src, ui.ctx())
                } else if src.starts_with('/') {
                    self.host_image(&src)
                } else { None };
                if let Some(tex) = tex_any {
                    let ts = tex.size_vec2();
                    let fit = sty_val(&w.style,
                        &["object_fit", "objectFit"])
                        .and_then(|x| x.as_str()).unwrap_or("");
                    let cr = p.with_clip_rect(body);
                    if fit.eq_ignore_ascii_case("cover") {
                        // CSS object-fit:cover fills the box and
                        // centre-crops (history thumb 56x34).
                        cr.image(tex.id(), body, cover_uv(ts, body.size()),
                                 egui::Color32::WHITE);
                    } else {
                        let scale = if ts.x > 0.0 && ts.y > 0.0 {
                            (body.width() / ts.x).min(body.height() / ts.y)
                        } else { 1.0 };
                        let size = egui::vec2(ts.x * scale, ts.y * scale);
                        let dst = egui::Rect::from_center_size(
                            body.center(), size);
                        cr.image(tex.id(), dst,
                            egui::Rect::from_min_max(egui::pos2(0.0, 0.0),
                                                     egui::pos2(1.0, 1.0)),
                            egui::Color32::WHITE);
                    }
                    return;
                }
                // While loading / on error the web paints the empty
                // img box, never the src URL as copy.
                let radius = st.radius.unwrap_or(4.0);
                p.rect_filled(body, radius,
                              alpha(TEXT_PRIMARY, 10));
                if src.is_empty() {
                    p.text(body.center(), egui::Align2::CENTER_CENTER,
                           "(no image)", mono(10.0), TEXT_SECONDARY);
                }
                return;
            }
            "badge" => {
                // Layout badge: a pill with its label as written (the
                // generic status badge would uppercase it as a sublabel
                // and paint a loading payload under it).
                let fs = st.font_size.unwrap_or(10.0);
                let text = self.item_stack.last()
                    .map(|ctx| apply_item_template(&w.label, &ctx.value))
                    .unwrap_or_else(|| w.label.clone());
                let pill = egui::Rect::from_min_size(body.min,
                    egui::vec2(body.width().min(
                        text_width(p, &text, sans(fs), 0.0) + 16.0),
                        body.height().min(fs + 8.0)));
                if let Some(bg) = st.bg {
                    p.rect_filled(pill, st.radius.unwrap_or(8.0), bg);
                }
                p.text(pill.center(), egui::Align2::CENTER_CENTER,
                       fit_text(p, &text, &sans(fs), pill.width() - 8.0),
                       sans(fs), st.color.unwrap_or(TEXT_SECONDARY));
                return;
            }
            _ => {}
        }
        // Legacy declarative leaf (text, badge, list, chart, terminal,
        // progress, form, dropdown, input, table/kv aliases...).
        let inner = p.with_clip_rect(body);
        self.paint_widget(ui, &inner, body, body.min.y, ext, w);
        if let Some(click) = &w.click_action {
            if !matches!(kind, "button" | "input" | "form" | "dropdown") {
                let resp = ui.interact(
                    body, ui.id().with(("lay-click", ext.id.as_str(), &w.id,
                                        body.min.x as i32, body.min.y as i32)),
                    egui::Sense::click());
                if resp.hovered() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                if resp.clicked() {
                    let label = ext.menu_items.iter()
                        .find(|m| &m.action == click)
                        .map(|m| m.label.clone())
                        .unwrap_or_else(|| click.clone());
                    self.run_action(&ext.id, click, None, &label, true, None);
                }
            }
        }
    }

    /// Generic editable JSON array (`array_editor`): each row is an object
    /// with a `type` selector and per-type fields from the manifest schema,
    /// plus add / remove / reorder. The serialized array goes to
    /// `inputs[ext/widget]`, so a button's `input_map` + `json_inputs` saves
    /// it like any typed field.
    fn paint_array_editor(&mut self, ui: &mut egui::Ui, p: &egui::Painter,
                          body: egui::Rect, ext: &Extension, w: &WidgetDef,
                          st: &BoxStyle) {
        let st_key = format!("{}/{}", ext.id, w.id);
        // Source array: a field of a shared slot (refreshed after a save).
        let source = if w.from_slot.is_empty() { None } else {
            self.slots.get(&format!("{}/{}", ext.id, w.from_slot)).map(|v| {
                if w.value_path.is_empty() { v.clone() }
                else { resolve_path(v, &w.value_path).cloned()
                    .unwrap_or(serde_json::Value::Null) }
            })
        };
        let sig = source.as_ref().map(|v| v.to_string()).unwrap_or_default();
        let stale = self.array_edit.get(&st_key)
            .map(|s| s.source != sig).unwrap_or(true);
        if stale {
            let items: Vec<ArrayItem> = source.as_ref().and_then(|v| v.as_array())
                .map(|arr| arr.iter().filter_map(|it| it.as_object().map(|o| ArrayItem {
                    typ: o.get("type").and_then(|t| t.as_str()).unwrap_or("").to_string(),
                    obj: o.clone(),
                })).collect()).unwrap_or_default();
            let arr: Vec<serde_json::Value> = items.iter()
                .map(|it| serde_json::Value::Object(it.obj.clone())).collect();
            self.array_edit.insert(st_key.clone(), ArrayState { source: sig, items });
            self.inputs.insert(st_key.clone(),
                               serde_json::Value::Array(arr).to_string());
        }
        let mut items = self.array_edit.get(&st_key).map(|s| s.items.clone())
            .unwrap_or_default();
        let types: Vec<serde_json::Value> = w.types.as_array().cloned()
            .unwrap_or_default();
        let type_of = |val: &str| -> Option<serde_json::Value> {
            types.iter().find(|t| t.get("value").and_then(|v| v.as_str()) == Some(val))
                .cloned()
        };
        let fields_of = |val: &str| -> Vec<serde_json::Value> {
            type_of(val).and_then(|t| t.get("fields").cloned())
                .and_then(|f| f.as_array().cloned()).unwrap_or_default()
        };
        let mut changed = false;
        let row_h = sty_val(&w.style, &["row_height", "rowHeight"])
            .and_then(parse_f32_value).unwrap_or(26.0).max(20.0);
        let gap = st.gap.unwrap_or(4.0);
        let head_h = 22.0;
        // "+ Anadir": a new row of the first declared type.
        let add_r = egui::Rect::from_min_size(
            body.min, egui::vec2(84.0, 20.0));
        let add = ui.interact(add_r, ui.id().with(("arr-add", ext.id.as_str(), &w.id)),
                              egui::Sense::click());
        p.rect_filled(add_r, 3.0, if add.hovered() { alpha(ACCENT_CYAN, 30) }
                      else { alpha(TEXT_PRIMARY, 8) });
        p.rect_stroke(add_r, 3.0, egui::Stroke::new(1.0, BORDER_COLOR),
                      egui::StrokeKind::Inside);
        p.text(add_r.center(), egui::Align2::CENTER_CENTER, "+ Anadir",
               sans(10.5), TEXT_PRIMARY);
        if std::env::var("CF_DEBUG_RECTS").is_ok() {
            eprintln!("array_add {} {} {} {} n={}", add_r.min.x, add_r.min.y,
                      add_r.max.x, add_r.max.y, items.len());
        }
        if add.clicked() {
            let first = types.first().and_then(|t| t.get("value"))
                .and_then(|v| v.as_str()).unwrap_or("").to_string();
            let mut obj = serde_json::Map::new();
            obj.insert("type".into(), serde_json::Value::String(first.clone()));
            for f in fields_of(&first) {
                if let (Some(id), Some(def)) = (f.get("id").and_then(|i| i.as_str()),
                                               f.get("default")) {
                    obj.insert(id.to_string(), def.clone());
                }
            }
            items.push(ArrayItem { typ: first, obj });
            changed = true;
        }
        let list = egui::Rect::from_min_max(
            egui::pos2(body.min.x, body.min.y + head_h + gap), body.max);
        // A field of kind `array` (nested steps) makes rows taller.
        let step_h = 20.0f32;
        let array_field_of = |val: &str| -> Option<String> {
            fields_of(val).iter()
                .find(|f| f.get("kind").and_then(|k| k.as_str()) == Some("array"))
                .and_then(|f| f.get("id")).and_then(|i| i.as_str())
                .map(|s| s.to_string())
        };
        let nested_h = |it: &ArrayItem| -> f32 {
            match array_field_of(&it.typ) {
                Some(fid) => {
                    let n = it.obj.get(&fid).and_then(|v| v.as_array())
                        .map(|a| a.len()).unwrap_or(0);
                    n as f32 * (step_h + 2.0) + 20.0
                }
                None => 0.0,
            }
        };
        let total_h: f32 = items.iter()
            .map(|it| row_h + nested_h(it) + gap).sum();
        let max_scroll = (total_h - list.height()).max(0.0);
        let mut scroll = self.arr_scroll.get(&st_key).copied().unwrap_or(0.0);
        if ui.rect_contains_pointer(list) {
            let delta = ui.input(|i| i.smooth_scroll_delta.y);
            if delta != 0.0 { scroll = (scroll - delta).clamp(0.0, max_scroll); }
        }
        scroll = scroll.clamp(0.0, max_scroll);
        self.arr_scroll.insert(st_key.clone(), scroll);
        let clip = p.with_clip_rect(list);
        let btns_w = 64.0;
        let mut remove: Option<usize> = None;
        let mut swap: Option<(usize, usize)> = None;
        let mut ry = list.min.y - scroll;
        for i in 0..items.len() {
            let nh = nested_h(&items[i]);
            let advance = row_h + nh + gap;
            let row = egui::Rect::from_min_size(
                egui::pos2(body.min.x, ry), egui::vec2(body.width(), row_h));
            if row.max.y < list.min.y - 1.0 || row.min.y > list.max.y + 1.0 {
                ry += advance;
                continue;
            }
            let rc = row.intersect(list);
            if rc.height() < 8.0 { ry += advance; continue; }
            clip.rect_filled(row, 3.0,
                if i % 2 == 0 { alpha(TEXT_PRIMARY, 6) }
                else { alpha(TEXT_PRIMARY, 3) });
            // Type selector.
            let type_r = egui::Rect::from_min_size(
                row.min, egui::vec2(92.0, row_h));
            if std::env::var("CF_DEBUG_RECTS").is_ok() {
                eprintln!("array_type {i} {} {} {} {}", type_r.min.x,
                          type_r.min.y, type_r.max.x, type_r.max.y);
            }
            let cur_type = items[i].typ.clone();
            let mut chosen_type: Option<String> = None;
            ui.scope_builder(egui::UiBuilder::new().max_rect(type_r), |ui| {
                ui.style_mut().visuals = egui::Visuals::dark();
                ui.style_mut().spacing.combo_width = type_r.width();
                ui.style_mut().spacing.interact_size.y = row_h;
                egui::ComboBox::from_id_salt(
                        ("arr-type", ext.id.as_str(), &w.id, i))
                    .selected_text(types.iter()
                        .find(|t| t.get("value").and_then(|v| v.as_str())
                                == Some(cur_type.as_str()))
                        .and_then(|t| t.get("label"))
                        .and_then(|l| l.as_str())
                        .unwrap_or(&cur_type).to_string())
                    .show_ui(ui, |ui| {
                        for t in &types {
                            let val = t.get("value").and_then(|v| v.as_str())
                                .unwrap_or("");
                            let label = t.get("label").and_then(|l| l.as_str())
                                .unwrap_or(val);
                            let r = ui.selectable_label(val == cur_type, label);
                            if std::env::var("CF_DEBUG_RECTS").is_ok() {
                                eprintln!("array_opt {i} {val} {} {} {} {}",
                                          r.rect.min.x, r.rect.min.y,
                                          r.rect.max.x, r.rect.max.y);
                            }
                            if r.clicked() {
                                chosen_type = Some(val.to_string());
                            }
                        }
                    });
            });
            if let Some(t) = chosen_type {
                if t != items[i].typ {
                    let mut obj = serde_json::Map::new();
                    obj.insert("type".into(), serde_json::Value::String(t.clone()));
                    for f in fields_of(&t) {
                        if let (Some(id), Some(def)) =
                            (f.get("id").and_then(|i| i.as_str()), f.get("default")) {
                            obj.insert(id.to_string(), def.clone());
                        }
                    }
                    items[i].typ = t;
                    items[i].obj = obj;
                    changed = true;
                }
            }
            // Per-type fields.
            let fields = fields_of(&items[i].typ);
            // `array` fields are drawn as the nested block below the row.
            let shown: Vec<&serde_json::Value> = fields.iter()
                .filter(|f| f.get("kind").and_then(|k| k.as_str()) != Some("array"))
                .collect();
            let fx0 = type_r.max.x + 4.0;
            let fx1 = row.max.x - btns_w - 2.0;
            let nf = shown.len().max(1) as f32;
            let fw = ((fx1 - fx0) / nf - 3.0).max(24.0);
            for (j, f) in shown.iter().enumerate() {
                let fr = egui::Rect::from_min_size(
                    egui::pos2(fx0 + j as f32 * (fw + 3.0), row.min.y + 1.0),
                    egui::vec2(fw, row_h - 2.0));
                let f_id = f.get("id").and_then(|x| x.as_str()).unwrap_or("");
                let kind = f.get("kind").and_then(|x| x.as_str()).unwrap_or("text");
                let placeholder = f.get("placeholder").and_then(|x| x.as_str())
                    .unwrap_or("");
                if std::env::var("CF_DEBUG_RECTS").is_ok() {
                    eprintln!("array_field {i} {f_id} {kind} {} {} {} {}",
                              fr.min.x, fr.min.y, fr.max.x, fr.max.y);
                }
                let cur = items[i].obj.get(f_id).cloned();
                if kind == "select" {
                    let mut opts: Vec<(String, String)> = Vec::new();
                    if let Some(arr) = f.get("options").and_then(|o| o.as_array()) {
                        for o in arr {
                            let v = o.get("value").or_else(|| o.get("id"))
                                .map(scalar_text)
                                .unwrap_or_else(|| scalar_text(o));
                            let l = o.get("label").map(scalar_text)
                                .unwrap_or_else(|| v.clone());
                            opts.push((l, v));
                        }
                    }
                    if let Some(of) = f.get("options_from") {
                        let action = of.get("action").and_then(|a| a.as_str())
                            .unwrap_or("");
                        if !action.is_empty() {
                            self.ensure_value(ext, action, Some(4000));
                            let val = self.value_of(&ext.id, action)
                                .and_then(|s| s.value.clone());
                            if let Some(val) = val {
                                let path = of.get("path").and_then(|x| x.as_str())
                                    .unwrap_or("");
                                let target = if path.is_empty() { val }
                                    else { resolve_path(&val, path).cloned()
                                        .unwrap_or(serde_json::Value::Null) };
                                match target {
                                    serde_json::Value::Object(o) => {
                                        for k in o.keys() {
                                            opts.push((k.clone(), k.clone()));
                                        }
                                    }
                                    serde_json::Value::Array(a) => {
                                        for it in a {
                                            let v = it.get("id").map(scalar_text)
                                                .unwrap_or_else(|| scalar_text(&it));
                                            let l = it.get("name").map(scalar_text)
                                                .unwrap_or_else(|| v.clone());
                                            opts.push((l, v));
                                        }
                                    }
                                    _ => {}
                                }
                            }
                        }
                    }
                    let cur_v = cur.as_ref().map(scalar_text).unwrap_or_default();
                    let cur_l = opts.iter().find(|(_, v)| v == &cur_v)
                        .map(|(l, _)| l.clone()).unwrap_or(cur_v.clone());
                    let mut chosen: Option<String> = None;
                    ui.scope_builder(egui::UiBuilder::new().max_rect(fr), |ui| {
                        ui.style_mut().visuals = egui::Visuals::dark();
                        ui.style_mut().spacing.combo_width = fr.width();
                        ui.style_mut().spacing.interact_size.y = fr.height();
                        egui::ComboBox::from_id_salt(
                                ("arr-sel", ext.id.as_str(), &w.id, i, f_id))
                            .selected_text(cur_l)
                            .show_ui(ui, |ui| {
                                for (l, v) in &opts {
                                    if ui.selectable_label(v == &cur_v, l).clicked() {
                                        chosen = Some(v.clone());
                                    }
                                }
                            });
                    });
                    if let Some(v) = chosen {
                        items[i].obj.insert(f_id.to_string(),
                                            serde_json::Value::String(v));
                        changed = true;
                    }
                } else if kind == "keys" {
                    let keys: Vec<String> = cur.as_ref().and_then(|v| v.as_array())
                        .map(|a| a.iter().map(scalar_text).collect::<Vec<String>>())
                        .unwrap_or_default();
                    let label = if keys.is_empty() {
                        "Elegir teclas\u{2026}".to_string()
                    } else { keys.join("+") };
                    let kr = ui.interact(fr,
                        ui.id().with(("arr-keys", ext.id.as_str(), &w.id, i, f_id)),
                        egui::Sense::click());
                    if kr.hovered() {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                    p.rect_filled(fr, 3.0, BG_PRIMARY);
                    p.rect_stroke(fr, 3.0, egui::Stroke::new(1.0,
                        if kr.hovered() { ACCENT_CYAN } else { BORDER_COLOR }),
                        egui::StrokeKind::Inside);
                    p.text(egui::pos2(fr.min.x + 6.0, fr.center().y),
                           egui::Align2::LEFT_CENTER,
                           fit_text(p, &label, &mono(10.5), fr.width() - 12.0),
                           mono(10.5), TEXT_PRIMARY);
                    if std::env::var("CF_DEBUG_RECTS").is_ok() {
                        eprintln!("array_keys {i} {f_id} {} {} {} {}",
                                  fr.min.x, fr.min.y, fr.max.x, fr.max.y);
                    }
                    if kr.clicked() {
                        self.key_popup = Some(KeyPopup {
                            widget: st_key.clone(), item: i,
                            field: f_id.to_string(), selected: keys.clone(),
                            rect: fr, opened_frame: self.frames,
                        });
                    }
                } else {
                    let mut text = match (kind, &cur) {
                        ("keys", Some(serde_json::Value::Array(a))) =>
                            a.iter().map(scalar_text).collect::<Vec<_>>().join(","),
                        ("json", Some(v)) => v.to_string(),
                        (_, Some(v)) => scalar_text(v),
                        _ => String::new(),
                    };
                    let resp = text_input(ui, fr, &mut text, placeholder, false,
                        &format!("arr-f-{}-{}-{i}-{f_id}", ext.id, w.id));
                    if resp.changed() {
                        let val = match kind {
                            "number" => text.trim().parse::<f64>()
                                .map(|n| serde_json::json!(n))
                                .unwrap_or(serde_json::Value::String(text.clone())),
                            "keys" => serde_json::Value::Array(
                                text.split(',').map(|s| s.trim())
                                    .filter(|s| !s.is_empty())
                                    .map(|s| serde_json::Value::String(s.to_string()))
                                    .collect()),
                            "json" => serde_json::from_str(&text)
                                .unwrap_or(serde_json::Value::String(text.clone())),
                            _ => serde_json::Value::String(text.clone()),
                        };
                        items[i].obj.insert(f_id.to_string(), val);
                        changed = true;
                    }
                }
            }
            // Reorder / delete.
            let acts = [("chevron-up", 0usize), ("chevron-down", 1), ("trash-2", 2)];
            for (j, (icon, act)) in acts.iter().enumerate() {
                let br = egui::Rect::from_min_size(
                    egui::pos2(row.max.x - btns_w + j as f32 * 21.0, row.min.y),
                    egui::vec2(19.0, row_h));
                let brc = br.intersect(list);
                if brc.height() < 8.0 { continue; }
                let r = ui.interact(brc,
                    ui.id().with(("arr-btn", ext.id.as_str(), &w.id, i, *act)),
                    egui::Sense::click());
                if std::env::var("CF_DEBUG_RECTS").is_ok() {
                    eprintln!("array_btn {i} {act} {} {} {} {}",
                              brc.min.x, brc.min.y, brc.max.x, brc.max.y);
                }
                let col = if r.hovered() {
                    if *act == 2 { ACCENT_RED } else { ACCENT_CYAN }
                } else { TEXT_SECONDARY };
                feather::draw(&clip, icon, brc.center(), 10.0, col);
                if r.clicked() {
                    match act {
                        0 if i > 0 => swap = Some((i, i - 1)),
                        1 if i + 1 < items.len() => swap = Some((i, i + 1)),
                        2 => remove = Some(i),
                        _ => {}
                    }
                }
            }
            // Nested steps (`array` field, e.g. MSD `multi`): compact rows
            // under the parent, stored back into the same JSON object.
            if let Some(fid) = array_field_of(&items[i].typ) {
                let mut steps: Vec<serde_json::Map<String, serde_json::Value>> =
                    items[i].obj.get(&fid).and_then(|v| v.as_array())
                        .map(|a| a.iter().filter_map(|s| s.as_object().cloned())
                             .collect())
                        .unwrap_or_default();
                let mut nested_changed = false;
                let mut nremove: Option<usize> = None;
                let mut sy = ry + row_h + 2.0;
                for (si, step) in steps.iter_mut().enumerate() {
                    let styp = step.get("type").and_then(|t| t.as_str())
                        .unwrap_or("").to_string();
                    let sr = egui::Rect::from_min_size(
                        egui::pos2(row.min.x + 18.0, sy),
                        egui::vec2(row.width() - 18.0, step_h));
                    let tr = egui::Rect::from_min_size(sr.min,
                                                      egui::vec2(78.0, step_h));
                    if std::env::var("CF_DEBUG_RECTS").is_ok() {
                        eprintln!("array_ntype {i} {si} {} {} {} {}", tr.min.x,
                                  tr.min.y, tr.max.x, tr.max.y);
                    }
                    let mut chosen_step: Option<String> = None;
                    // A popup down here is painted under the dialog widgets
                    // registered later in the same layer, so a cycle-on-click
                    // selector is used instead of a combo.
                    let tr_resp = ui.interact(tr,
                        ui.id().with(("arr-step-type", ext.id.as_str(), &w.id, i, si)),
                        egui::Sense::click());
                    let tlabel = types.iter()
                        .find(|t| t.get("value").and_then(|v| v.as_str())
                                == Some(styp.as_str()))
                        .and_then(|t| t.get("label"))
                        .and_then(|l| l.as_str())
                        .unwrap_or(&styp).to_string();
                    p.rect_filled(tr, 3.0, if tr_resp.hovered() {
                        alpha(ACCENT_CYAN, 26)
                    } else { BG_PRIMARY });
                    p.rect_stroke(tr, 3.0, egui::Stroke::new(1.0,
                        if tr_resp.hovered() { ACCENT_CYAN } else { BORDER_COLOR }),
                        egui::StrokeKind::Inside);
                    p.text(egui::pos2(tr.min.x + 5.0, tr.center().y),
                           egui::Align2::LEFT_CENTER,
                           fit_text(p, &tlabel, &mono(9.5), tr.width() - 20.0),
                           mono(9.5), TEXT_PRIMARY);
                    feather::draw(&clip, "chevron-down",
                                  egui::pos2(tr.max.x - 8.0, tr.center().y),
                                  9.0, TEXT_SECONDARY);
                    if tr_resp.clicked() {
                        // The layout is painted twice in a frame when sizes
                        // settle: cycle only on the first pass.
                        let gkey = format!("{}/ncycle/{i}/{si}", ext.id);
                        let fr = self.frames.to_string();
                        if self.inputs.get(&gkey) != Some(&fr) {
                            self.inputs.insert(gkey, fr);
                            let names: Vec<String> = types.iter()
                                .filter_map(|t| t.get("value").and_then(|v| v.as_str())
                                    .map(|s| s.to_string()))
                                .collect();
                            if !names.is_empty() {
                                let cur = names.iter().position(|x| x == &styp)
                                    .unwrap_or(0);
                                if std::env::var("CF_DEBUG_TEXT").is_ok() {
                                    eprintln!("ncycle {i} {si} frame {} {styp} -> {}",
                                              self.frames, names[(cur + 1) % names.len()]);
                                }
                                chosen_step = Some(names[(cur + 1) % names.len()].clone());
                            }
                        }
                    }
                    if let Some(t) = chosen_step {
                        let mut obj = serde_json::Map::new();
                        obj.insert("type".into(), serde_json::Value::String(t.clone()));
                        for f in fields_of(&t) {
                            if let (Some(id), Some(def)) =
                                (f.get("id").and_then(|x| x.as_str()), f.get("default")) {
                                obj.insert(id.to_string(), def.clone());
                            }
                        }
                        *step = obj;
                        nested_changed = true;
                    }
                    let sfields = fields_of(&styp);
                    let fx0 = tr.max.x + 3.0;
                    let fx1 = sr.max.x - 21.0;
                    let nf = sfields.iter()
                        .filter(|f| f.get("kind").and_then(|k| k.as_str()) != Some("array"))
                        .count().max(1) as f32;
                    let fw = ((fx1 - fx0) / nf - 3.0).max(20.0);
                    let mut fj = 0usize;
                    for f in &sfields {
                        let kind = f.get("kind").and_then(|k| k.as_str())
                            .unwrap_or("text");
                        if kind == "array" { continue; }
                        let f_id = f.get("id").and_then(|x| x.as_str()).unwrap_or("");
                        let fr = egui::Rect::from_min_size(
                            egui::pos2(fx0 + fj as f32 * (fw + 3.0), sy + 1.0),
                            egui::vec2(fw, step_h - 2.0));
                        fj += 1;
                        if std::env::var("CF_DEBUG_RECTS").is_ok() {
                            eprintln!("array_nested {i} {si} {f_id} {} {} {} {}",
                                      fr.min.x, fr.min.y, fr.max.x, fr.max.y);
                        }
                        let cur = step.get(f_id).cloned();
                        let mut text = match (kind, &cur) {
                            ("keys", Some(serde_json::Value::Array(a))) =>
                                a.iter().map(scalar_text).collect::<Vec<_>>().join(","),
                            ("json", Some(v)) => v.to_string(),
                            (_, Some(v)) => scalar_text(v),
                            _ => String::new(),
                        };
                        let resp = text_input(ui, fr, &mut text,
                            f.get("placeholder").and_then(|x| x.as_str()).unwrap_or(""),
                            false,
                            &format!("arr-nf-{}-{}-{si}-{f_id}", ext.id, w.id));
                        if resp.changed() {
                            let val = match kind {
                                "number" => text.trim().parse::<f64>()
                                    .map(|n| serde_json::json!(n))
                                    .unwrap_or(serde_json::Value::String(text.clone())),
                                "keys" => serde_json::Value::Array(
                                    text.split(',').map(|s| s.trim())
                                        .filter(|s| !s.is_empty())
                                        .map(|s| serde_json::Value::String(s.to_string()))
                                        .collect()),
                                "json" => serde_json::from_str(&text)
                                    .unwrap_or(serde_json::Value::String(text.clone())),
                                _ => serde_json::Value::String(text.clone()),
                            };
                            step.insert(f_id.to_string(), val);
                            nested_changed = true;
                        }
                    }
                    let dr = egui::Rect::from_min_size(
                        egui::pos2(sr.max.x - 19.0, sy), egui::vec2(19.0, step_h));
                    let dresp = ui.interact(dr,
                        ui.id().with(("arr-step-del", ext.id.as_str(), &w.id, i, si)),
                        egui::Sense::click());
                    if std::env::var("CF_DEBUG_RECTS").is_ok() {
                        eprintln!("array_nested_btn {i} {si} 2 {} {} {} {}",
                                  dr.min.x, dr.min.y, dr.max.x, dr.max.y);
                    }
                    feather::draw(&clip, "trash-2", dr.center(), 9.0,
                        if dresp.hovered() { ACCENT_RED } else { TEXT_SECONDARY });
                    if dresp.clicked() { nremove = Some(si); }
                    sy += step_h + 2.0;
                }
                if let Some(si) = nremove {
                    if si < steps.len() { steps.remove(si); nested_changed = true; }
                }
                let ar = egui::Rect::from_min_size(
                    egui::pos2(row.min.x + 18.0, sy), egui::vec2(64.0, 18.0));
                let aresp = ui.interact(ar,
                    ui.id().with(("arr-step-add", ext.id.as_str(), &w.id, i)),
                    egui::Sense::click());
                p.rect_filled(ar, 3.0, if aresp.hovered() { alpha(ACCENT_CYAN, 30) }
                              else { alpha(TEXT_PRIMARY, 8) });
                p.text(ar.center(), egui::Align2::CENTER_CENTER, "+ paso",
                       sans(9.5), TEXT_PRIMARY);
                if std::env::var("CF_DEBUG_RECTS").is_ok() {
                    eprintln!("array_nested_add {i} {} {} {} {}", ar.min.x,
                              ar.min.y, ar.max.x, ar.max.y);
                }
                if aresp.clicked() {
                    let first = types.first().and_then(|t| t.get("value"))
                        .and_then(|v| v.as_str()).unwrap_or("").to_string();
                    let mut obj = serde_json::Map::new();
                    obj.insert("type".into(), serde_json::Value::String(first.clone()));
                    for f in fields_of(&first) {
                        if let (Some(id), Some(def)) =
                            (f.get("id").and_then(|x| x.as_str()), f.get("default")) {
                            obj.insert(id.to_string(), def.clone());
                        }
                    }
                    steps.push(obj);
                    nested_changed = true;
                }
                if nested_changed {
                    let arr: Vec<serde_json::Value> = steps.into_iter()
                        .map(serde_json::Value::Object).collect();
                    items[i].obj.insert(fid, serde_json::Value::Array(arr));
                    changed = true;
                }
            }
            ry += advance;
        }
        // Multi-select popup for a `keys` field (`choices_from`).
        if self.key_popup.as_ref().map(|k| k.widget == st_key).unwrap_or(false) {
            let mut pop = self.key_popup.take().unwrap();
            let fdef = items.get(pop.item)
                .and_then(|it| type_of(&it.typ))
                .and_then(|t| t.get("fields").cloned())
                .and_then(|f| f.as_array().cloned())
                .and_then(|a| a.iter().find(|f| {
                    f.get("id").and_then(|x| x.as_str()) == Some(pop.field.as_str())
                }).cloned())
                .unwrap_or(serde_json::Value::Null);
            let mut groups: Vec<(String, Vec<(String, String)>)> = Vec::new();
            if let Some(cf) = fdef.get("choices_from") {
                let action = cf.get("action").and_then(|a| a.as_str()).unwrap_or("");
                if !action.is_empty() {
                    self.ensure_value(ext, action, Some(60000));
                    if let Some(val) = self.value_of(&ext.id, action)
                        .and_then(|s| s.value.clone()) {
                        let path = cf.get("path").and_then(|x| x.as_str()).unwrap_or("");
                        let target = if path.is_empty() { val }
                            else { resolve_path(&val, path).cloned()
                                .unwrap_or(serde_json::Value::Null) };
                        for g in target.as_array().cloned().unwrap_or_default() {
                            let glabel = g.get("label").map(scalar_text).unwrap_or_default();
                            let gitems: Vec<(String, String)> = g.get("items")
                                .and_then(|x| x.as_array())
                                .map(|a| a.iter().filter_map(|it| {
                                    let id = it.get("id").and_then(|x| x.as_str())?;
                                    Some((it.get("label").map(scalar_text)
                                            .unwrap_or_else(|| id.to_string()),
                                          id.to_string()))
                                }).collect()).unwrap_or_default();
                            groups.push((glabel, gitems));
                        }
                    }
                }
            }
            let mut apply: Option<Vec<String>> = None;
            let mut cancelled = false;
            let area = egui::Area::new(
                    egui::Id::new(("arr-keys-pop", ext.id.as_str(), &w.id)))
                .order(egui::Order::Foreground)
                .fixed_pos(pop.rect.left_bottom() + egui::vec2(0.0, 2.0))
                .show(ui.ctx(), |ui| {
                    egui::Frame::popup(ui.style()).show(ui, |ui| {
                        ui.set_min_width(pop.rect.width().max(220.0));
                        ui.set_max_width(320.0);
                        egui::ScrollArea::vertical().max_height(300.0).show(ui, |ui| {
                            for (glabel, gitems) in &groups {
                                if !glabel.is_empty() {
                                    ui.label(egui::RichText::new(glabel).size(10.0)
                                             .color(TEXT_SECONDARY));
                                }
                                for (label, id) in gitems {
                                    let mut on = pop.selected.contains(id);
                                    let r = ui.checkbox(&mut on, label);
                                    if std::env::var("CF_DEBUG_RECTS").is_ok() {
                                        eprintln!("key_opt {id} {} {} {} {}",
                                                  r.rect.min.x, r.rect.min.y,
                                                  r.rect.max.x, r.rect.max.y);
                                    }
                                    if r.changed() {
                                        if on { pop.selected.push(id.clone()); }
                                        else { pop.selected.retain(|x| x != id); }
                                    }
                                }
                            }
                        });
                        ui.horizontal(|ui| {
                            let acc = ui.button("Aceptar");
                            if std::env::var("CF_DEBUG_RECTS").is_ok() {
                                eprintln!("key_accept {} {} {} {}", acc.rect.min.x,
                                          acc.rect.min.y, acc.rect.max.x,
                                          acc.rect.max.y);
                            }
                            if acc.clicked() {
                                apply = Some(pop.selected.clone());
                            }
                            if ui.button("Cancelar").clicked() { cancelled = true; }
                        });
                    });
                });
            let pointer = ui.ctx().pointer_latest_pos()
                .unwrap_or(egui::Pos2::ZERO);
            let clicked_elsewhere = ui.input(|i| i.pointer.any_click())
                && self.frames > pop.opened_frame + 1
                && !area.response.rect.contains(pointer);
            if let Some(sel) = apply {
                if let Some(it) = items.get_mut(pop.item) {
                    it.obj.insert(pop.field.clone(),
                        serde_json::Value::Array(sel.into_iter()
                            .map(serde_json::Value::String).collect()));
                    changed = true;
                }
            } else if !cancelled && !clicked_elsewhere {
                self.key_popup = Some(pop);
            }
        }
        if let Some((a, b)) = swap { items.swap(a, b); changed = true; }
        if let Some(i) = remove {
            if i < items.len() { items.remove(i); changed = true; }
        }
        if changed {
            let arr: Vec<serde_json::Value> = items.iter()
                .map(|it| serde_json::Value::Object(it.obj.clone())).collect();
            self.inputs.insert(st_key.clone(),
                               serde_json::Value::Array(arr).to_string());
            if let Some(s) = self.array_edit.get_mut(&st_key) { s.items = items; }
        }
    }

    /// Keep a field input in sync with a shared slot: when the slot value
    /// changes, the field is refilled from `value_path` (user edits persist
    /// while the slot stays the same). Returns the input key when the widget
    /// declares `from_slot`.
    fn slot_field_text(&mut self, ext: &Extension,
                       w: &WidgetDef) -> Option<String> {
        if w.from_slot.is_empty() { return None; }
        let key = format!("{}/{}", ext.id, w.id);
        let slot = self.slots.get(&format!("{}/{}", ext.id, w.from_slot)).cloned();
        let sig = slot.as_ref().map(|v| v.to_string()).unwrap_or_default();
        let sig_key = format!("{key}\u{1}sig");
        if std::env::var("CF_DEBUG_TEXT").is_ok() {
            eprintln!("slot_field {} from={} has_slot={} sig_changed={}",
                      w.id, w.from_slot, slot.is_some(),
                      self.inputs.get(&sig_key) != Some(&sig));
        }
        if self.inputs.get(&sig_key) != Some(&sig) {
            if let Some(v) = &slot {
                let target = if w.value_path.is_empty() { v }
                    else { resolve_path(v, &w.value_path).unwrap_or(v) };
                // The path is already resolved: format only.
                let mut cw = w.clone();
                cw.value_path = String::new();
                if let Some(t) = leaf_value_text(&cw, target) {
                    self.inputs.insert(key.clone(), t);
                }
            }
            self.inputs.insert(sig_key, sig);
        }
        Some(key)
    }

    /// Generic `tiles` / `cards` widget: data-bound grid of small cards.
    /// Reads an array value, an object field named by `data_key`
    /// (e.g. SpotZero `home` -> `radios`), or the first array field.
    /// Generic data-bound track/media rows from a shared result slot.
    /// Row click plays the track queue through the native audio worker
    /// using the widget's `play_action`.
    fn paint_media_list(&mut self, ui: &mut egui::Ui, p: &egui::Painter,
                        body: egui::Rect, ext: &Extension, w: &WidgetDef,
                        st: &BoxStyle) {
        let slot = if w.slot.is_empty() { "tracks" } else { &w.slot };
        let skey = format!("{}/{}", ext.id, slot);
        let val = self.slots.get(&skey).cloned();
        let tracks: Vec<serde_json::Value> = match &val {
            Some(serde_json::Value::Array(a)) => a.clone(),
            Some(serde_json::Value::Object(o)) => o.get("tracks")
                .and_then(|t| t.as_array()).cloned().unwrap_or_default(),
            _ => Vec::new(),
        };
        if tracks.is_empty() {
            let txt = if val.is_some() { "No results" }
                      else { "Search or choose a radio / playlist" };
            p.text(egui::pos2(body.min.x, body.min.y + 4.0),
                   egui::Align2::LEFT_TOP, txt, sans(11.0), TEXT_SECONDARY);
            return;
        }
        if std::env::var("CF_DEBUG_RECTS").is_ok() {
            let first = tracks.first().map(|x| {
                ["title", "name", "label"].iter().find_map(|k| x.get(*k))
                    .map(scalar_text).unwrap_or_default()
            }).unwrap_or_default();
            eprintln!("media {} {} tracks={} first={first}", ext.id, w.id,
                      tracks.len());
        }
        let row_h = 44.0f32;
        let total_h = tracks.len() as f32 * row_h;
        let max_scroll = (total_h - body.height()).max(0.0);
        if ui.rect_contains_pointer(body) {
            let delta = ui.input(|i| i.smooth_scroll_delta.y);
            if delta != 0.0 {
                self.media_scroll = (self.media_scroll - delta).clamp(0.0, max_scroll);
            }
        }
        self.media_scroll = self.media_scroll.clamp(0.0, max_scroll);
        let scroll = self.media_scroll;
        let clip = p.with_clip_rect(body);
        let ast = self.audio.state();
        let mut play_idx: Option<usize> = None;
        let mut row_act_idx: Option<usize> = None;
        for (i, t) in tracks.iter().enumerate().take(300) {
            let y = body.min.y + i as f32 * row_h - scroll;
            if y + row_h < body.min.y - 1.0 || y > body.max.y + 1.0 { continue; }
            let r = egui::Rect::from_min_size(
                egui::pos2(body.min.x, y),
                egui::vec2(body.width(), row_h - 4.0));
            let resp = ui.interact(
                r, ui.id().with(("media-row", ext.id.as_str(), &w.id, i)),
                egui::Sense::click());
            if resp.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            let title = t.get("title").and_then(|x| x.as_str())
                .or_else(|| t.get("name").and_then(|x| x.as_str()))
                .unwrap_or("Unknown title").to_string();
            let artist = t.get("artist").and_then(|x| x.as_str()).unwrap_or("").to_string();
            let dur = t.get("duration").and_then(scalar_f32).unwrap_or(0.0);
            let playing = !ast.title.is_empty()
                && (ast.title == title
                    || ast.title.ends_with(&title) || title.ends_with(&ast.title))
                && (ast.artist == artist || ast.artist.is_empty()
                    || artist.is_empty());
            let bg = if playing { alpha(ACCENT_CYAN, 18) }
                     else if resp.hovered() { alpha(TEXT_PRIMARY, 12) }
                     else { egui::Color32::TRANSPARENT };
            if bg.a() > 0 { clip.rect_filled(r, 6.0, bg); }
            clip.rect_stroke(r, 6.0, egui::Stroke::new(1.0_f32,
                if playing { ACCENT_CYAN } else { BORDER_COLOR }),
                egui::StrokeKind::Inside);
            let art = egui::Rect::from_min_size(
                egui::pos2(r.min.x + 6.0, r.center().y - 17.0),
                egui::vec2(34.0, 34.0));
            clip.rect_filled(art, 4.0, BG_TERTIARY);
            let cover = t.get("cover").and_then(|x| x.as_str()).unwrap_or("");
            let mut drew_cover = false;
            if cover.starts_with('/') {
                if let Some(tex) = self.host_image(cover) {
                    clip.image(tex.id(), art,
                        egui::Rect::from_min_max(egui::pos2(0.0, 0.0),
                                                 egui::pos2(1.0, 1.0)),
                        egui::Color32::WHITE);
                    drew_cover = true;
                }
            }
            if !drew_cover {
                feather::draw(&clip, "music", art.center(), 16.0,
                              alpha(TEXT_MUTED, 150));
            }
            // Optional secondary row action (e.g. download), hidden when
            // its hide-field is truthy on the track (e.g. already downloaded).
            let show_row_act = !w.row_action.is_empty()
                && (w.row_action_hide_field.is_empty()
                    || !t.get(&w.row_action_hide_field)
                        .map(json_truthy).unwrap_or(false));
            let tx = art.max.x + 8.0;
            let reserve = if show_row_act { 54.0 } else { 30.0 };
            let tw = (r.max.x - reserve - tx).max(20.0);
            clip.text(egui::pos2(tx, r.min.y + 5.0), egui::Align2::LEFT_TOP,
                      fit_text(&clip, &title, &sans(12.0), tw),
                      sans(12.0), if playing { ACCENT_CYAN } else { TEXT_PRIMARY });
            let mut artist_txt = artist.clone();
            if dur > 0.0 {
                if !artist_txt.is_empty() { artist_txt.push_str(" \u{00b7} "); }
                artist_txt.push_str(&fmt_audio_time(dur));
            }
            clip.text(egui::pos2(tx, r.min.y + 21.0), egui::Align2::LEFT_TOP,
                      fit_text(&clip, &artist_txt, &sans(11.0), tw),
                      sans(11.0), TEXT_MUTED);
            let icon_col = if resp.hovered() || playing { ACCENT_CYAN }
                           else { alpha(TEXT_SECONDARY, 180) };
            feather::draw(&clip, if playing { "pause" } else { "play" },
                          egui::pos2(r.max.x - 16.0, r.center().y),
                          14.0, icon_col);
            if show_row_act {
                let br = egui::Rect::from_center_size(
                    egui::pos2(r.max.x - 40.0, r.center().y),
                    egui::vec2(22.0, 22.0));
                let ar = ui.interact(br,
                    ui.id().with(("media-row-act", ext.id.as_str(), &w.id, i)),
                    egui::Sense::click());
                if ar.hovered() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                let aicon = if w.row_action_icon.is_empty() {
                    "download"
                } else { &w.row_action_icon };
                feather::draw(&clip, aicon, br.center(), 13.0,
                    if ar.hovered() { ACCENT_CYAN }
                    else { alpha(TEXT_SECONDARY, 180) });
                if ar.clicked() {
                    row_act_idx = Some(i);
                }
            }
            if resp.clicked() {
                play_idx = Some(i);
            }
        }
        if let Some(i) = row_act_idx {
            if let Some(t) = tracks.get(i).cloned() {
                self.run_action(&ext.id, &w.row_action, Some(t),
                                &w.row_action, false, None);
            }
        }
        if let Some(i) = play_idx {
            let action = w.play_action.clone();
            self.media_scroll = 0.0;
            self.audio.play_queue(&ext.id, &action, tracks, i);
        }
        if max_scroll > 0.0 {
            let bar = egui::Rect::from_min_size(
                egui::pos2(body.max.x - 3.0, body.min.y + 2.0),
                egui::vec2(3.0, body.height() - 4.0));
            clip.rect_filled(bar, 2.0, BG_TERTIARY);
            let frac = (body.height() / total_h).clamp(0.1, 1.0);
            let th = bar.height() * frac;
            let ty = bar.min.y + (bar.height() - th)
                * (scroll / max_scroll).clamp(0.0, 1.0);
            clip.rect_filled(egui::Rect::from_min_size(
                egui::pos2(bar.min.x, ty), egui::vec2(3.0, th)),
                2.0, alpha(ACCENT_CYAN, 160));
        }
        let _ = st;
    }

    /// Generic `tiles` / `cards` widget: data-bound grid of cards/rows.
    /// Style keys (all optional): `columns`, `tile_min_width`, `gap`,
    /// `tile_height`, `item_layout` ("card"|"row"), `tile_bg`,
    /// `tile_border`, `tile_radius`, `tile_padding`, `tile_gap`,
    /// `tile_align`, `cover_height`, `cover_bg`, `cover_radius`,
    /// `tile_icon`, `tile_icon_size`, `tile_icon_color`,
    /// `title_field`, `title_template`, `tile_title_size`,
    /// `tile_title_color`, `tile_title_align`, `subtitle_field`,
    /// `subtitle_template`, `tile_sub_size`, `tile_sub_color`,
    /// `image_field`; widget fields `item_action`, `item_field`,
    /// `delete_action`, `delete_field` wire clicks to POST actions.
    fn paint_tiles(&mut self, ui: &mut egui::Ui, p: &egui::Painter,
                   ext_id: &str, inner: egui::Rect, y: f32,
                   widget: &WidgetDef, value: Option<&serde_json::Value>,
                   error: Option<&str>, loading: bool) -> f32 {
        // A shared slot can be the data source (e.g. a detail view): the
        // action value wins, otherwise the slot (with `value_path`).
        let slot_val: Option<serde_json::Value> = if widget.from_slot.is_empty() {
            None
        } else {
            self.slots.get(&format!("{ext_id}/{}", widget.from_slot)).cloned()
                .map(|v| if widget.value_path.is_empty() { v }
                     else { resolve_path(&v, &widget.value_path).cloned()
                         .unwrap_or(serde_json::Value::Null) })
        };
        let value = value.or(slot_val.as_ref());
        if value.is_none() {
            if !widget.from_slot.is_empty() {
                let txt = sty_val(&widget.style,
                        &["empty_slot_text", "emptySlotText"])
                    .and_then(|x| x.as_str())
                    .unwrap_or("(sin vista previa)");
                p.text(egui::pos2(inner.min.x, y), egui::Align2::LEFT_TOP,
                       txt, sans(11.0), TEXT_SECONDARY);
                return y + 18.0;
            }
            return self.paint_value_placeholder(p, inner, y, loading, error);
        }
        let val = value.unwrap();
        let mut arr = data_array(val, &widget.data_key, &widget.style)
            .unwrap_or_default();
        let filter_key = if widget.filter_input.is_empty() { String::new() }
            else { format!("{}/{}", ext_id, widget.filter_input) };
        let filter_val = if filter_key.is_empty() { String::new() }
            else { self.inputs.get(&filter_key).cloned().unwrap_or_default() };
        arr = filter_data_rows(arr, &filter_val);
        let filter_val = filter_val.trim().to_lowercase();
        // `sort_by_input` (header state, `-` = descending) wins once
        // clicked; `sort_by` is the web's initial sort until then.
        let sort_spec: Option<String> =
            sty_val(&widget.style, &["sort_by_input", "sortByInput"])
                .and_then(|x| x.as_str())
                .and_then(|inp| self.inputs
                    .get(&format!("{ext_id}/state/{inp}")).cloned())
                .filter(|s| !s.is_empty() && s != "0")
                .or_else(|| sty_val(&widget.style, &["sort_by", "sortBy"])
                    .and_then(|x| x.as_str()).map(|s| s.to_string()));
        if let Some(spec) = sort_spec {
            sort_data_rows(&mut arr, &spec);
        }
        if arr.is_empty() {
            if sty_val(&widget.style, &["hide_empty", "hideEmpty"])
                .and_then(|x| x.as_bool()).unwrap_or(false) {
                return y;
            }
            let empty_text = if value.is_some() && error.is_none() {
                if !filter_val.is_empty() { "No match" }
                else {
                    sty_val(&widget.style, &["empty_text", "emptyText"])
                        .and_then(|x| x.as_str()).unwrap_or("(no items yet)")
                }
            } else { "(no data)" };
            if empty_text.is_empty() {
                return y;
            }
            let rect = egui::Rect::from_min_max(
                egui::pos2(inner.min.x, y), inner.max);
            self.paint_empty_text(ui, p, rect, empty_text, &widget.style);
            return y + 20.0;
        }
        let st = BoxStyle::parse(&widget.style);
        let item_image = sty_val(&widget.style, &["item_image", "itemImage"])
            .and_then(|x| x.as_bool()).unwrap_or(false);
        let hide_tile_text = sty_val(&widget.style,
                &["hide_tile_text", "hideTileText"])
            .and_then(|x| x.as_bool()).unwrap_or(false);
        let gap = st.gap.unwrap_or(6.0);
        // `columns_from`: column count from a typed field/state input, so a
        // per-row setting can be changed from the UI.
        let cols_from = sty_val(&widget.style, &["columns_from", "columnsFrom"])
            .and_then(|x| x.as_str())
            .and_then(|inp| self.inputs.get(&format!("{ext_id}/{inp}"))
                .or_else(|| self.inputs.get(&format!("{ext_id}/state/{inp}")))
                .and_then(|s| s.trim().parse::<usize>().ok()))
            .filter(|c| *c > 0);
        let cols = if let Some(c) = cols_from {
            c.clamp(1, 8)
        } else if let Some(c) = st.columns {
            c.clamp(1, 8)
        } else if let Some(minw) = sty_val(&widget.style,
                &["tile_min_width", "tileMinWidth", "min_tile_width", "minTileWidth"])
            .and_then(parse_f32_value) {
            (((inner.width() + gap) / (minw.max(20.0) + gap)).floor() as usize)
                .clamp(1, 8)
        } else { 2 };
        let row_mode = sty_val(&widget.style, &["item_layout", "itemLayout", "layout"])
            .and_then(|x| x.as_str())
            .map(|s| s.eq_ignore_ascii_case("row")).unwrap_or(false);
        let row_inline = row_mode && sty_val(&widget.style, &["row_inline", "rowInline"])
            .and_then(|x| x.as_bool()).unwrap_or(false);
        let cover_h = if row_mode { 0.0 } else {
            sty_val(&widget.style, &["cover_height", "coverHeight"])
                .and_then(parse_f32_value)
                .unwrap_or(if sty_val(&widget.style, &["cover_box", "coverBox"])
                    .and_then(|x| x.as_bool()) == Some(false) { 0.0 } else { 80.0 })
        };
        let pad = sty_val(&widget.style, &["tile_padding", "item_padding"])
            .and_then(parse_padding)
            .unwrap_or(if row_mode { [5.0, 8.0, 5.0, 8.0] }
                       else { [8.0, 8.0, 8.0, 8.0] });
        let tile_h = st.tile_height.unwrap_or_else(|| if row_inline {
            32.0
        } else if row_mode {
            44.0
        } else if cover_h > 0.0 {
            cover_h + pad[0] + pad[2] + 38.0
        } else {
            pad[0] + pad[2] + 62.0
        }).max(14.0);
        let tile_gap = sty_val(&widget.style, &["tile_gap", "tileGap", "item_gap"])
            .and_then(parse_f32_value).unwrap_or(6.0);
        let tile_bg = sty_val(&widget.style, &["tile_bg", "item_bg"])
            .and_then(|x| x.as_str()).and_then(parse_css_color_loose)
            .unwrap_or(if row_mode { egui::Color32::TRANSPARENT }
                       else { egui::Color32::from_rgba_unmultiplied(255, 255, 255, 5) });
        let tile_border = sty_val(&widget.style, &["tile_border", "item_border"])
            .and_then(|x| x.as_str()).and_then(parse_css_color_loose)
            .unwrap_or(if row_mode { egui::Color32::TRANSPARENT } else { BORDER_COLOR });
        let radius = sty_val(&widget.style, &["tile_radius", "item_radius"])
            .and_then(parse_f32_value).unwrap_or(if row_mode { 4.0 } else { 8.0 });
        let align_center = sty_val(&widget.style, &["tile_align", "tileAlign"])
            .and_then(|x| x.as_str()).map(|s| s.eq_ignore_ascii_case("center"))
            .unwrap_or(false);
        let icon_name = sty_val(&widget.style, &["tile_icon", "tileIcon"])
            .and_then(|x| x.as_str()).unwrap_or("music");
        let icon_size = sty_val(&widget.style, &["tile_icon_size", "tileIconSize"])
            .and_then(parse_f32_value)
            .unwrap_or(if row_mode { 14.0 } else if cover_h > 0.0 { 28.0 } else { 20.0 });
        let icon_color = sty_val(&widget.style, &["tile_icon_color", "tileIconColor"])
            .and_then(|x| x.as_str()).and_then(parse_css_color)
            .unwrap_or(if row_mode { alpha(TEXT_MUTED, 153) } else { alpha(TEXT_MUTED, 180) });
        let title_size = sty_val(&widget.style, &["tile_title_size", "tileTitleSize"])
            .and_then(parse_f32_value).unwrap_or(if row_mode { 12.0 } else { 12.0 });
        let title_color = sty_val(&widget.style, &["tile_title_color", "tileTitleColor"])
            .and_then(|x| x.as_str()).and_then(parse_css_color)
            .unwrap_or(TEXT_PRIMARY);
        let title_align = sty_val(&widget.style, &["tile_title_align", "tileTitleAlign"])
            .and_then(|x| x.as_str()).map(|s| s.to_ascii_lowercase())
            .unwrap_or_else(|| if align_center { "center".into() } else { "left".into() });
        let sub_size = sty_val(&widget.style, &["tile_sub_size", "tileSubSize"])
            .and_then(parse_f32_value).unwrap_or(if row_mode { 9.0 } else { 11.0 });
        let sub_color = sty_val(&widget.style, &["tile_sub_color", "tileSubColor"])
            .and_then(|x| x.as_str()).and_then(parse_css_color)
            .unwrap_or(if row_mode { alpha(TEXT_SECONDARY, 200) } else { TEXT_MUTED });
        let cover_bg = sty_val(&widget.style, &["cover_bg", "coverBg"])
            .and_then(|x| x.as_str()).and_then(parse_css_color_loose)
            .unwrap_or(egui::Color32::from_rgba_unmultiplied(255, 255, 255, 10));
        let cover_radius = sty_val(&widget.style, &["cover_radius", "coverRadius"])
            .and_then(parse_f32_value).unwrap_or(6.0);
        let cw = ((inner.width() - gap * (cols as f32 - 1.0)) / cols as f32).max(0.0);
        let max_rows = (((inner.max.y - y + gap) / (tile_h + tile_gap)).floor() as usize).max(1);
        let rows = st.rows.unwrap_or_else(|| (arr.len() + cols - 1) / cols).max(1);
        let rows_show = rows.min(max_rows);
        let clip = p.with_clip_rect(inner);
        let title_field = sty_val(&widget.style, &["title_field", "titleField"])
            .and_then(|x| x.as_str()).unwrap_or("");
        let subtitle_field = sty_val(&widget.style, &["subtitle_field", "subtitleField"])
            .and_then(|x| x.as_str()).unwrap_or("");
        let title_tmpl = sty_val(&widget.style, &["title_template", "titleTemplate"])
            .and_then(|x| x.as_str());
        let subtitle_tmpl = sty_val(&widget.style, &["subtitle_template", "subtitleTemplate"])
            .and_then(|x| x.as_str());
        let image_field = sty_val(&widget.style, &["image_field", "imageField"])
            .and_then(|x| x.as_str()).unwrap_or("");
        if std::env::var("CF_DEBUG_RECTS").is_ok() {
            let first = arr.first().map(|it| {
                if !title_field.is_empty() {
                    resolve_path(it, title_field).map(scalar_text).unwrap_or_default()
                } else {
                    ["name", "title", "label"].iter()
                        .find_map(|k| it.get(*k)).map(scalar_text)
                        .unwrap_or_default()
                }
            }).unwrap_or_default();
            eprintln!("tiles_first {ext_id} {} {} {first}", widget.id, arr.len());
        }
        // `group_by`: one aggregate row per distinct field value, carrying
        // `_group_count`, `_group_key`, `_group_aggregate` and `_sum_<f>`
        // (from `group_sum`); clicking it expands its items as child rows.
        let display: Vec<serde_json::Value> = match sty_val(&widget.style,
                &["group_by", "groupBy"]).and_then(|x| x.as_str()) {
            Some(gf) => {
                let sums: Vec<String> = sty_val(&widget.style,
                        &["group_sum", "groupSum"])
                    .and_then(|x| x.as_array())
                    .map(|a| a.iter().filter_map(|x| x.as_str()
                        .map(|s| s.to_string())).collect())
                    .unwrap_or_default();
                let mut order: Vec<String> = Vec::new();
                let mut groups: HashMap<String, Vec<serde_json::Value>> =
                    HashMap::new();
                for it in &arr {
                    let k = resolve_path(it, gf).map(scalar_text)
                        .unwrap_or_default();
                    if !groups.contains_key(&k) { order.push(k.clone()); }
                    groups.entry(k).or_default().push(it.clone());
                }
                let mut out: Vec<serde_json::Value> = Vec::new();
                for k in order {
                    let items = groups.remove(&k).unwrap_or_default();
                    let mut base = items.first().cloned()
                        .unwrap_or(serde_json::Value::Null);
                    if let Some(o) = base.as_object_mut() {
                        o.insert("_group_key".into(), serde_json::json!(k));
                        o.insert("_group_count".into(),
                                 serde_json::json!(items.len()));
                        o.insert("_group_aggregate".into(), serde_json::json!(true));
                        o.insert("_group_items".into(),
                                 serde_json::Value::Array(items.clone()));
                        for f in &sums {
                            let total: f64 = items.iter().map(|it| {
                                resolve_path(it, f).and_then(scalar_f32)
                                    .unwrap_or(0.0) as f64
                            }).sum();
                            o.insert(format!("_sum_{f}"),
                                     serde_json::json!((total * 10.0).round() / 10.0));
                        }
                    }
                    out.push(base);
                    let gk = format!("{ext_id}/grp/{k}");
                    let open = self.inputs.get(&gk).map(|s| s == "1")
                        .unwrap_or(false);
                    if open {
                        if std::env::var("CF_DEBUG_RECTS").is_ok() {
                            eprintln!("group open {k} items={}", items.len());
                        }
                        for it in items {
                            let mut child = it;
                            if let Some(o) = child.as_object_mut() {
                                o.insert("_group_child".into(),
                                         serde_json::json!(true));
                                o.insert("_group_open_key".into(),
                                         serde_json::json!(gk.clone()));
                                // Same template fields as the aggregate so one
                                // subtitle works for both levels.
                                o.insert("_group_count".into(),
                                         serde_json::json!(1));
                                for f in &sums {
                                    let v = o.get(f).and_then(scalar_f32)
                                        .unwrap_or(0.0);
                                    o.insert(format!("_sum_{f}"),
                                             serde_json::json!(
                                                 ((v as f64) * 10.0).round() / 10.0));
                                }
                            }
                            out.push(child);
                        }
                    }
                }
                out
            }
            None => arr.iter().cloned().collect(),
        };
        for (i, it) in display.iter().enumerate().take(cols * rows_show) {
            let col = i % cols;
            let row = i / cols;
            let r = egui::Rect::from_min_size(
                egui::pos2(inner.min.x + col as f32 * (cw + gap),
                           y + row as f32 * (tile_h + tile_gap)),
                egui::vec2(cw, tile_h));
            if r.width() <= 2.0 || r.max.y > inner.max.y + 1.0 { continue; }
            if std::env::var("CF_DEBUG_RECTS").is_ok() {
                eprintln!("tile {ext_id} {} {i} {} {} {} {}", widget.id,
                          r.min.x, r.min.y, r.max.x, r.max.y);
            }
            // Per-tile payload/action values.
            let item_field = if widget.item_field.is_empty() { "id" } else { &widget.item_field };
            let delete_field = if widget.delete_field.is_empty() { "id" } else { &widget.delete_field };
            let item_key = if item_field.is_empty() { serde_json::Value::Null }
                else { resolve_path(it, item_field).cloned()
                    .or_else(|| it.get(item_field).cloned())
                    .unwrap_or(serde_json::Value::Null) };
            let delete_key = if it.is_string() && !delete_field.is_empty() {
                it.clone()
            } else {
                resolve_path(it, delete_field).cloned()
                    .or_else(|| it.get(delete_field).cloned())
                    .unwrap_or(serde_json::Value::Null)
            };
            let has_delete = (!widget.delete_action.is_empty()
                    || widget.delete_local)
                && (it.get("_group_aggregate").is_none()
                    || widget.delete_batch)
                && (widget.delete_local
                    || !delete_key.is_null()
                    || widget.delete_payload.is_object());
            let del_rect = if has_delete {
                let sz = 16.0f32.min(tile_h * 0.4);
                egui::Rect::from_min_size(
                    egui::pos2(r.max.x - sz - 3.0, r.min.y + 3.0),
                    egui::vec2(sz, sz))
            } else { egui::Rect::NOTHING };
            if has_delete && std::env::var("CF_DEBUG_RECTS").is_ok() {
                eprintln!("tile-del {i} {:?}", del_rect);
            }
            let tile_clickable = !widget.select_key.is_empty()
                || !widget.slot_from_item.is_empty()
                || !widget.slot.is_empty()
                || !widget.item_action.is_empty()
                || widget.click_action.as_ref().map(|s| !s.is_empty()).unwrap_or(false);
            // The row click is registered before the delete cross so the
            // cross (created later = on top) wins inside its own rect.
            let tile_resp = if tile_clickable {
                let resp = ui.interact(
                    r, ui.id().with(("tile", ext_id, &widget.id, i)),
                    egui::Sense::click());
                if resp.hovered() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                Some(resp)
            } else { None };
            let del_resp = if has_delete {
                let dr = ui.interact(
                    del_rect,
                    ui.id().with(("tile-del", ext_id, &widget.id, i)),
                    egui::Sense::click());
                if dr.hovered() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                Some(dr)
            } else { None };
            let hovered = tile_resp.as_ref().map(|x| x.hovered()).unwrap_or(false);
            let is_selected = if widget.select_key.is_empty() {
                false
            } else {
                self.selected.get(&format!("{ext_id}/{}", widget.select_key))
                    .map(|set| set.iter().any(|x| x == it)).unwrap_or(false)
            };
            // Tile frame.
            let bg = if hovered && tile_bg.a() > 0 {
                egui::Color32::from_rgba_unmultiplied(
                    255, 255, 255, tile_bg.a().saturating_add(8))
            } else { tile_bg };
            if bg.a() > 0 { clip.rect_filled(r, radius, bg); }
            if is_selected {
                clip.rect_filled(r, radius, alpha(ACCENT_CYAN, 22));
            }
            if tile_border.a() > 0 {
                clip.rect_stroke(r, radius,
                    egui::Stroke::new(1.0, if hovered && tile_border.a() > 20 {
                        alpha(ACCENT_CYAN, 80)
                    } else { tile_border }),
                    egui::StrokeKind::Inside);
            }
            if is_selected {
                clip.rect_stroke(r, radius,
                    egui::Stroke::new(1.5, alpha(ACCENT_CYAN, 190)),
                    egui::StrokeKind::Inside);
            }
            let content = egui::Rect::from_min_max(
                egui::pos2(r.min.x + pad[1], r.min.y + pad[0]),
                egui::pos2(r.max.x - pad[3], r.max.y - pad[2]));
            if content.width() <= 1.0 || content.height() <= 1.0 { continue; }
            // Text fields.
            let title = if let Some(t) = title_tmpl {
                apply_item_template(t, it)
            } else {
                let mut s = String::new();
                let get = |field: &str| -> Option<serde_json::Value> {
                    if field.is_empty() { return None; }
                    resolve_path(it, field).cloned()
                };
                if !title_field.is_empty() {
                    s = get(title_field).map(|v| scalar_text(&v)).unwrap_or_default();
                }
                if s.is_empty() {
                    for k in ["title", "name", "label", "key", "id"] {
                        if let Some(v) = it.get(k) { s = scalar_text(v); if !s.is_empty() { break; } }
                    }
                    if s.is_empty() { s = scalar_text(it); }
                }
                s
            };
            let subtitle = if let Some(t) = subtitle_tmpl {
                apply_item_template(t, it)
            } else {
                let mut s = String::new();
                if !subtitle_field.is_empty() {
                    s = resolve_path(it, subtitle_field).map(scalar_text).unwrap_or_default();
                }
                if s.is_empty() {
                    for k in ["subtitle", "description", "desc", "value", "body"] {
                        if let Some(v) = it.get(k) { s = scalar_text(v); if !s.is_empty() { break; } }
                    }
                }
                if s.is_empty() {
                    if let Some(n) = it.get("tracks").and_then(|x| x.as_array()) {
                        s = format!("{} tracks", n.len());
                    } else if let Some(n) = it.get("total").or_else(|| it.get("count")) {
                        s = format!("{} items", scalar_text(n));
                    }
                }
                s
            };
            let is_img_item = item_image && it.is_string();
            let (title, subtitle) = if hide_tile_text || is_img_item {
                (String::new(), String::new())
            } else { (title, subtitle) };
            let mut img = String::new();
            if item_image && it.is_string() {
                img = scalar_text(it);
            }
            if img.is_empty() && !image_field.is_empty() {
                if let Some(v) = resolve_path(it, image_field).and_then(|x| x.as_str()) {
                    img = v.to_string();
                }
            }
            if img.is_empty() {
                for k in ["img", "image", "cover", "icon"] {
                    if let Some(v) = it.get(k).and_then(|x| x.as_str()) {
                        if !v.is_empty() { img = v.to_string(); break; }
                    }
                }
            }
            if !img.is_empty() {
                if let Some(pref) = sty_val(&widget.style,
                        &["image_prefix", "imagePrefix"])
                    .and_then(|x| x.as_str()) {
                    if !img.starts_with('/') && !img.starts_with("data:")
                        && !img.starts_with("http") {
                        img = format!("{pref}{img}");
                    }
                }
            }
            // Card title weight comes from the template text node
            // (`tile_title_bold`); painting regular made every tile
            // title lighter than the web card.
            let title_bold = sty_val(&widget.style,
                    &["tile_title_bold", "tileTitleBold"])
                .and_then(|x| x.as_bool()).unwrap_or(false);
            let tfont = if title_bold {
                egui::FontId::new(title_size,
                    egui::FontFamily::Name("bold".into()))
            } else { sans(title_size) };
            let sfont = sans(sub_size);
            if row_mode {
                // Row layout: small icon left, title + subtitle stacked.
                let mut tx = content.min.x;
                if !icon_name.is_empty() {
                    if let Some(ic) = feather::normalize(icon_name) {
                        feather::draw(&clip, &ic,
                            egui::pos2(content.min.x + icon_size / 2.0,
                                       content.center().y),
                            icon_size, icon_color);
                    }
                    tx += icon_size + 6.0;
                }
                if row_inline {
                    let sub_w = if subtitle.is_empty() { 0.0 } else {
                        text_width(&clip, &subtitle, sfont.clone(), 0.0)
                            .min(content.width() * 0.55)
                    };
                    let sep = if sub_w > 0.0 { 6.0 } else { 0.0 };
                    let tw = (content.max.x - tx - sub_w - sep).max(8.0);
                    clip.text(egui::pos2(tx, content.center().y),
                              egui::Align2::LEFT_CENTER,
                              fit_text(&clip, &title, &tfont, tw),
                              tfont.clone(), title_color);
                    if !subtitle.is_empty() {
                        clip.text(egui::pos2(content.max.x, content.center().y),
                                  egui::Align2::RIGHT_CENTER,
                                  fit_text(&clip, &subtitle, &sfont, sub_w),
                                  sfont.clone(), sub_color);
                    }
                } else {
                    let tw = (content.max.x - tx).max(8.0);
                    let tline = title_size * 1.35;
                    let sline = sub_size * 1.4;
                    let total_h = if subtitle.is_empty() { tline } else { tline + 1.0 + sline };
                    let mut ty = content.center().y - total_h / 2.0;
                    if !title.is_empty() {
                        clip.text(egui::pos2(tx, ty), egui::Align2::LEFT_TOP,
                                  fit_text(&clip, &title, &tfont, tw),
                                  tfont.clone(), title_color);
                        ty += tline + 1.0;
                    }
                    if !subtitle.is_empty() {
                        clip.text(egui::pos2(tx, ty), egui::Align2::LEFT_TOP,
                                  fit_text(&clip, &subtitle, &sfont, tw),
                                  sfont.clone(), sub_color);
                    }
                }
            } else {
                // Card layout: cover/icon above, title + subtitle below.
                let mut ty = content.min.y;
                let mut tx = content.min.x;
                let tw = content.width();
                if cover_h > 0.0 {
                    let cr = egui::Rect::from_min_size(
                        egui::pos2(content.min.x, ty),
                        egui::vec2(content.width(), cover_h.min(content.height())));
                    clip.rect_filled(cr, cover_radius, cover_bg);
                    if !img.is_empty() && img.starts_with('/') {
                        if let Some(tex) = self.host_image(&img) {
                            let cr_clip = clip.with_clip_rect(cr);
                            cr_clip.image(tex.id(), cr,
                                egui::Rect::from_min_max(egui::pos2(0.0, 0.0),
                                                         egui::pos2(1.0, 1.0)),
                                egui::Color32::WHITE);
                        } else if let Some(ic) = feather::normalize(icon_name) {
                            feather::draw(&clip, &ic, cr.center(), icon_size, icon_color);
                        }
                    } else if let Some(ic) = feather::normalize(icon_name) {
                        feather::draw(&clip, &ic, cr.center(), icon_size, icon_color);
                    }
                    ty = cr.max.y + 4.0;
                } else if !icon_name.is_empty() {
                    if let Some(ic) = feather::normalize(icon_name) {
                        let icx = if align_center { content.center().x }
                                  else { content.min.x + icon_size / 2.0 };
                        feather::draw(&clip, &ic,
                            egui::pos2(icx, ty + icon_size / 2.0),
                            icon_size, icon_color);
                    }
                    ty += icon_size + 3.0;
                }
                if !title.is_empty() {
                    let ttxt = fit_text(&clip, &title, &tfont, tw);
                    match title_align.as_str() {
                        "center" => { clip.text(
                            egui::pos2(content.center().x, ty),
                            egui::Align2::CENTER_TOP, ttxt, tfont.clone(), title_color); }
                        "right" => { clip.text(
                            egui::pos2(content.max.x, ty),
                            egui::Align2::RIGHT_TOP, ttxt, tfont.clone(), title_color); }
                        _ => { clip.text(
                            egui::pos2(tx, ty),
                            egui::Align2::LEFT_TOP, ttxt, tfont.clone(), title_color); }
                    }
                    ty += title_size * 1.35;
                }
                if !subtitle.is_empty() && ty + sub_size <= r.max.y + 1.0 {
                    let stxt = fit_text(&clip, &subtitle, &sfont, tw);
                    match title_align.as_str() {
                        "center" => { clip.text(
                            egui::pos2(content.center().x, ty),
                            egui::Align2::CENTER_TOP, stxt, sfont.clone(), sub_color); }
                        "right" => { clip.text(
                            egui::pos2(content.max.x, ty),
                            egui::Align2::RIGHT_TOP, stxt, sfont.clone(), sub_color); }
                        _ => { clip.text(
                            egui::pos2(tx, ty),
                            egui::Align2::LEFT_TOP, stxt, sfont.clone(), sub_color); }
                    }
                }
                let _ = &mut tx;
            }
            // Delete affordance (top-right cross).
            if has_delete {
                if let Some(dr) = &del_resp {
                    let c = del_rect.center();
                    let col = if dr.hovered() { ACCENT_RED }
                              else { alpha(TEXT_MUTED, 80) };
                    clip.line_segment([egui::pos2(c.x - 4.0, c.y - 4.0),
                                       egui::pos2(c.x + 4.0, c.y + 4.0)],
                                      egui::Stroke::new(1.4, col));
                    clip.line_segment([egui::pos2(c.x + 4.0, c.y - 4.0),
                                       egui::pos2(c.x - 4.0, c.y + 4.0)],
                                      egui::Stroke::new(1.4, col));
                    if dr.clicked() {
                        // Local removal from the source slot (pending queues).
                        if widget.delete_local && !widget.from_slot.is_empty() {
                            let sk = format!("{ext_id}/{}", widget.from_slot);
                            if let Some(arr) = self.slots.get_mut(&sk)
                                .and_then(|v| v.as_array_mut()) {
                                arr.retain(|x| x != it);
                            }
                            continue;
                        }
                        // Aggregate row with `delete_batch`: one body per
                        // group member, sent as an array (the confirm window
                        // runs each one).
                        let is_agg = it.get("_group_aggregate")
                            .and_then(|x| x.as_bool()).unwrap_or(false);
                        if is_agg && widget.delete_batch {
                            let mut bodies: Vec<serde_json::Value> = Vec::new();
                            if let Some(members) = it.get("_group_items")
                                .and_then(|x| x.as_array()) {
                                for m in members {
                                    let mut o = serde_json::Map::new();
                                    if let Some(map) = widget.delete_payload.as_object() {
                                        for (k, tmpl) in map {
                                            let v = match tmpl {
                                                serde_json::Value::String(s) =>
                                                    apply_item_value_template(s, m),
                                                other => other.clone(),
                                            };
                                            o.insert(k.clone(), v);
                                        }
                                    } else {
                                        let dk = resolve_path(m, &delete_field)
                                            .cloned()
                                            .or_else(|| m.get(&delete_field).cloned())
                                            .unwrap_or(serde_json::Value::Null);
                                        o.insert(delete_field.to_string(), dk);
                                    }
                                    bodies.push(serde_json::Value::Object(o));
                                }
                            }
                            if !bodies.is_empty() {
                                let body = serde_json::Value::Array(bodies);
                                if widget.confirm_text.is_empty() {
                                    if let Some(arr) = body.as_array() {
                                        for b in arr {
                                            self.run_action(ext_id,
                                                &widget.delete_action,
                                                Some(b.clone()), "delete",
                                                false, None);
                                        }
                                    }
                                } else {
                                    self.confirm_run = Some(ConfirmRun {
                                        ext_id: ext_id.to_string(),
                                        action: widget.delete_action.clone(),
                                        body, label: "delete".into(),
                                        prompt: widget.confirm_text.clone(),
                                    });
                                }
                            }
                            continue;
                        }
                        let mut obj = serde_json::Map::new();
                        if let Some(map) = widget.delete_payload.as_object() {
                            for (k, tmpl) in map {
                                let v = match tmpl {
                                    serde_json::Value::String(s) =>
                                        apply_item_value_template(s, it),
                                    other => other.clone(),
                                };
                                obj.insert(k.clone(), v);
                            }
                        } else {
                            obj.insert(delete_field.to_string(), delete_key.clone());
                        }
                        let body = serde_json::Value::Object(obj);
                        if widget.confirm_text.is_empty() {
                            self.run_action(ext_id, &widget.delete_action,
                                            Some(body), "delete", false, None);
                        } else {
                            self.confirm_run = Some(ConfirmRun {
                                ext_id: ext_id.to_string(),
                                action: widget.delete_action.clone(),
                                body, label: "delete".into(),
                                prompt: widget.confirm_text.clone(),
                            });
                        }
                        continue;
                    }
                }
            }
            let selected_here = if widget.select_key.is_empty() { false } else {
                self.selected.get(&format!("{ext_id}/{}", widget.select_key))
                    .map(|l| l.iter().any(|x| x == it)).unwrap_or(false)
            };
            if selected_here {
                clip.rect_stroke(r, radius,
                    egui::Stroke::new(1.5_f32, ACCENT_CYAN), egui::StrokeKind::Inside);
                feather::draw(&clip, "check-circle",
                    egui::pos2(r.max.x - 12.0, r.min.y + 10.0), 11.0, ACCENT_CYAN);
            }
            if let Some(resp) = &tile_resp {
                if resp.clicked() {
                    if it.get("_group_aggregate").and_then(|x| x.as_bool())
                        .unwrap_or(false) {
                        // Aggregate row: expand / collapse its items.
                        let gk = format!("{ext_id}/grp/{}",
                            it.get("_group_key").map(scalar_text)
                                .unwrap_or_default());
                        let cur = self.inputs.get(&gk).cloned().unwrap_or_default();
                        self.inputs.insert(gk,
                            if cur == "1" { "0".into() } else { "1".into() });
                    } else if !widget.select_key.is_empty() {
                        let sk = format!("{ext_id}/{}", widget.select_key);
                        let list = self.selected.entry(sk).or_default();
                        toggle_selected(list, it);
                        // The same click publishes the item for dialogs that
                        // need its data ($slot conditions).
                        if !widget.slot.is_empty() {
                            self.slots.insert(format!("{ext_id}/{}", widget.slot),
                                              it.clone());
                        }
                    } else if !widget.item_action.is_empty()
                        || !widget.slot_from_item.is_empty()
                        || !widget.slot.is_empty() {
                        if !widget.state_key.is_empty() {
                            let value = if widget.state_value.contains('{') {
                                apply_item_template(&widget.state_value, it)
                            } else {
                                widget.state_value.clone()
                            };
                            self.inputs.insert(
                                format!("{}/state/{}", ext_id, widget.state_key),
                                value);
                        }
                        if !widget.window_action.is_empty() {
                            self.toggle_floating(ext_id);
                        }
                        if !widget.slot.is_empty() && (!widget.slot_from_item.is_empty()
                            || widget.item_action.is_empty()) {
                            // Store the whole item (or one field of it) in the
                            // shared slot; a later widget reads it with
                            // `from_slot` (details view, edit dialog).
                            let value = if widget.slot_from_item.is_empty() {
                                it.clone()
                            } else {
                                let field = widget.slot_from_item.as_str();
                                resolve_path(it, field).cloned()
                                    .or_else(|| it.get(field).cloned())
                                    .unwrap_or(serde_json::Value::Null)
                            };
                            let sk = format!("{}/{}", ext_id, widget.slot);
                            self.slots.insert(sk, value);
                            self.media_scroll = 0.0;
                        } else {
                            let mut obj = serde_json::Map::new();
                            if let Some(map) = widget.item_payload.as_object() {
                                for (k, tmpl) in map {
                                    let v = match tmpl {
                                        serde_json::Value::String(s) =>
                                            apply_item_value_template(s, it),
                                        other => other.clone(),
                                    };
                                    obj.insert(k.clone(), v);
                                }
                            } else {
                                let field = if widget.item_field.is_empty() {
                                    "id"
                                } else { &widget.item_field };
                                obj.insert(field.to_string(), item_key.clone());
                            }
                            let input_key = if !widget.slot.is_empty() {
                                Some(format!("slot:{}", widget.slot))
                            } else { None };
                            let body = serde_json::Value::Object(obj);
                            if widget.confirm_text.is_empty() {
                                self.run_action(ext_id, &widget.item_action,
                                                Some(body),
                                                &widget.item_action, widget.show_result,
                                                input_key);
                            } else {
                                self.confirm_run = Some(ConfirmRun {
                                    ext_id: ext_id.to_string(),
                                    action: widget.item_action.clone(),
                                    body,
                                    label: widget.item_action.clone(),
                                    prompt: widget.confirm_text.clone(),
                                });
                            }
                        }
                        if !widget.open_dialog.is_empty() {
                            self.dialog_open = Some((ext_id.to_string(),
                                                     widget.open_dialog.clone()));
                        }
                    } else if let Some(click) = &widget.click_action {
                        let label = if title.is_empty() { click.clone() } else { title.clone() };
                        self.run_action(ext_id, click, None, &label, true, None);
                    }
                }
            }
        }
        y + rows_show as f32 * tile_h
            + tile_gap * rows_show.saturating_sub(1) as f32
    }

    /// POST a `query_inputs` action with the current sibling input
    /// values: immediately when the body changes (typing/selecting,
    /// like the web listeners), and at the widget's poll cadence
    /// otherwise (indexing state still refreshes). Identical bodies
    /// from sibling widgets (results repeat + count line) send once.
    fn ensure_query(&mut self, ext: &Extension, widget: &WidgetDef) {
        let mut body = serde_json::Map::new();
        if let Some(o) = widget.data.as_object() {
            for (k, v) in o { body.insert(k.clone(), v.clone()); }
        }
        for (k, wid) in &widget.query_inputs {
            let v = self.inputs.get(&format!("{}/{wid}", ext.id))
                .cloned().unwrap_or_default();
            body.insert(k.clone(), serde_json::Value::String(v));
        }
        let bv = serde_json::Value::Object(body);
        let sig = bv.to_string();
        let qk = format!("{}/{}/{sig}", ext.id, widget.action);
        if self.query_sent.get(&qk) != Some(&sig) {
            self.query_sent.insert(qk, sig);
            let label = if widget.label.is_empty() {
                widget.action.clone()
            } else { widget.label.clone() };
            self.run_action(&ext.id, &widget.action, Some(bv), &label,
                            false, Some(format!("value:{}", widget.action)));
        } else if widget.poll_interval_ms.is_some() {
            self.ensure_value_post(ext, &widget.action, bv,
                                   widget.poll_interval_ms);
        }
    }

    fn paint_widget(&mut self, ui: &mut egui::Ui, p: &egui::Painter,
                    inner: egui::Rect, y: f32, ext: &Extension,
                    widget: &WidgetDef) -> f32 {
        let ext_id = &ext.id;
        // Query-driven data widgets (`query_inputs`): POST the action
        // with the current sibling field values whenever any of them
        // changes, instead of GET-polling the action directly.
        if !widget.query_inputs.is_empty() && !widget.action.is_empty() {
            self.ensure_query(ext, widget);
        } else if !widget.from_slot.is_empty() {
            // Value comes from a shared result slot written by another button.
        } else {
            // Fetch cadence per kind: button/dropdown/input actions are
            // commands, not data; form reads its config once.
            match widget.kind.as_str() {
                "button" | "dropdown" | "input" | "icon_button" | "iconbutton" |
                "checkbox" | "toggle" | "switch" | "textarea" |
                "slider" | "range" | "field" | "text_entry" => {}
                // A dynamic select's action is its option source, not
                // a command: fetch it like other data widgets.
                "select" if !widget.data_key.is_empty() => {
                    self.ensure_value(ext, &widget.action,
                                      widget.poll_interval_ms);
                }
                "select" => {}
                "form" => {
                    if !widget.config_action.is_empty() {
                        self.ensure_value(ext, &widget.config_action, Some(0));
                    }
                }
                _ => self.ensure_value(ext, &widget.action,
                                       widget.poll_interval_ms),
            }
        }
        let state = if widget.kind == "form" {
            self.value_of(ext_id, &widget.config_action)
        } else {
            self.value_of(ext_id, &widget.action)
        };
        let slot_value = if widget.from_slot.is_empty() { None } else {
            self.slots.get(&format!("{ext_id}/{}", widget.from_slot)).cloned()
        };
        let value = if slot_value.is_some() { slot_value }
            else { state.and_then(|s| s.value.clone()) };
        let error = state.and_then(|s| s.error.clone());
        let loading = if !widget.from_slot.is_empty() && value.is_none() {
            false
        } else {
            state.map(|s| s.value.is_none() && s.error.is_none())
                .unwrap_or(true)
        };

        match widget.kind.as_str() {
            "button" => {
                let busy = self.is_pending(ext_id, &widget.action);
                let label = if busy {
                    "…".to_string()
                } else if widget.label.is_empty() {
                    widget.action.clone()
                } else if let Some(ctx) = self.item_stack.last() {
                    apply_item_template(&widget.label, &ctx.value)
                } else {
                    widget.label.clone()
                };
                let btn = egui::Rect::from_min_size(
                    egui::pos2(inner.min.x, y),
                    egui::vec2(inner.width(), 26.0));
                let resp = widget_button_resp(
                    ui, btn, &label,
                    &format!("gen-btn-{ext_id}-{}", widget.id));
                self.hold_button(ext_id, widget, &resp, &label);
                if resp.clicked() && widget.press_action.is_empty()
                    && widget.release_action.is_empty() {
                    // GET like menu/dropdown actions: actions.py passes a
                    // data dict only on POST, which no-arg methods reject.
                    self.run_action(ext_id, &widget.action, None,
                                    &label, false, None);
                }
                y + 26.0
            }
            "icon_button" | "iconbutton" => {
                let st = BoxStyle::parse(&widget.style);
                let size = st.height.map(|x| x.resolve(inner.height()))
                    .or_else(|| st.width.map(|x| x.resolve(inner.width())))
                    .unwrap_or(30.0).min(inner.width()).max(16.0);
                let r = egui::Rect::from_min_size(
                    egui::pos2(inner.min.x, y), egui::vec2(size, size));
                let resp = ui.interact(
                    r, ui.id().with(("gen-iconbtn", ext_id.as_str(), &widget.id, y as i32)),
                    egui::Sense::click());
                if resp.hovered() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                let fg = st.color.unwrap_or(ACCENT_CYAN);
                let bg = st.bg.unwrap_or_else(|| alpha(ACCENT_CYAN, 15));
                let border = st.border.unwrap_or_else(|| alpha(ACCENT_CYAN, 45));
                let radius = st.radius.unwrap_or(4.0);
                p.rect_filled(r, radius, if resp.hovered() { alpha(fg, 32) } else { bg });
                p.rect_stroke(r, radius,
                    egui::Stroke::new(st.border_w.unwrap_or(1.0),
                        if resp.hovered() { alpha(fg, 200) } else { border }),
                    egui::StrokeKind::Inside);
                let icon = feather::normalize(&widget.icon)
                    .unwrap_or_else(|| "settings".to_string());
                feather::draw(p, &icon, r.center(), size * 0.55, fg);
                let label = if widget.label.is_empty() { &widget.action } else { &widget.label };
                self.hold_button(ext_id, widget, &resp, label);
                if resp.clicked() && widget.press_action.is_empty()
                    && widget.release_action.is_empty() {
                    self.run_action(ext_id, &widget.action, None, label, false, None);
                }
                y + size + 2.0
            }
            "checkbox" | "toggle" | "switch" => {
                let st = BoxStyle::parse(&widget.style);
                let key = format!("{}/check/{}", ext_id, widget.id);
                let default_on = sty_val(&widget.style, &["checked", "default", "value"])
                    .and_then(|x| x.as_bool()).unwrap_or(false);
                // Seed from the init-refresh binding (`box.checked =
                // cfg.duplicates`) until the user toggles it.
                if !self.inputs.contains_key(&key)
                    && !widget.watch_action.is_empty() {
                    self.ensure_value(ext, &widget.watch_action.clone(),
                                      widget.poll_interval_ms.or(Some(0)));
                    if let Some(v) = self.value_of(ext_id, &widget.watch_action)
                        .and_then(|sv| sv.value.clone()) {
                        let target = if widget.value_path.is_empty() { v }
                            else { resolve_path(&v, &widget.value_path).cloned()
                                   .unwrap_or(serde_json::Value::Null) };
                        let on = target.as_bool().unwrap_or_else(||
                            scalar_text(&target).eq_ignore_ascii_case("true"));
                        self.inputs.insert(key.clone(),
                                           if on { "1".into() } else { "0".into() });
                    }
                }
                let mut on = self.inputs.get(&key).map(|s| s == "1").unwrap_or(default_on);
                // In a layout leaf `inner` is the leaf rect itself
                // (~19px row): centring in a fixed 24px row dropped
                // the box below the sibling label baseline.
                let row_h = if (inner.min.y - y).abs() < 0.5
                    && inner.height() < 24.0 {
                    inner.height().max(13.0)
                } else { 24.0 };
                let r = egui::Rect::from_min_size(
                    egui::pos2(inner.min.x, y), egui::vec2(inner.width(), row_h));
                let resp = ui.interact(
                    r, ui.id().with(("gen-chk", ext_id.as_str(), &widget.id)),
                    egui::Sense::click());
                if resp.hovered() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                let fg = st.color.unwrap_or(ACCENT_CYAN);
                // Browser-default checkbox (no accent-color in the
                // CSS): 13px blue box, white check, white unchecked
                // box. The cyan 16px theme box with a dark unchecked
                // state read as a wide pill next to its label.
                let accent = sty_val(&widget.style, &["accent_color"])
                    .and_then(|v| v.as_str())
                    .and_then(parse_css_color)
                    .unwrap_or(egui::Color32::from_rgb(0x0b, 0x57, 0xd0));
                // No label means the text lives in a sibling widget (the
                // web <label> pattern); never paint the action name.
                let label = &widget.label;
                let label_font = if st.mono == Some(false) {
                    sans(st.font_size.unwrap_or(12.0))
                } else { mono(11.0) };
                let label_w = text_width(p, label, label_font.clone(), 0.0);
                let control_w = if matches!(widget.kind.as_str(), "toggle" | "switch") { 32.0 } else { 13.0 };
                if matches!(widget.kind.as_str(), "toggle" | "switch") {
                    let tr = egui::Rect::from_min_size(
                        egui::pos2(inner.min.x, r.center().y - 9.0), egui::vec2(32.0, 18.0));
                    p.rect_filled(tr, 9.0, if on { alpha(fg, 70) } else { BG_TERTIARY });
                    p.rect_stroke(tr, 9.0, egui::Stroke::new(1.0,
                        if on { fg } else { BORDER_COLOR }), egui::StrokeKind::Inside);
                    let kx = if on { tr.max.x - 9.0 } else { tr.min.x + 9.0 };
                    p.circle_filled(egui::pos2(kx, tr.center().y), 6.5,
                                    if on { fg } else { TEXT_SECONDARY });
                } else {
                    let br = egui::Rect::from_min_size(
                        egui::pos2(inner.min.x, r.center().y - 6.5), egui::vec2(13.0, 13.0));
                    p.rect_filled(br, 2.0,
                        if on { accent } else { egui::Color32::WHITE });
                    p.rect_stroke(br, 2.0, egui::Stroke::new(1.0,
                        if on { accent }
                        else { egui::Color32::from_rgb(0x76, 0x76, 0x76) }),
                        egui::StrokeKind::Inside);
                    if on {
                        feather::draw(p, "check", br.center(), 9.0,
                                      egui::Color32::WHITE);
                    }
                }
                let tx = inner.min.x + control_w
                    + if matches!(widget.kind.as_str(), "toggle" | "switch") { 8.0 } else { 4.0 };
                p.text(egui::pos2(tx, r.center().y), egui::Align2::LEFT_CENTER,
                       fit_text(p, label, &label_font, (r.max.x - tx).max(10.0)),
                       label_font, st.color.unwrap_or(TEXT_PRIMARY));
                let _ = label_w;
                if resp.clicked() {
                    on = !on;
                    self.inputs.insert(key, if on { "1".into() } else { "0".into() });
                    let field = if widget.input_name.is_empty() { "value" } else { &widget.input_name };
                    let body = serde_json::json!({ field: on });
                    self.run_action(ext_id, &widget.action, Some(body), label, false, None);
                }
                y + row_h
            }
            "textarea" => {
                let key = format!("{}/{}", ext_id, widget.id);
                self.slot_field_text(ext, widget);
                let mut text = self.inputs.get(&key).cloned().unwrap_or_default();
                let has_btn = !widget.action.is_empty();
                let btn_h = if has_btn { 28.0 } else { 0.0 };
                let st = BoxStyle::parse(&widget.style);
                let avail_h = (inner.max.y - y).max(30.0);
                // CSS height/min/max wins over filling the card: a
                // 52px web textarea painted as a 160px black slab.
                let css_h = st.height.map(|h| h.resolve(avail_h))
                    .or_else(|| st.max_h.map(|h| h.resolve(avail_h)))
                    .or_else(|| st.min_h.map(|h| h.resolve(avail_h)));
                let edit_h = if let Some(h) = css_h {
                    h.clamp(24.0, avail_h.max(24.0))
                } else if has_btn {
                    (avail_h - btn_h - 4.0).clamp(30.0, 140.0)
                } else {
                    avail_h.clamp(30.0, 160.0)
                };
                let er = egui::Rect::from_min_size(
                    egui::pos2(inner.min.x, y), egui::vec2(inner.width(), edit_h));
                let resp = text_area_styled(
                    ui, er, &mut text, &widget.placeholder,
                    &format!("gen-textarea-{ext_id}-{}", widget.id),
                    Some(&st));
                if widget.autofocus { self.autofocus(&key, &resp); }
                self.inputs.insert(key.clone(), text.clone());
                let mut below = y + edit_h + 4.0;
                if has_btn {
                    let br = egui::Rect::from_min_size(
                        egui::pos2(inner.min.x, below), egui::vec2(inner.width(), 24.0));
                    let submit = widget_button(ui, br, &widget.button_label,
                        &format!("gen-textarea-btn-{ext_id}-{}", widget.id))
                        || (resp.has_focus() && ui.input(|i|
                            (i.modifiers.ctrl || i.modifiers.command) && i.key_pressed(egui::Key::Enter)));
                    if submit {
                        let field = if widget.input_name.is_empty() { "value" } else { &widget.input_name };
                        let body = serde_json::json!({ field: text });
                        self.run_action(ext_id, &widget.action, Some(body),
                                        &widget.button_label, false, Some(key.clone()));
                    }
                    below += 28.0;
                }
                below
            }
            "select" => {
                let dynamic_options;
                let options: &Vec<(String, serde_json::Value)> =
                    if widget.options.is_empty() && !widget.data_key.is_empty() {
                        dynamic_options = value.as_ref()
                            .map(|v| dynamic_select_options(v, widget))
                            .unwrap_or_default();
                        &dynamic_options
                    } else {
                        &widget.options
                    };
                if options.is_empty() {
                    p.text(egui::pos2(inner.min.x, y), egui::Align2::LEFT_TOP,
                           "(no options)", mono(10.5), TEXT_SECONDARY);
                    return y + 22.0;
                }
                let key = format!("{}/select/{}", ext_id, widget.id);
                // `<option selected>` arrives as widget default; the
                // first option is only the fallback (15 vs web 25).
                let default_idx = options.iter().position(|(label, val)| {
                    !widget.default_value.is_empty()
                        && (scalar_text(val) == widget.default_value
                            || label == &widget.default_value)
                }).unwrap_or(0);
                let mut idx = self.inputs.get(&key).and_then(|s| s.parse::<usize>().ok())
                    .unwrap_or(default_idx) % options.len();
                if !widget.from_slot.is_empty() {
                    if let Some(v) = self.slots.get(
                            &format!("{}/{}", ext_id, widget.from_slot)) {
                        let target = if widget.value_path.is_empty() { v.clone() }
                            else { resolve_path(v, &widget.value_path).cloned()
                                   .unwrap_or(serde_json::Value::Null) };
                        let txt = scalar_text(&target);
                        if let Some(pos) = options.iter().position(|(l, val)| {
                            scalar_text(val) == txt || l == &txt }) {
                            idx = pos;
                        }
                    }
                }
                // Publish the current value like `choice` does: sibling
                // bindings (`models.{dg-lang}.label`, button input maps)
                // read inputs[ext/id], not the select index key.
                self.inputs.insert(format!("{ext_id}/{}", widget.id),
                                   scalar_text(&options[idx].1));
                let st = BoxStyle::parse(&widget.style);
                // UA select box height, shared with the estimator.
                let sel_h = select_box_height(&st, inner.height());
                let r = egui::Rect::from_min_size(
                    egui::pos2(inner.min.x, y), egui::vec2(inner.width(), sel_h));
                let resp = ui.interact(
                    r, ui.id().with(("gen-select", ext_id.as_str(), &widget.id)),
                    egui::Sense::click());
                if resp.hovered() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                let fill = st.bg.unwrap_or(BG_TERTIARY);
                let border = if resp.has_focus() {
                    st.focus_border.unwrap_or(ACCENT_CYAN)
                } else if resp.hovered() { ACCENT_CYAN }
                else { st.border.unwrap_or(BORDER_COLOR) };
                p.rect_filled(r, st.radius.unwrap_or(4.0), fill);
                p.rect_stroke(r, st.radius.unwrap_or(4.0),
                              egui::Stroke::new(1.0, border), egui::StrokeKind::Inside);
                let fs = st.font_size.unwrap_or(11.0);
                let font = if st.mono.unwrap_or(true) { mono(fs) }
                           else { sans(fs) };
                p.text(egui::pos2(r.min.x + st.pad_l + 5.5, r.center().y),
                       egui::Align2::LEFT_CENTER,
                       fit_text(p, &options[idx].0, &font,
                                (r.width() - st.pad_l - 24.0).max(10.0)),
                       font, st.color.unwrap_or(TEXT_PRIMARY));
                draw_select_arrow(p, r, st.color.unwrap_or(TEXT_PRIMARY));
                if resp.clicked() {
                    idx = (idx + 1) % options.len();
                    self.inputs.insert(key, idx.to_string());
                    self.inputs.insert(format!("{ext_id}/{}", widget.id),
                                       scalar_text(&options[idx].1));
                    if widget.data_key.is_empty() && !widget.action.is_empty() {
                        let field = if widget.input_name.is_empty() { "value" } else { &widget.input_name };
                        let body = serde_json::json!({ field: options[idx].1.clone() });
                        self.run_action(ext_id, &widget.action, Some(body),
                                        &options[idx].0, false, None);
                    }
                }
                y + sel_h
            }
            "slider" | "range" => {
                let st = BoxStyle::parse(&widget.style);
                let min = sty_val(&widget.style, &["min"]).and_then(parse_f32_value).unwrap_or(0.0);
                let max = sty_val(&widget.style, &["max"]).and_then(parse_f32_value).unwrap_or(100.0);
                let step = sty_val(&widget.style, &["step"]).and_then(parse_f32_value).unwrap_or(1.0).max(0.0001);
                let span = (max - min).max(0.0001);
                let default_v = sty_val(&widget.style, &["value", "default"])
                    .and_then(parse_f32_value)
                    .or_else(|| widget.default_value.parse::<f32>().ok())
                    .unwrap_or(min);
                let show_value = sty_val(&widget.style, &["show_value", "showValue"])
                    .and_then(|x| x.as_bool()).unwrap_or(true);
                let key = format!("{}/slider/{}", ext_id, widget.id);
                // Initial value from the watched config action (the web
                // sets the range from get_config on open), until the
                // user drags it.
                let watched = if widget.watch_action.is_empty() { None } else {
                    self.ensure_value(ext, &widget.watch_action,
                                      widget.poll_interval_ms);
                    self.value_of(ext_id, &widget.watch_action)
                        .and_then(|s| s.value.clone())
                        .and_then(|v| {
                            let base = v.get("value").cloned().unwrap_or(v);
                            if widget.value_path.is_empty() { Some(base) }
                            else { resolve_path(&base, &widget.value_path).cloned() }
                        })
                        .and_then(|v| scalar_f32(&v))
                };
                let mut val = self.inputs.get(&key).and_then(|s| s.parse::<f32>().ok())
                    .or(watched)
                    .unwrap_or(default_v).clamp(min, max);
                // A skin slider lives in its wrap's height (seekwrap
                // 16px): painting the default 26px row centred the
                // thumb at y+13 and the wrap clip cut its bottom half.
                let slider_h = if inner.height() >= 8.0
                    && inner.height() < 26.0 { inner.height() } else { 26.0 };
                let r = egui::Rect::from_min_size(
                    egui::pos2(inner.min.x, y),
                    egui::vec2(inner.width(), slider_h));
                let track = egui::Rect::from_min_size(
                    egui::pos2(r.min.x, r.center().y - 2.0),
                    egui::vec2((r.width() - if show_value { 44.0 } else { 0.0 })
                        .max(20.0), 4.0));
                let resp = ui.interact(
                    egui::Rect::from_min_max(r.min, egui::pos2(track.max.x + 4.0, r.max.y)),
                    ui.id().with(("gen-slider", ext_id.as_str(), &widget.id)),
                    egui::Sense::click_and_drag());
                if resp.hovered() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                let mut changed = false;
                if resp.clicked() || resp.dragged() {
                    if let Some(pos) = resp.interact_pointer_pos() {
                        let frac = ((pos.x - track.min.x) / track.width()).clamp(0.0, 1.0);
                        let raw = min + frac * span;
                        let stepped = min + ((raw - min) / step).round() * step;
                        val = stepped.clamp(min, max);
                        self.inputs.insert(key.clone(), format!("{val}"));
                        changed = true;
                    }
                }
                let frac = ((val - min) / span).clamp(0.0, 1.0);
                // Browser-default range (no accent-color in the CSS):
                // blue filled track, pale unfilled track, blue thumb.
                // The cyan theme fill read as a different control.
                let range_blue = sty_val(&widget.style, &["accent_color"])
                    .and_then(|v| v.as_str())
                    .and_then(parse_css_color)
                    .or(st.color)
                    .unwrap_or(egui::Color32::from_rgb(0x0b, 0x57, 0xd0));
                let track_bg = sty_val(&widget.style, &["track_bg", "trackBg"])
                    .and_then(|v| v.as_str())
                    .and_then(parse_css_color)
                    .unwrap_or(egui::Color32::from_rgb(0xe8, 0xea, 0xed));
                // Hand-drawn skin measures absorbed by the converter
                // (rail height/border, thumb size/border): paint those,
                // not the browser-default white-ringed thumb.
                let track_h = sty_val(&widget.style, &["track_height"])
                    .and_then(parse_f32_value).unwrap_or(4.0).clamp(1.0, 16.0);
                let track_r = sty_val(&widget.style, &["track_radius"])
                    .and_then(parse_f32_value).unwrap_or(track_h / 2.0);
                let thumb_r = (sty_val(&widget.style, &["thumb_size"])
                    .and_then(parse_f32_value).unwrap_or(12.0) / 2.0)
                    .clamp(3.0, 12.0);
                let rail = egui::Rect::from_min_size(
                    egui::pos2(track.min.x, track.center().y - track_h / 2.0),
                    egui::vec2(track.width(), track_h));
                p.rect_filled(rail, track_r, track_bg);
                if let Some(bc) = sty_val(&widget.style, &["track_border"])
                    .and_then(|v| v.as_str())
                    .and_then(parse_css_color_loose) {
                    p.rect_stroke(rail, track_r,
                                  egui::Stroke::new(1.0, bc),
                                  egui::StrokeKind::Inside);
                }
                // Fill runs to the thumb centre, like the web skin's
                // calc(var(--p) * 100%) under a thumb travelling
                // (100% - thumb) of the rail.
                let thumb_x = rail.min.x + thumb_r
                    + (rail.width() - 2.0 * thumb_r).max(0.0) * frac;
                p.rect_filled(egui::Rect::from_min_size(rail.min,
                    egui::vec2((thumb_x - rail.min.x).max(0.0), rail.height())),
                    track_r, range_blue);
                let thumb = egui::pos2(thumb_x, rail.center().y);
                p.circle_filled(thumb, thumb_r, range_blue);
                let thumb_border = sty_val(&widget.style, &["thumb_border"])
                    .and_then(|v| v.as_str())
                    .and_then(parse_css_color_loose)
                    .unwrap_or(egui::Color32::WHITE);
                p.circle_stroke(thumb, thumb_r,
                                egui::Stroke::new(1.0, thumb_border));
                if show_value {
                    let vtxt = if step.fract() == 0.0 { format!("{val:.0}") } else { format!("{val:.1}") };
                    p.text(egui::pos2(r.max.x, r.center().y), egui::Align2::RIGHT_CENTER,
                           vtxt, mono(10.0), st.color.unwrap_or(TEXT_SECONDARY));
                }
                if changed && (resp.drag_stopped() || resp.clicked()) {
                    let field = if widget.input_name.is_empty() { "value" } else { &widget.input_name };
                    let body = serde_json::json!({ field: val });
                    self.run_action(ext_id, &widget.action, Some(body), "slider", false, None);
                }
                y + slider_h
            }
            "input" => {
                let key = format!("{ext_id}/{}", widget.id);
                let icon_mode = !widget.button_icon.is_empty();
                let btn_w = if icon_mode { 28.0 } else { 76.0 };
                let gap = 4.0;
                let input_rect = egui::Rect::from_min_size(
                    egui::pos2(inner.min.x, y),
                    egui::vec2((inner.width() - btn_w - gap).max(40.0), 26.0));
                let mut text = self.inputs.get(&key).cloned()
                    .unwrap_or_default();
                let resp = text_input(
                    ui, input_rect, &mut text, &widget.placeholder,
                    widget.input_type == "password",
                    &format!("gen-input-text-{ext_id}-{}", widget.id));
                if widget.autofocus { self.autofocus(&key, &resp); }
                self.inputs.insert(key.clone(), text.clone());
                let btn = egui::Rect::from_min_size(
                    egui::pos2(inner.max.x - btn_w, y),
                    egui::vec2(btn_w, 26.0));
                let submit = if icon_mode {
                    let r = ui.interact(
                        btn, ui.id().with(("gen-input-icon", ext_id, &widget.id)),
                        egui::Sense::click());
                    if r.hovered() {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                    let fg = ACCENT_CYAN;
                    p.rect_filled(btn, 2.0, if r.hovered() { alpha(fg, 32) } else { alpha(fg, 20) });
                    p.rect_stroke(btn, 2.0, egui::Stroke::new(1.0_f32,
                        if r.hovered() { fg } else { alpha(fg, 100) }),
                        egui::StrokeKind::Inside);
                    let icon = feather::normalize(&widget.button_icon)
                        .unwrap_or_else(|| "search".to_string());
                    feather::draw(p, &icon, btn.center(), 13.0, fg);
                    r.clicked()
                } else {
                    widget_button(
                        ui, btn, &widget.button_label,
                        &format!("gen-input-{ext_id}-{}", widget.id))
                };
                let submit = submit || (resp.lost_focus()
                        && ui.input(|i| i.key_pressed(egui::Key::Enter)));
                if submit && !text.trim().is_empty() {
                    let field = if widget.input_name.is_empty() { "value" } else { &widget.input_name };
                    let body = serde_json::json!({ field: text.trim() });
                    self.run_action(ext_id, &widget.action, Some(body),
                                    &widget.button_label, false,
                                    Some(key.clone()));
                }
                let mut below = y + 26.0;
                if let Some(result) = self.input_results.get(&key).cloned() {
                    let font = mono(10.0);
                    for line in wrap_text_px(p, &result, &font,
                                              inner.width(), 3) {
                        below += 4.0;
                        p.text(egui::pos2(inner.center().x, below),
                               egui::Align2::CENTER_TOP, &line,
                               font.clone(), TEXT_SECONDARY);
                        below += 13.0;
                    }
                }
                below
            }
            "dropdown" => {
                let label = if widget.label.is_empty() {
                    "Menu".to_string()
                } else {
                    widget.label.clone()
                };
                let btn = egui::Rect::from_min_size(
                    egui::pos2(inner.min.x, y),
                    egui::vec2(inner.width().min(180.0), 26.0));
                let resp = icon_button_name(
                    ui, egui::Rect::from_min_size(btn.min, egui::vec2(28.0, 26.0)),
                    &feather::normalize(&widget.icon)
                        .unwrap_or_else(|| "settings".to_string()),
                    &format!("gen-dd-{ext_id}-{}", widget.id),
                    false, IconStyle::Card, None);
                if widget.label.is_empty() {
                    p.text(egui::pos2(btn.min.x + 34.0, y + 6.0),
                           egui::Align2::LEFT_TOP, &label,
                           mono(11.0), TEXT_SECONDARY);
                }
                if resp.clicked() {
                    self.ctx_menu = Some(CtxMenu {
                        pos: egui::pos2(btn.min.x, btn.max.y + 2.0),
                        kind: MenuKind::Dropdown(
                            ext_id.clone(), widget.items.clone()) });
                }
                y + 26.0
            }
            "form" => self.paint_form(ui, p, inner, y, ext, widget, value,
                                      error.as_deref()),
            "badge" | "status" | "alert" | "notice" => {
                let (status, text) = badge_payload(value.as_ref(), loading);
                let color = match status.as_str() {
                    "ok" => ACCENT_GREEN,
                    "error" => ACCENT_RED,
                    _ => ACCENT_YELLOW,
                };
                p.circle_filled(egui::pos2(inner.min.x + 4.0, y + 8.0),
                                4.0, alpha(color, 70));
                p.circle_filled(egui::pos2(inner.min.x + 4.0, y + 8.0),
                                3.4, color);
                let font = mono(13.0);
                let text_w = (inner.width() - 16.0).max(20.0);
                let max_lines = (((inner.max.y - y) / 16.0).floor() as usize)
                    .clamp(1, 4);
                let lines = wrap_text_px(p, &text, &font, text_w, max_lines);
                for (i, line) in lines.iter().enumerate() {
                    p.text(egui::pos2(inner.min.x + 14.0,
                                      y + i as f32 * 16.0),
                           egui::Align2::LEFT_TOP, line,
                           font.clone(), TEXT_SECONDARY);
                }
                y + lines.len() as f32 * 16.0 + 2.0
            }
            "list" | "table" | "kv" | "timeline" | "history" => {
                let arr = value.as_ref()
                    .and_then(|v| data_array(v, &widget.data_key, &widget.style));
                let arr_val = arr.map(serde_json::Value::Array);
                let rows = list_rows(arr_val.as_ref().or(value.as_ref()));
                if std::env::var("CF_DEBUG_TEXT").is_ok() {
                    let first = rows.first().map(|(a, b)| format!("{a} | {b}"))
                        .unwrap_or_default();
                    eprintln!("list {} rows={} first={first}", widget.id, rows.len());
                }
                if rows.is_empty() {
                    if value.is_some() && error.is_none() {
                        p.text(egui::pos2(inner.min.x, y),
                               egui::Align2::LEFT_TOP, "(no items yet)",
                               mono(12.0), TEXT_SECONDARY);
                        return y + 20.0;
                    }
                    return self.paint_value_placeholder(
                        p, inner, y, loading, error.as_deref());
                }
                paint_kv_rows(p, inner, y, &rows,
                              mono(10.0), mono(10.0), 19.0, 16.0, true)
            }
            "lines" | "vector" | "edges" => {
                let wanted_h = BoxStyle::parse(&widget.style).height
                    .map(|h| h.resolve(inner.height()));
                let area = egui::Rect::from_min_size(
                    egui::pos2(inner.min.x, y),
                    egui::vec2(inner.width(),
                              wanted_h.unwrap_or(inner.max.y - y).max(30.0)
                                  .min((inner.max.y - y).max(30.0))));
                let base = if let Some(v) = &value { v.clone() }
                    else if !widget.data.is_null() { widget.data.clone() }
                    else { serde_json::Value::Null };
                let target = if widget.value_path.is_empty() { base }
                    else { resolve_path(&base, &widget.value_path).cloned()
                        .unwrap_or(serde_json::Value::Null) };
                let npc_sel = sty_val(&widget.style, &["npc_input", "npcInput"])
                    .and_then(|x| x.as_str())
                    .and_then(|id| self.inputs.get(&format!("{ext_id}/{id}")).cloned())
                    .filter(|s| !s.trim().is_empty());
                let conv_sel = sty_val(&widget.style, &["conv_input", "convInput"])
                    .and_then(|x| x.as_str())
                    .and_then(|id| self.inputs.get(&format!("{ext_id}/{id}")).cloned())
                    .filter(|s| !s.trim().is_empty());
                let segs = line_segments(&target, &widget.style,
                                         npc_sel.as_deref(), conv_sel.as_deref());
                if std::env::var("CF_DEBUG_RECTS").is_ok() {
                    eprintln!("lines {} {} segments={}", ext_id, widget.id, segs.len());
                }
                if segs.is_empty() {
                    let msg = if loading { "loading\u{2026}" } else { "(no segments)" };
                    p.text(area.min, egui::Align2::LEFT_TOP, msg,
                           sans(10.0), TEXT_SECONDARY);
                } else {
                    let mut min = (f32::INFINITY, f32::INFINITY);
                    let mut max = (f32::NEG_INFINITY, f32::NEG_INFINITY);
                    for seg in &segs {
                        for point in [seg.a, seg.b] {
                            min.0 = min.0.min(point.0);
                            min.1 = min.1.min(point.1);
                            max.0 = max.0.max(point.0);
                            max.1 = max.1.max(point.1);
                        }
                    }
                    let pad = 8.0f32;
                    let box_w = (max.0 - min.0).max(1.0);
                    let box_h = (max.1 - min.1).max(1.0);
                    let scale = ((area.width() - 2.0 * pad) / box_w)
                        .min((area.height() - 2.0 * pad) / box_h)
                        .max(0.01);
                    let ox = area.min.x + pad - min.0 * scale;
                    let oy = area.min.y + pad - min.1 * scale;
                    let clip = p.with_clip_rect(area);
                    for seg in &segs {
                        let a = egui::pos2(ox + seg.a.0 * scale, oy + seg.a.1 * scale);
                        let b = egui::pos2(ox + seg.b.0 * scale, oy + seg.b.1 * scale);
                        clip.line_segment([a, b],
                            egui::Stroke::new(seg.width.max(0.5), seg.color));
                    }
                }
                y + area.height()
            }
            "data_table" => {
                let st = BoxStyle::parse(&widget.style);
                if !widget.action.is_empty() {
                    self.ensure_value(ext, &widget.action, widget.poll_interval_ms);
                }
                let val = self.value_of(&ext.id, &widget.action)
                    .and_then(|s| s.value.clone());
                let mut rows = val.as_ref()
                    .and_then(|v| data_array(v, &widget.data_key, &widget.style))
                    .unwrap_or_default();
                // Search field above the table (`filter_input`): the
                // web re-renders filtered on every keystroke.
                let filter_query = if widget.filter_input.is_empty() {
                    String::new()
                } else {
                    self.inputs.get(&format!("{}/{}", ext.id,
                                             widget.filter_input))
                        .cloned().unwrap_or_default()
                };
                rows = filter_data_rows(rows, &filter_query);
                // Sortable static headers cycle a state input; honor it
                // here like tiles does, or the header buttons are dead.
                // Header state wins once clicked; `sort_by` is the
                // web's initial sort (sorted desc) until then.
                let sort_spec: Option<String> =
                    sty_val(&widget.style, &["sort_by_input", "sortByInput"])
                        .and_then(|x| x.as_str())
                        .and_then(|inp| self.inputs
                            .get(&format!("{}/state/{inp}", ext.id)).cloned())
                        .filter(|s| !s.is_empty() && s != "0")
                        .or_else(|| sty_val(&widget.style,
                                            &["sort_by", "sortBy"])
                            .and_then(|x| x.as_str())
                            .map(|s| s.to_string()));
                if let Some(spec) = &sort_spec {
                    sort_data_rows(&mut rows, spec);
                }
                let spec = sty_val(&widget.style, &["table_columns", "tableColumns"])
                    .and_then(|x| x.as_array()).cloned().unwrap_or_default();
                if spec.is_empty() {
                    p.text(inner.min, egui::Align2::LEFT_TOP, "(no columns)",
                           sans(10.0), TEXT_SECONDARY);
                    return inner.min.y;
                }
                // Group by name with counter + summed metrics (web
                // groupProcesses); click a multi row to expand its
                // children, kill on a group ends every member.
                let row_group = table_group_spec(&widget.style, &spec, &rows);
                let row_group_by = row_group.as_ref()
                    .map(|(g, _)| g.clone()).unwrap_or_default();
                if let Some((group_by, sum_fields)) = &row_group {
                    let inputs = &self.inputs;
                    let ext_id_g = ext.id.clone();
                    let widget_id_g = widget.id.clone();
                    rows = group_data_rows(
                        rows, group_by, sum_fields,
                        sort_spec.as_deref(),
                        &|key| inputs.get(&format!(
                            "{ext_id_g}/state/group_expanded:{widget_id_g}:{key}"))
                            .map(|v| v == "1").unwrap_or(false));
                }
                let weights: Vec<f32> = spec.iter()
                    .map(|col| col.get("width").and_then(parse_f32_value).unwrap_or(1.0))
                    .collect();
                let total: f32 = weights.iter().sum::<f32>().max(0.01);
                let row_h = sty_val(&widget.style, &["row_height", "rowHeight"])
                    .and_then(parse_f32_value)
                    .or(st.line_height).unwrap_or(18.0);
                let header_h = sty_val(&widget.style, &["header_height", "headerHeight"])
                    .and_then(parse_f32_value).unwrap_or(row_h);
                if std::env::var("CF_DEBUG_RECTS").is_ok() {
                    let probe_font = sans(st.font_size.unwrap_or(11.0));
                    let line = ui.ctx().fonts(|fonts| fonts.row_height(&probe_font));
                    eprintln!("data_table_line {} {} {}", ext.id, widget.id, line);
                }
                let font = sans(st.font_size.unwrap_or(11.0));
                let header_bg = sty_val(&widget.style, &["header_bg", "headerBg"])
                    .and_then(|x| x.as_str()).and_then(parse_css_color_loose)
                    .unwrap_or(egui::Color32::TRANSPARENT);
                let alt_bg = sty_val(&widget.style, &["row_alt_bg", "rowAltBg"])
                    .and_then(|x| x.as_str()).and_then(parse_css_color_loose)
                    .unwrap_or(egui::Color32::TRANSPARENT);
                let cell_pad = sty_val(&widget.style, &["cell_padding", "cellPadding"])
                    .and_then(parse_f32_value).unwrap_or(3.0);
                // header_height 0: a static header row already paints
                // above this table; do not paint a second one.
                let mut y = inner.min.y;
                if header_h > 0.0 {
                    if header_bg.a() > 0 {
                        p.rect_filled(egui::Rect::from_min_size(
                            inner.min, egui::vec2(inner.width(), header_h)),
                            0.0, header_bg);
                    }
                    let hy = inner.min.y + ((header_h - row_h) * 0.5).max(0.0);
                    let mut offset = inner.min.x;
                    for (index, col) in spec.iter().enumerate() {
                        let label = col.get("label").and_then(|x| x.as_str())
                            .unwrap_or("");
                        let cell_w = inner.width() * weights[index] / total;
                        let text = fit_text(p, label, &mono(10.0),
                                            (cell_w - 6.0).max(4.0));
                        p.text(egui::pos2(offset, hy), egui::Align2::LEFT_TOP,
                               text, mono(10.0), TEXT_SECONDARY);
                        offset += cell_w;
                    }
                    y = inner.min.y + header_h;
                    p.line_segment([egui::pos2(inner.min.x, y - 2.0),
                                    egui::pos2(inner.max.x, y - 2.0)],
                                   egui::Stroke::new(1.0,
                                       alpha(BORDER_COLOR, 160)));
                }
                let group_field = sty_val(&widget.style, &["group_field", "groupField"])
                    .and_then(|x| x.as_str()).unwrap_or("");
                let muted_field = sty_val(&widget.style, &["row_muted_field", "rowMutedField"])
                    .and_then(|x| x.as_str()).unwrap_or("");
                let muted_color = sty_val(&widget.style, &["row_muted_color", "rowMutedColor"])
                    .and_then(|x| x.as_str()).and_then(parse_css_color_loose)
                    .unwrap_or_else(|| alpha(TEXT_PRIMARY, 130));
                let group_h = sty_val(&widget.style, &["group_height", "groupHeight"])
                    .and_then(parse_f32_value).unwrap_or(row_h + 6.0);
                let group_bg = sty_val(&widget.style, &["group_bg", "groupBg"])
                    .and_then(|x| x.as_str()).and_then(parse_css_color_loose)
                    .unwrap_or_else(|| alpha(ACCENT_CYAN, 15));
                let mut last_group = String::new();
                for (row_index, item) in rows.iter().enumerate() {
                    if y + row_h > inner.max.y + 1.0 { break; }
                    if !group_field.is_empty() {
                        let group = resolve_path(item, group_field).map(scalar_text)
                            .unwrap_or_default();
                        if group != last_group {
                            let gr = egui::Rect::from_min_size(
                                egui::pos2(inner.min.x, y),
                                egui::vec2(inner.width(), group_h));
                            p.rect_filled(gr, 0.0, group_bg);
                            p.text(egui::pos2(gr.min.x + 4.0, gr.center().y),
                                   egui::Align2::LEFT_CENTER, &group,
                                   egui::FontId::new(10.0,
                                       egui::FontFamily::Name("bold".into())),
                                   TEXT_PRIMARY);
                            y += group_h;
                            last_group = group;
                            if y + row_h > inner.max.y + 1.0 { break; }
                        }
                    }
                    let row_rect = egui::Rect::from_min_size(
                        egui::pos2(inner.min.x, y), egui::vec2(inner.width(), row_h));
                    if row_index % 2 == 1 && alt_bg.a() > 0 {
                        p.rect_filled(row_rect, 0.0, alt_bg);
                    }
                    let is_multi_group = item.get("_count")
                        .and_then(|v| v.as_u64()).unwrap_or(1) > 1
                        && item.get("_child").and_then(|v| v.as_bool())
                            != Some(true);
                    let row_resp = if widget.item_action.is_empty()
                        && !is_multi_group {
                        None
                    } else {
                        let resp = ui.interact(
                            row_rect,
                            ui.id().with(("dt-row", ext.id.as_str(), &widget.id, row_index)),
                            egui::Sense::click());
                        if resp.hovered() {
                            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                        }
                        Some(resp)
                    };
                    let mut x = inner.min.x;
                    let mut cell_clicked = false;
                    for (index, col) in spec.iter().enumerate() {
                        let field = col.get("field").and_then(|x| x.as_str()).unwrap_or("");
                        let cell_w = inner.width() * weights[index] / total;
                        if std::env::var("CF_DEBUG_CELLS").is_ok() {
                            eprintln!("data_cell {} {} {} {} {} {} {} {} {}",
                                      ext.id, widget.id, row_index, index,
                                      x, y, cell_w, row_h, field);
                        }
                        let value = resolve_path(item, field).cloned()
                            .unwrap_or(serde_json::Value::Null);
                        let text = scalar_text(&value);
                        // Column format from the web template
                        // (`{:.1}%`, `{:bytes_rate}`, glyph literals).
                        let col_format = col.get("format")
                            .and_then(|v| v.as_str()).unwrap_or("");
                        let mut display = format_table_cell(&value, col_format);
                        let mut text_color = st.color.unwrap_or(TEXT_PRIMARY);
                        if let Some(map) = col.get("value_map").and_then(|m| m.as_object()) {
                            let lookup = [text.clone(), text.to_lowercase()];
                            if let Some(entry) = lookup.iter().find_map(|k| map.get(k)) {
                                if let Some(label) = entry.get("label").and_then(|x| x.as_str()) {
                                    display = label.to_string();
                                }
                                if let Some(color) = entry.get("color").and_then(|x| x.as_str())
                                        .and_then(parse_css_color_loose) {
                                    text_color = color;
                                }
                            }
                        }
                        // Group counter / child index on the group
                        // field's text column (web `name (3)`, `name #1`).
                        if field == row_group_by && !row_group_by.is_empty()
                            && col.get("icon_action").is_none() {
                            let count = item.get("_count")
                                .and_then(|v| v.as_u64()).unwrap_or(1);
                            if item.get("_child")
                                .and_then(|v| v.as_bool()) == Some(true) {
                                let idx = item.get("_index")
                                    .and_then(|v| v.as_u64()).unwrap_or(1);
                                display = format!("{display} #{idx}");
                            } else if count > 1 {
                                // Only paint the expand arrow the web
                                // template paints (converter flag); a
                                // bare `name (4)` row has none.
                                let glyph = sty_val(&widget.style,
                                    &["group_expand_glyph"])
                                    .and_then(|v| v.as_bool())
                                    .unwrap_or(true);
                                if glyph {
                                    let expanded = self.inputs.get(&format!(
                                        "{}/state/group_expanded:{}:{}",
                                        ext.id, widget.id, text))
                                        .map(|v| v == "1").unwrap_or(false);
                                    display = format!("{} {display} ({count})",
                                        if expanded { "\u{25be}" }
                                        else { "\u{25b8}" });
                                } else {
                                    display = format!("{display} ({count})");
                                }
                            }
                        }
                        let pad_left = col.get("padding_left")
                            .and_then(parse_f32_value).unwrap_or(0.0);
                        let mut text_x = x + pad_left;
                        if field == row_group_by
                            && sty_val(&widget.style,
                                       &["group_expand_glyph"])
                                .and_then(|v| v.as_bool()).unwrap_or(true)
                            && item.get("_child")
                                .and_then(|v| v.as_bool()) == Some(true) {
                            text_x += 12.0;
                        }
                        let icon_field = col.get("icon_field")
                            .and_then(|v| v.as_str()).unwrap_or("");
                        let icon_action = col.get("icon_action")
                            .and_then(|v| v.as_str()).unwrap_or("");
                        if !icon_action.is_empty() {
                            // Per-row icon fetched by action
                            // (`get_process_icon({pid})` -> data URL),
                            // cached per item like the web's lazy load.
                            display.clear();
                            // Group rows carry no pid: the icon comes
                            // from the first member, cached by the
                            // icon_key value (name) like the web.
                            let icon_item = item.get("_members")
                                .and_then(|m| m.as_array())
                                .and_then(|m| m.first()).unwrap_or(item);
                            let body = expand_data_templates(
                                col.get("icon_payload")
                                    .unwrap_or(&serde_json::Value::Null),
                                Some(icon_item), None);
                            let icon_key = col.get("icon_key")
                                .and_then(|v| v.as_str()).unwrap_or("");
                            let icon_name = if icon_key.is_empty() {
                                text.clone()
                            } else {
                                resolve_path(item, icon_key)
                                    .map(scalar_text).unwrap_or_default()
                            };
                            let cache_key = if icon_key.is_empty() {
                                format!("{}\0{}\0{}", ext.id, icon_action, body)
                            } else {
                                format!("{}\0{}\0key:{icon_name}",
                                        ext.id, icon_action)
                            };
                            if !self.item_images.contains_key(&cache_key) {
                                self.item_images
                                    .insert(cache_key.clone(), None);
                                if self.connected {
                                    let _ = self.act_tx.send(ActCmd::Run {
                                        ext: ext.id.clone(),
                                        action: icon_action.to_string(),
                                        body: Some(body.clone()),
                                        label: icon_action.to_string(),
                                        show_result: false,
                                        input_key: Some(format!(
                                            "itemimg:{cache_key}")),
                                    });
                                }
                            }
                            let url = self.item_images.get(&cache_key)
                                .cloned().flatten().unwrap_or_default();
                            let mut tex = if url.starts_with("data:") {
                                self.data_image(&url, ui.ctx())
                            } else if url.starts_with('/') {
                                self.host_image(&url)
                            } else { None };
                            if tex.is_none() {
                                // Backend icon is Windows-only; on
                                // Linux resolve the freedesktop icon
                                // locally (procicon), cached per name.
                                let pid = body.get("pid")
                                    .and_then(|v| v.as_u64())
                                    .or_else(|| icon_item.get("pid")
                                        .and_then(|v| v.as_u64()));
                                tex = self.local_process_icon(
                                    ui.ctx(), pid, &icon_name);
                            }
                            let icon_rect = egui::Rect::from_min_size(
                                egui::pos2(x + pad_left.max(2.0),
                                           y + ((row_h - 16.0) * 0.5).max(0.0)),
                                egui::vec2(16.0, 16.0));
                            if let Some(tex) = tex {
                                p.image(tex.id(), icon_rect,
                                    egui::Rect::from_min_max(egui::pos2(0.0, 0.0),
                                                             egui::pos2(1.0, 1.0)),
                                    egui::Color32::WHITE);
                            } else {
                                if col.get("icon_fallback")
                                    .and_then(|v| v.as_str())
                                    == Some("process_emoji") {
                                    // Same category emoji the web
                                    // paints while no exe icon exists,
                                    // in colour like the web.
                                    self.draw_rich_text(
                                        ui, p, icon_rect.center(),
                                        egui::Align2::CENTER_CENTER,
                                        process_emoji(&icon_name),
                                        sans(process_emoji_px(
                                            col.get("font_size")
                                                .and_then(parse_f32_value))
                                            / 1.3),
                                        egui::Color32::WHITE);
                                } else {
                                    // Never a blank cell: initial-letter
                                    // tile in a stable per-name colour.
                                    let (bg, initial) =
                                        initial_tile(&icon_name);
                                    p.rect_filled(icon_rect, 3.0, bg);
                                    p.text(icon_rect.center(),
                                           egui::Align2::CENTER_CENTER,
                                           initial, sans(10.0),
                                           egui::Color32::WHITE);
                                }
                            }
                        } else if !icon_field.is_empty() {
                            let url = resolve_path(item, icon_field).map(scalar_text)
                                .unwrap_or_default();
                            let tex = if url.starts_with("data:") {
                                self.data_image(&url, ui.ctx())
                            } else if url.starts_with('/') {
                                self.host_image(&url)
                            } else { None };
                            if let Some(tex) = tex {
                                let icon_rect = egui::Rect::from_min_size(
                                    egui::pos2(x, y), egui::vec2(16.0, 16.0));
                                p.image(tex.id(), icon_rect,
                                    egui::Rect::from_min_max(egui::pos2(0.0, 0.0),
                                                             egui::pos2(1.0, 1.0)),
                                    egui::Color32::WHITE);
                                text_x += 22.0;
                            }
                        }
                        let cell_font = col.get("font_size").and_then(parse_f32_value)
                            .map(sans).unwrap_or_else(|| font.clone());
                        let cell_color = col.get("color").and_then(|v| v.as_str())
                            .and_then(parse_css_color).unwrap_or(text_color);
                        let fitted = fit_text(p, &display, &cell_font,
                                              (cell_w - 6.0 - (text_x - x)).max(4.0));
                        if col.get("pill").and_then(|v| v.as_bool()).unwrap_or(false) {
                            let text_w = p.layout_no_wrap(fitted.clone(), cell_font.clone(),
                                                         cell_color).size().x;
                            let pill = egui::Rect::from_min_size(
                                egui::pos2(text_x, y + 1.0),
                                egui::vec2((text_w + 10.0).min(cell_w - 6.0).max(4.0),
                                           (row_h - 4.0).max(4.0)));
                            p.rect_filled(pill, 4.0, alpha(cell_color, 28));
                            p.rect_stroke(pill, 4.0,
                                egui::Stroke::new(1.0, alpha(cell_color, 120)),
                                egui::StrokeKind::Inside);
                        }
                        let muted = !muted_field.is_empty()
                            && resolve_path(item, muted_field).map(json_truthy)
                                .map(|on| !on).unwrap_or(false);
                        // Glyph action button skin (web kill `✕`:
                        // red wash + border, 22px box): paint the
                        // box the column carries, glyph centred.
                        let cell_bg = col.get("bg").and_then(|v| v.as_str())
                            .and_then(parse_css_color_loose);
                        let cell_border = col.get("border")
                            .and_then(|v| v.as_str())
                            .and_then(parse_css_color_loose);
                        if col.get("action").is_some()
                            && (cell_bg.is_some() || cell_border.is_some()) {
                            let box_size = (row_h - 2.0).min(22.0).max(12.0);
                            let box_rect = egui::Rect::from_min_size(
                                egui::pos2(x + ((cell_w - box_size) * 0.5)
                                               .max(0.0),
                                           y + ((row_h - box_size) * 0.5)
                                               .max(0.0)),
                                egui::vec2(box_size, box_size));
                            let radius = col.get("radius")
                                .and_then(parse_f32_value).unwrap_or(3.0);
                            if let Some(bg) = cell_bg {
                                p.rect_filled(box_rect, radius, bg);
                            }
                            if let Some(border) = cell_border {
                                p.rect_stroke(box_rect, radius,
                                    egui::Stroke::new(1.0, border),
                                    egui::StrokeKind::Inside);
                            }
                            p.text(box_rect.center(),
                                   egui::Align2::CENTER_CENTER, fitted,
                                   cell_font,
                                   if muted { muted_color } else { cell_color });
                        } else {
                            // Web td vertical-align: middle.
                            let text_y = y + ((row_h
                                - cell_font.size * 1.3) * 0.5).max(0.0);
                            p.text(egui::pos2(text_x, text_y),
                                   egui::Align2::LEFT_TOP, fitted,
                                   cell_font,
                                   if muted { muted_color } else { cell_color });
                        }
                        // Per-row action button cell (kill `✕`): only
                        // this cell is clickable, with the native
                        // confirmation the web asks before ending.
                        let cell_action = col.get("action")
                            .and_then(|v| v.as_str()).unwrap_or("");
                        if !cell_action.is_empty() {
                            let cell_rect = egui::Rect::from_min_size(
                                egui::pos2(x, y), egui::vec2(cell_w, row_h));
                            let resp = ui.interact(
                                cell_rect,
                                ui.id().with(("dt-cell", ext.id.as_str(),
                                              &widget.id, row_index, index)),
                                egui::Sense::click());
                            if resp.hovered() {
                                ui.ctx().set_cursor_icon(
                                    egui::CursorIcon::PointingHand);
                                p.rect_filled(cell_rect, 3.0,
                                              alpha(ACCENT_RED, 28));
                            }
                            if resp.clicked() {
                                cell_clicked = true;
                                let confirm = col.get("confirm")
                                    .and_then(|v| v.as_str()).unwrap_or("");
                                // Group row: act on every member
                                // (web killGroupProcesses), one
                                // confirmation for the batch.
                                let members: Vec<serde_json::Value> =
                                    item.get("_members")
                                        .and_then(|m| m.as_array())
                                        .filter(|m| m.len() > 1)
                                        .cloned().unwrap_or_default();
                                if members.is_empty() {
                                    let body = expand_data_templates(
                                        col.get("payload")
                                            .unwrap_or(&serde_json::Value::Null),
                                        Some(item), None);
                                    if confirm.is_empty() {
                                        self.run_action(
                                            &ext.id, cell_action, Some(body),
                                            cell_action, false, None);
                                    } else {
                                        self.confirm_run = Some(ConfirmRun {
                                            ext_id: ext.id.clone(),
                                            action: cell_action.to_string(),
                                            body,
                                            label: cell_action.to_string(),
                                            prompt: apply_item_template(
                                                confirm, item),
                                        });
                                    }
                                } else {
                                    let bodies: Vec<serde_json::Value> =
                                        members.iter().map(|m| {
                                            expand_data_templates(
                                                col.get("payload")
                                                    .unwrap_or(&serde_json::Value::Null),
                                                Some(m), None)
                                        }).collect();
                                    if confirm.is_empty() {
                                        for body in bodies {
                                            self.run_action(
                                                &ext.id, cell_action,
                                                Some(body), cell_action,
                                                false, None);
                                        }
                                    } else {
                                        let name = resolve_path(
                                            item, &row_group_by)
                                            .map(scalar_text)
                                            .unwrap_or_default();
                                        self.confirm_run = Some(ConfirmRun {
                                            ext_id: ext.id.clone(),
                                            action: cell_action.to_string(),
                                            body: serde_json::Value::Array(
                                                bodies),
                                            label: cell_action.to_string(),
                                            prompt: format!(
                                                "End all {} instances of {name}?",
                                                members.len()),
                                        });
                                    }
                                }
                            }
                        }
                        x += cell_w;
                    }
                    if let Some(resp) = row_resp {
                        if resp.clicked() && !cell_clicked && is_multi_group {
                            let key_name = resolve_path(item, &row_group_by)
                                .map(scalar_text).unwrap_or_default();
                            let skey = format!(
                                "{}/state/group_expanded:{}:{}",
                                ext.id, widget.id, key_name);
                            let cur = self.inputs.get(&skey)
                                .map(|v| v == "1").unwrap_or(false);
                            self.inputs.insert(skey,
                                if cur { "0".into() } else { "1".into() });
                        } else if resp.clicked() && !cell_clicked
                            && !widget.item_action.is_empty() {
                            let mut body = serde_json::Map::new();
                            if let Some(map) = widget.item_payload.as_object() {
                                for (key, template) in map {
                                    let value = match template {
                                        serde_json::Value::String(text) =>
                                            apply_item_value_template(text, item),
                                        other => other.clone(),
                                    };
                                    body.insert(key.clone(), value);
                                }
                            }
                            self.run_action(&ext.id, &widget.item_action,
                                            Some(serde_json::Value::Object(body)),
                                            &widget.item_action, widget.show_result, None);
                        }
                    }
                    y += row_h;
                }
                y
            }
            "chart" => {
                // Web chart-container is height:100%; a grow chart
                // fills its cell instead of a fixed 64px strip
                // floating in a tall grid cell (system_monitor).
                let bs0 = BoxStyle::parse(&widget.style);
                let avail_h = (inner.max.y - y).max(30.0);
                let chart_h = if bs0.grow > 0.0 {
                    avail_h
                } else if let Some(h) = bs0.height {
                    h.resolve(avail_h).clamp(30.0, avail_h)
                } else {
                    64.0f32.min(avail_h)
                };
                let chart = egui::Rect::from_min_size(
                    egui::pos2(inner.min.x, y),
                    egui::vec2(inner.width(), chart_h));
                let bs = BoxStyle::parse(&widget.style);
                let color = bs.color.unwrap_or(ACCENT_BLUE);
                let key = format!("{ext_id}\0{}", widget.action);
                // Web drawMiniChart grid: 5 horizontal, 7 vertical
                // lines at rgba(255,255,255,0.1).
                let grid = egui::Stroke::new(1.0_f32,
                    egui::Color32::from_rgba_unmultiplied(255, 255, 255, 26));
                for i in 0..=4 {
                    let gy = chart.min.y + chart.height() * i as f32 / 4.0;
                    p.line_segment([egui::pos2(chart.min.x, gy),
                                    egui::pos2(chart.max.x, gy)], grid);
                }
                for i in 0..=6 {
                    let gx = chart.min.x + chart.width() * i as f32 / 6.0;
                    p.line_segment([egui::pos2(gx, chart.min.y),
                                    egui::pos2(gx, chart.max.y)], grid);
                }
                if let Some(hist) = self.chart_hist.get(&key) {
                    if hist.len() > 1 {
                        // Web history is right-anchored in 30 slots
                        // (stepX = w/29), never stretched full width.
                        let start = 30usize.saturating_sub(hist.len());
                        let pts: Vec<egui::Pos2> = hist.iter().enumerate()
                            .map(|(i, v)| egui::pos2(
                                chart.min.x + chart.width()
                                    * (start + i) as f32 / 29.0,
                                chart.max.y
                                    - (v.clamp(0.0, 100.0) / 100.0)
                                        * chart.height()))
                            .collect();
                        // Area fill under the line, like the web
                        // mini-chart, so a flat history still reads
                        // as a chart instead of a stray rule.
                        let mut mesh = egui::Mesh::default();
                        for pt in &pts {
                            // Web gradient: color+66 at top to
                            // transparent at the baseline.
                            let t = ((pt.y - chart.min.y)
                                / chart.height().max(1.0)).clamp(0.0, 1.0);
                            mesh.colored_vertex(*pt,
                                alpha(color, (102.0 * (1.0 - t)) as u8));
                            mesh.colored_vertex(
                                egui::pos2(pt.x, chart.max.y),
                                alpha(color, 0));
                        }
                        for i in 0..pts.len().saturating_sub(1) {
                            let a = (i * 2) as u32;
                            mesh.add_triangle(a, a + 1, a + 2);
                            mesh.add_triangle(a + 1, a + 3, a + 2);
                        }
                        p.add(egui::Shape::mesh(mesh));
                        for w in pts.windows(2) {
                            p.line_segment([w[0], w[1]],
                                           egui::Stroke::new(2.0_f32, color));
                        }
                    }
                }
                let text = match &value {
                    Some(v) => chart_value_text(v, &widget.format),
                    None => "--".to_string(),
                };
                let vfs = bs.font_size.unwrap_or(16.0);
                if std::env::var("CF_DEBUG_TEXT").is_ok() {
                    eprintln!("chart {} action={} text={} hist={}", widget.id,
                              widget.action, text,
                              self.chart_hist.get(&key).map(|h| h.len()).unwrap_or(0));
                }
                let label = fit_text(p, &text, &mono(vfs), chart.width() - 4.0);
                p.text(chart.center(), egui::Align2::CENTER_CENTER,
                       &label, mono(vfs), ACCENT_CYAN);
                y + chart_h
            }
            "terminal" => {
                let text = match &value {
                    Some(serde_json::Value::String(s)) => s.clone(),
                    Some(v) => format_action_value(v),
                    None => if loading {
                        "waiting for data...".to_string()
                    } else {
                        String::new()
                    },
                };
                let lines: Vec<String> = text.lines()
                    .map(|l| fit_line_raw(p, l, &mono(11.0), inner.width()))
                    .collect();
                let max_lines = (((inner.max.y - y) / 16.0) as usize)
                    .clamp(1, 12);
                let start = lines.len().saturating_sub(max_lines);
                let mut yy = y;
                for line in &lines[start..] {
                    p.text(egui::pos2(inner.min.x, yy),
                           egui::Align2::LEFT_TOP, line,
                           mono(11.0), ACCENT_GREEN);
                    yy += 16.0;
                }
                yy.max(y + 16.0)
            }
            "tiles" | "cards" => self.paint_tiles(
                ui, p, ext_id, inner, y, widget, value.as_ref(),
                error.as_deref(), loading),
            "chips" | "tags" => {
                let items = value.as_ref()
                    .and_then(|v| data_array(v, &widget.data_key, &widget.style))
                    .unwrap_or_default();
                if items.is_empty() {
                    p.text(egui::pos2(inner.min.x, y), egui::Align2::LEFT_TOP,
                           if value.is_some() { "(no items yet)" } else if loading {
                               "loading\u{2026}"
                           } else { "(no data)" },
                           mono(11.0), TEXT_SECONDARY);
                    return y + 20.0;
                }
                let mut tx = inner.min.x;
                let mut ty = y;
                let h = 20.0;
                let font = sans(10.5);
                let st = BoxStyle::parse(&widget.style);
                let color = st.color.unwrap_or(ACCENT_CYAN);
                for it in items.iter() {
                    let txt = match it {
                        serde_json::Value::Object(o) => {
                            ["label", "title", "name", "value"].iter()
                                .find_map(|k| o.get(*k)).map(scalar_text)
                                .unwrap_or_else(|| scalar_text(it))
                        }
                        _ => scalar_text(it),
                    };
                    if txt.trim().is_empty() { continue; }
                    let w = (text_width(p, &txt, font.clone(), 0.0) + 16.0)
                        .min(inner.width());
                    if tx + w > inner.max.x + 0.5 && tx > inner.min.x {
                        tx = inner.min.x;
                        ty += h + 4.0;
                    }
                    if ty + h > inner.max.y + 0.5 { break; }
                    let r = egui::Rect::from_min_size(egui::pos2(tx, ty),
                                                      egui::vec2(w, h));
                    p.rect_filled(r, 10.0, alpha(color, 22));
                    p.rect_stroke(r, 10.0, egui::Stroke::new(1.0, alpha(color, 100)),
                                  egui::StrokeKind::Inside);
                    p.text(r.center(), egui::Align2::CENTER_CENTER,
                           fit_text(p, &txt, &font, w - 8.0), font.clone(), color);
                    tx += w + 5.0;
                }
                ty + h + 2.0
            }
            "progress" => {
                let obj = value.as_ref()
                    .and_then(|v| v.as_object()).cloned()
                    .unwrap_or_default();
                let num = |k: &str| obj.get(k).and_then(scalar_f32).unwrap_or(0.0);
                let progress = num("progress");
                let total = num("total");
                let status = obj.get("status").and_then(|s| s.as_str())
                    .unwrap_or(if loading { "" } else { "idle" });
                let current = obj.get("current").and_then(|s| s.as_str())
                    .unwrap_or("");
                let error_txt = obj.get("error").and_then(|s| s.as_str()).unwrap_or("");
                let frac = if total > 0.0 {
                    (progress / total).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                // .widget-progress-wrap / bar / fill
                let bar = egui::Rect::from_min_size(
                    egui::pos2(inner.min.x, y),
                    egui::vec2(inner.width(), 8.0));
                p.rect_filled(bar, 4.0, BG_PRIMARY);
                p.rect_stroke(bar, 4.0,
                              egui::Stroke::new(1.0_f32, BORDER_COLOR),
                              egui::StrokeKind::Inside);
                if frac > 0.0 {
                    let fill = egui::Rect::from_min_size(
                        bar.min, egui::vec2((bar.width() - 2.0).max(0.0) * frac, 6.0));
                    p.rect_filled(fill.translate(egui::vec2(1.0, 1.0)), 3.0, ACCENT_CYAN);
                }
                // .widget-progress-info: status text, 10px mono centered
                let (label, color) = if status == "completed" {
                    (format!("Done! {:.0} track{}", total,
                             if total == 1.0 { "" } else { "s" }), ACCENT_GREEN)
                } else if status == "error" {
                    (if error_txt.is_empty() { "Error".to_string() }
                     else { error_txt.to_string() }, ACCENT_RED)
                } else if status == "idle" || status.is_empty() {
                    (if total > 0.0 { format!("{progress:.0} / {total:.0}") }
                     else { "Ready".to_string() }, TEXT_MUTED)
                } else if total > 0.0 {
                    (format!("{progress:.0} / {total:.0}"), ACCENT_CYAN)
                } else {
                    ("...".to_string(), ACCENT_CYAN)
                };
                let label = fit_text(p, &label, &mono(10.0), inner.width());
                p.text(egui::pos2(inner.center().x, y + 11.0),
                       egui::Align2::CENTER_TOP, &label,
                       mono(10.0), color);
                let mut below = y + 25.0;
                if !current.is_empty() {
                    let cur = fit_text(p, current, &mono(10.0), inner.width());
                    p.text(egui::pos2(inner.center().x, below - 1.0),
                           egui::Align2::CENTER_TOP, &cur,
                           mono(10.0), TEXT_SECONDARY);
                    below += 14.0;
                }
                below
            }
            // text and anything unknown: scalar big, object as rows.
            _ => {
                if value.is_none() && widget.action.is_empty() {
                    let txt = if widget.label.is_empty() { &widget.placeholder } else { &widget.label };
                    if !txt.is_empty() {
                        let st = BoxStyle::parse(&widget.style);
                        let fs = st.font_size.unwrap_or(12.0);
                        let mut font = if st.mono.unwrap_or(false) { mono(fs) } else { sans(fs) };
                if st.bold {
                    font = egui::FontId::new(fs, egui::FontFamily::Name("bold".into()));
                }
                        let col = st.color.unwrap_or(TEXT_SECONDARY);
                        let step = st.line_height.unwrap_or(fs * 1.5);
                        let max_lines = ((inner.max.y - y) / step).floor().max(1.0) as usize;
                        let mut yy = y;
                        for line in wrap_text_px(p, txt, &font, inner.width(), max_lines) {
                            p.text(egui::pos2(inner.min.x, yy), egui::Align2::LEFT_TOP,
                                   &line, font.clone(), col);
                            yy += step;
                        }
                        return yy + 2.0;
                    }
                }
                match &value {
                    None => self.paint_value_placeholder(
                        p, inner, y, loading, error.as_deref()),
                    Some(serde_json::Value::Object(obj)) => {
                        if let Some(text) = obj.get("text")
                            .or_else(|| obj.get("label"))
                            .and_then(|t| t.as_str()) {
                            let font = mono(16.0);
                            let max_lines = (((inner.max.y - y) / 19.0)
                                .floor() as usize).clamp(1, 4);
                            let mut yy = y;
                            for line in wrap_text_px(p, text, &font,
                                                     inner.width(), max_lines) {
                                p.text(egui::pos2(inner.min.x, yy),
                                       egui::Align2::LEFT_TOP, &line,
                                       font.clone(), ACCENT_CYAN);
                                yy += 19.0;
                            }
                            return yy + 4.0;
                        }
                        if obj.is_empty() {
                            p.text(egui::pos2(inner.min.x, y),
                                   egui::Align2::LEFT_TOP,
                                   "(no data yet)",
                                   mono(12.0), TEXT_SECONDARY);
                            return y + 20.0;
                        }
                        let rows: Vec<(String, String)> = obj.iter()
                            .map(|(k, v)| (k.clone(), scalar_text(v)))
                            .collect();
                        paint_kv_rows(p, inner, y, &rows,
                                      mono(10.5), mono(10.5), 18.0, 14.0,
                                      false)
                    }
                    Some(serde_json::Value::Array(_)) => {
                        // A list value in a text widget: rows, not JSON.
                        // An empty list (nothing created yet) is a
                        // state to say, not a blank card.
                        let rows = list_rows(value.as_ref());
                        if rows.is_empty() {
                            p.text(egui::pos2(inner.min.x, y),
                                   egui::Align2::LEFT_TOP,
                                   "(no items yet)",
                                   mono(12.0), TEXT_SECONDARY);
                            return y + 20.0;
                        }
                        paint_kv_rows(p, inner, y, &rows,
                                      mono(10.5), mono(10.5), 18.0, 14.0,
                                      false)
                    }
                    Some(v) => {
                        let text = scalar_text(v);
                        if text.is_empty() {
                            p.text(egui::pos2(inner.min.x, y),
                                   egui::Align2::LEFT_TOP,
                                   "(no data yet)",
                                   mono(12.0), TEXT_SECONDARY);
                            return y + 20.0;
                        }
                        // .widget-sub .widget-value: 16px cyan mono,
                        // wrapped inside the card instead of clipped.
                        let (font, step) = if text.chars().count() <= 140 {
                            (mono(16.0), 19.0)
                        } else {
                            (sans(13.0), 17.0)
                        };
                        let max_lines = (((inner.max.y - y) / step)
                            .floor() as usize).clamp(1, 6);
                        let mut yy = y;
                        for line in wrap_text_px(p, &text, &font,
                                                 inner.width(), max_lines) {
                            p.text(egui::pos2(inner.min.x, yy),
                                   egui::Align2::LEFT_TOP, &line,
                                   font.clone(), ACCENT_CYAN);
                            yy += step;
                        }
                        yy + 2.0
                    }
                }
            }
        }
    }

    fn paint_value_placeholder(&self, p: &egui::Painter, inner: egui::Rect,
                               y: f32, loading: bool,
                               error: Option<&str>) -> f32 {
        if let Some(err) = error {
            let mut yy = y;
            let font = mono(10.5);
            let max_lines = (((inner.max.y - y) / 14.0).floor() as usize)
                .clamp(1, 3);
            for line in wrap_text_px(p, err, &font, inner.width(), max_lines) {
                p.text(egui::pos2(inner.min.x, yy),
                       egui::Align2::LEFT_TOP, &line,
                       font.clone(), ACCENT_YELLOW);
                yy += 14.0;
            }
            yy
        } else {
            p.text(egui::pos2(inner.min.x, y),
                   egui::Align2::LEFT_TOP,
                   if loading { "loading\u{2026}" } else { "(no data)" },
                   mono(13.0), TEXT_SECONDARY);
            y + 22.0
        }
    }

    /// Form widget: fields from the manifest, initial values from the
    /// config action, Save POSTs the whole object (04-subwidget.js).
    fn paint_form(&mut self, ui: &mut egui::Ui, p: &egui::Painter,
                  inner: egui::Rect, mut y: f32, ext: &Extension,
                  widget: &WidgetDef,
                  config: Option<serde_json::Value>,
                  config_error: Option<&str>) -> f32 {
        let ext_id = &ext.id;
        let key = format!("{ext_id}/{}", widget.id);
        if !self.form_values.contains_key(&key)
            && config.is_none()
            && !widget.config_action.is_empty()
            && config_error.is_none() {
            // Config still in flight: seeding defaults now would pin
            // empty values and ignore the real config when it lands.
            p.text(egui::pos2(inner.min.x, y), egui::Align2::LEFT_TOP,
                   "loading config...", mono(11.0), TEXT_SECONDARY);
            return y + 18.0;
        }
        if !self.form_values.contains_key(&key) {
            // Web: config = data.value; tolerate a bare config object.
            let config = config.as_ref().map(|c| {
                c.get("value").filter(|v| v.is_object())
                    .cloned().unwrap_or_else(|| c.clone())
            });
            let mut obj = serde_json::Map::new();
            for field in &widget.fields {
                let initial = config.as_ref()
                    .and_then(|c| c.get(&field.id)).cloned()
                    .unwrap_or_else(|| field.default.clone());
                obj.insert(field.id.clone(), initial);
            }
            self.form_values.insert(
                key.clone(), serde_json::Value::Object(obj));
        }
        let mut values = self.form_values.get(&key).cloned()
            .unwrap_or_else(|| serde_json::json!({}));
        for field in &widget.fields {
            if y > inner.max.y - 52.0 {
                break;
            }
            p.text(egui::pos2(inner.min.x, y), egui::Align2::LEFT_TOP,
                   &field.label, mono(10.0), TEXT_SECONDARY);
            y += 15.0;
            match field.kind.as_str() {
                "checkbox" => {
                    let checked = values.get(&field.id)
                        .and_then(|v| v.as_bool()).unwrap_or(false);
                    let box_rect = egui::Rect::from_min_size(
                        egui::pos2(inner.min.x, y), egui::vec2(20.0, 20.0));
                    let resp = ui.interact(
                        box_rect,
                        egui::Id::new(format!(
                            "gen-form-{ext_id}-{}-{}", widget.id, field.id)),
                        egui::Sense::click());
                    p.rect_stroke(box_rect, 2.0,
                                  egui::Stroke::new(1.0_f32, BORDER_COLOR),
                                  egui::StrokeKind::Inside);
                    if checked {
                        feather::draw(p, "check", box_rect.center(),
                                      14.0, ACCENT_CYAN);
                    }
                    if resp.clicked() {
                        values[&field.id] =
                            serde_json::Value::Bool(!checked);
                    }
                    y += 24.0;
                }
                "select" => {
                    let current = values.get(&field.id).cloned()
                        .unwrap_or(serde_json::Value::Null);
                    let label = field.options.iter()
                        .find(|(_, v)| v == &current)
                        .map(|(l, _)| l.clone())
                        .unwrap_or_else(|| scalar_text(&current));
                    let btn = egui::Rect::from_min_size(
                        egui::pos2(inner.min.x, y),
                        egui::vec2(inner.width(), 26.0));
                    if widget_button(ui, btn, &format!("{label} \u{25be}"),
                                     &format!("gen-form-{ext_id}-{}-{}",
                                              widget.id, field.id)) {
                        // Cycle options (native select without a popup).
                        let idx = field.options.iter()
                            .position(|(_, v)| v == &current)
                            .map(|i| (i + 1) % field.options.len().max(1))
                            .unwrap_or(0);
                        if let Some((_, v)) = field.options.get(idx) {
                            values[&field.id] = v.clone();
                        }
                    }
                    y += 30.0;
                }
                _ => {
                    let rect = egui::Rect::from_min_size(
                        egui::pos2(inner.min.x, y),
                        egui::vec2(inner.width(), 26.0));
                    let mut text = values.get(&field.id)
                        .map(scalar_text).unwrap_or_default();
                    text_input(ui, rect, &mut text, "", false,
                               &format!("gen-form-text-{ext_id}-{}-{}",
                                        widget.id, field.id));
                    values[&field.id] = serde_json::Value::String(text);
                    y += 30.0;
                }
            }
        }
        self.form_values.insert(key, values.clone());
        if !widget.save_action.is_empty() && y <= inner.max.y - 26.0 {
            let btn = egui::Rect::from_min_size(
                egui::pos2(inner.min.x, y), egui::vec2(110.0, 26.0));
            if widget_button(ui, btn, "Save",
                             &format!("gen-form-save-{ext_id}-{}", widget.id)) {
                self.run_action(ext_id, &widget.save_action, Some(values),
                                "Save", false, None);
            }
            y += 26.0;
        }
        y
    }

    /// Web `autofocus`: focus the control when it first appears
    /// (and again after it disappeared, e.g. a dialog reopened),
    /// never stealing focus back while it stays visible.
    fn autofocus(&mut self, key: &str, resp: &egui::Response) {
        self.autofocus_painted.insert(key.to_string());
        if self.autofocus_seen.contains(key) {
            return;
        }
        // Memory focus, not Response::has_focus: egui also requires
        // OS window focus there, which a headless capture never has,
        // so seen would never latch and autofocus would steal focus
        // back from wherever the user clicked next.
        if resp.ctx.memory(|m| m.focused()) == Some(resp.id) {
            self.autofocus_seen.insert(key.to_string());
            return;
        }
        // Another autofocus control claimed focus last frame and is
        // still visible: web lets the last one win, do not fight it.
        if let Some((other, frame)) = &self.autofocus_last {
            if other != key && *frame + 1 == self.frames
                && self.autofocus_painted_prev.contains(other) {
                self.autofocus_seen.insert(key.to_string());
                return;
            }
        }
        // Request until focus actually lands: a request made in a
        // discarded egui pass (sizing) never takes effect, and
        // marking it seen then left the field borderless forever.
        self.autofocus_last = Some((key.to_string(), self.frames));
        resp.request_focus();
    }

    fn hover(&self, ui: &mut egui::Ui, rect: egui::Rect, id: &str) -> bool {
        ui.interact(rect, egui::Id::new(id), egui::Sense::hover()).hovered()
    }

    // ---- context menus (widget-control/03-menus-styles.js + 01-scenes.js)
    // .ctx-menu: bg-tertiary, border, radius-md, min-width 180, mono 11px;
    // item padding 8px 14px, text-secondary, hover rgba(cyan,0.08)/cyan.

    fn hidden_cards(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        if let Some(scene) = self.active() {
            for (id, pos) in &scene.widgets {
                if pos.hidden && !out.contains(id) {
                    out.push(id.clone());
                }
            }
            // Installed but not placed on this scene counts as hidden
            // (getHidden in 02-layout.js); Show places it.
            for ext in &self.extensions {
                if !scene.widgets.iter().any(|(id, _)| id == &ext.id)
                    && !out.contains(&ext.id) {
                    out.push(ext.id.clone());
                }
            }
        }
        out
    }

    fn hide_card(&mut self, ext_id: &str) {
        let active_id = self.active_scene.clone();
        if let Some(sc) = self.scenes.iter_mut().find(|s| s.id == active_id) {
            if let Some(slot) = sc.widgets.iter_mut()
                .find(|(id, _)| id == ext_id) {
                slot.1.hidden = true;
            }
        }
        self.persist_layout();
        // hideWidget: kill the process when hidden in every scene.
        let visible_somewhere = self.scenes.iter().any(|sc| {
            sc.widgets.iter().any(|(id, p)| id == ext_id && !p.hidden)
        });
        if !visible_somewhere && self.connected {
            let _ = self.cmd_tx.send(Cmd::Unload(ext_id.to_string()));
        }
        self.toast(format!("{ext_id} hidden (right-click empty space to show)"));
    }

    fn show_card(&mut self, ext_id: &str) {
        let active_id = self.active_scene.clone();
        let (gw, gh) = self.ext(ext_id)
            .map(|e| (e.grid_w.max(1), e.grid_h.max(1))).unwrap_or((2, 2));
        let mut placed = false;
        if let Some(sc) = self.scenes.iter_mut().find(|s| s.id == active_id) {
            if let Some(slot) = sc.widgets.iter_mut()
                .find(|(id, _)| id == ext_id) {
                slot.1.hidden = false;
                placed = true;
            } else {
                // First free rectangle at the manifest grid size.
                'outer: for row in 0..sc.rows {
                    for col in 0..sc.cols {
                        if col + gw > sc.cols || row + gh > sc.rows {
                            continue;
                        }
                        let cand = WidgetPos {
                            col, row, w: gw, h: gh, hidden: false };
                        let blocked = sc.widgets.iter().any(|(_, p)| {
                            !p.hidden
                                && cand.col < p.col + p.w
                                && p.col < cand.col + cand.w
                                && cand.row < p.row + p.h
                                && p.row < cand.row + cand.h
                        });
                        if !blocked {
                            sc.widgets.push((ext_id.to_string(), cand));
                            placed = true;
                            break 'outer;
                        }
                    }
                }
            }
        }
        if placed {
            self.persist_layout();
            self.toast(format!("{ext_id} shown"));
        } else {
            self.toast(format!("no free space for {ext_id} on this scene"));
        }
    }

    /// Edit widget: cycle width/height, refusing overlaps (the web edit
    /// mode drags edges; cycling reaches the same layouts).
    fn resize_card(&mut self, ext_id: &str, wider: bool) {
        let active_id = self.active_scene.clone();
        let mut message = String::new();
        if let Some(sc) = self.scenes.iter_mut().find(|s| s.id == active_id) {
            if let Some(cur) = sc.pos_of(ext_id) {
                let max_w = sc.cols.saturating_sub(cur.col).max(1);
                let max_h = sc.rows.saturating_sub(cur.row).max(1);
                let mut next = cur;
                if wider {
                    next.w = if cur.w >= max_w { 1 } else { cur.w + 1 };
                } else {
                    next.h = if cur.h >= max_h { 1 } else { cur.h + 1 };
                }
                let blocked = sc.widgets.iter().any(|(id, p)| {
                    id != ext_id && !p.hidden
                        && next.col < p.col + p.w && p.col < next.col + next.w
                        && next.row < p.row + p.h && p.row < next.row + next.h
                });
                if blocked {
                    message = format!("cannot resize {ext_id}: occupied");
                } else if let Some(slot) = sc.widgets.iter_mut()
                    .find(|(id, _)| id == ext_id) {
                    slot.1 = next;
                    message = format!("{ext_id} now {}x{}", next.w, next.h);
                }
            }
        }
        if message.starts_with("cannot") {
            self.toast(message);
        } else if !message.is_empty() {
            self.persist_layout();
            self.toast(message);
        }
    }

    fn set_scene_icon(&mut self, scene_id: &str, icon: &str) {
        if let Some(sc) = self.scenes.iter_mut().find(|s| s.id == scene_id) {
            sc.label = icon.to_string();
            sc.image = None;
        }
        self.last_local_edit = Instant::now();
        if self.connected {
            let _ = self.cmd_tx.send(Cmd::UpdateScene(
                scene_id.to_string(),
                serde_json::json!({ "label": icon, "image": null }),
                format!("scene icon: {icon}")));
        } else {
            let _ = layout::save_local(&self.scenes, &self.active_scene);
            self.toast(format!("offline: scene icon {icon} saved locally"));
        }
    }

    fn set_scene_size(&mut self, scene_id: &str, cols: usize, rows: usize) {
        if let Some(sc) = self.scenes.iter_mut().find(|s| s.id == scene_id) {
            sc.cols = cols;
            sc.rows = rows;
        }
        self.last_local_edit = Instant::now();
        if self.connected {
            let _ = self.cmd_tx.send(Cmd::UpdateScene(
                scene_id.to_string(),
                serde_json::json!({ "cols": cols, "rows": rows }),
                format!("scene grid {cols}x{rows}")));
        } else {
            let _ = layout::save_local(&self.scenes, &self.active_scene);
            self.toast(format!("offline: scene grid {cols}x{rows} saved"));
        }
    }

    fn delete_scene(&mut self, scene_id: &str) {
        if scene_id == "default" || self.scenes.len() <= 1 {
            self.toast("cannot delete this scene".into());
            return;
        }
        if self.connected {
            let _ = self.cmd_tx.send(Cmd::DeleteScene(scene_id.to_string()));
        } else {
            self.scenes.retain(|sc| sc.id != scene_id);
            if self.active_scene == scene_id {
                self.active_scene = self.scenes.first()
                    .map(|sc| sc.id.clone()).unwrap_or_default();
            }
            let _ = layout::save_local(&self.scenes, &self.active_scene);
            self.toast(format!("scene {scene_id} deleted (offline)"));
        }
    }

    fn refresh_all(&mut self) {
        self.poll();
        for entry in self.values.values_mut() {
            entry.fetched = backdate(3600);
        }
        self.last_snapshot = backdate(60);
        self.toast("refreshing\u{2026}".into());
    }

    fn open_marketplace(&mut self) {
        let anchor = self.tool_anchor;
        self.open_toolmenu(toolmenu::ToolMenu::Marketplace, anchor);
    }

    fn open_settings(&mut self) {
        let anchor = self.tool_anchor;
        self.open_toolmenu(toolmenu::ToolMenu::Settings, anchor);
    }

    /// Web .mode-indicator (z 500): EDIT bar with Exit, Escape exits.
    fn edit_mode_bar(&mut self, ctx: &egui::Context) {
        if self.ctx_menu.is_none() && self.toolmenu.is_none()
            && ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.edit_mode = false;
            self.drag = None;
            return;
        }
        let screen = ctx.screen_rect();
        let bar = egui::Rect::from_min_size(screen.min,
            egui::vec2(screen.width(), 36.0));
        let mut exit = false;
        egui::Area::new(egui::Id::new("edit-mode-bar"))
            .order(egui::Order::Foreground)
            .fixed_pos(bar.min)
            .show(ctx, |ui| {
                let p = ui.painter().clone();
                p.rect_filled(bar, 0.0, alpha(ACCENT_CYAN, 31));
                p.line_segment(
                    [egui::pos2(bar.min.x, bar.max.y - 0.5),
                     egui::pos2(bar.max.x, bar.max.y - 0.5)],
                    egui::Stroke::new(1.0_f32, ACCENT_CYAN));
                let label = "EDIT \u{2014} Drag to move, edges to resize";
                let lf = mono(11.0);
                let lw = text_width(&p, label, lf.clone(), 0.0);
                let bw = 78.0;
                let total = lw + 16.0 + bw;
                let x = bar.center().x - total / 2.0;
                p.text(egui::pos2(x, bar.center().y),
                       egui::Align2::LEFT_CENTER, label, lf, ACCENT_CYAN);
                let btn = egui::Rect::from_min_size(
                    egui::pos2(x + lw + 16.0, bar.center().y - 12.0),
                    egui::vec2(bw, 24.0));
                let resp = ui.interact(btn, egui::Id::new("edit-exit"),
                                       egui::Sense::click());
                if resp.hovered() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                p.rect_filled(btn, 2.0,
                    alpha(ACCENT_RED, if resp.hovered() { 76 } else { 38 }));
                p.rect_stroke(btn, 2.0,
                    egui::Stroke::new(1.0, ACCENT_RED),
                    egui::StrokeKind::Inside);
                p.text(btn.center(), egui::Align2::CENTER_CENTER,
                       "Exit X", mono(10.0), ACCENT_RED);
                if resp.clicked() {
                    exit = true;
                }
                ui.allocate_rect(bar, egui::Sense::hover());
            });
        if exit {
            self.edit_mode = false;
            self.drag = None;
        }
    }

    /// Build + paint the open context menu; returns after handling a
    /// click (menu closes, action runs).
    fn context_menu(&mut self, ctx: &egui::Context) {
        let Some(menu) = &self.ctx_menu else { return };
        let (pos, kind) = (menu.pos, menu.kind.clone());

        // (icon, label, danger, action-id) rows; None label = separator,
        // action-id starting with '#' = header (label is "name\0version").
        let mut rows: Vec<(Option<String>, String, bool, String)> = Vec::new();
        let item = |rows: &mut Vec<(Option<String>, String, bool, String)>,
                    icon: &str, label: String, danger: bool, action: &str| {
            rows.push((Some(icon.to_string()), label, danger,
                       action.to_string()));
        };
        match &kind {
            MenuKind::Scene(id) => {
                item(&mut rows, "camera", "Change icon".into(), false, "icon");
                item(&mut rows, "maximize-2", "Size".into(), false, "size");
                if self.scenes.len() > 1 && id != "default" {
                    rows.push((None, String::new(), false, String::new()));
                    item(&mut rows, "trash-2", "Delete scene".into(), true,
                         "delete");
                }
            }
            MenuKind::Card(ext_id) => {
                // Mirror 03-menus-styles.js openCtxMenu exactly: header,
                // Hide, Edit, optional Change Style, Keep active, separator,
                // optional Show hidden. Extension menu_items live in the
                // sidebar menu, not in the widget context menu.
                let (name, version, level, has_styles) = match self.ext(ext_id) {
                    Some(e) => (e.name.clone(), format!("v{}", e.version),
                                e.permission_level,
                                e.widgets.iter().any(|_| false)),
                    None => (ext_id.clone(), String::new(), -1, false),
                };
                rows.push((None, format!("{name}\0{version}\0{level}"), false,
                           "#header".to_string()));
                item(&mut rows, "trash-2", "Hide widget".into(), false, "hide");
                item(&mut rows, "edit", "Edit widget".into(), false,
                     "edit-mode");
                if has_styles {
                    item(&mut rows, "layers", "Change Style".into(), false,
                         "style");
                }
                let kept = self.keep_active.get(ext_id).copied().unwrap_or(false);
                item(&mut rows,
                     if kept { "pause-circle" } else { "activity" },
                     if kept { "Stop keeping active".into() }
                     else { "Keep active".into() }, false,
                     if kept { "active-off" } else { "active-on" });
                rows.push((None, String::new(), false, String::new()));
                if !self.hidden_cards().is_empty() {
                    item(&mut rows, "eye", "Show hidden widgets...".into(),
                         false, "show-hidden");
                }
            }
            MenuKind::Empty => {
                // openEmptyCtxMenu: one item, Show hidden when there is
                // at least one hidden widget, otherwise Install extension.
                if !self.hidden_cards().is_empty() {
                    item(&mut rows, "eye", "Show hidden widgets...".into(),
                         false, "show-hidden");
                } else {
                    item(&mut rows, "download", "Install extension...".into(),
                         false, "marketplace");
                }
            }
            MenuKind::Dropdown(_, items) => {
                for (i, it) in items.iter().enumerate() {
                    if it.separator {
                        rows.push((None, String::new(), false, String::new()));
                    } else {
                        rows.push((None, it.label.clone(), false,
                                   format!("dropdown:{i}")));
                    }
                }
            }
        }

        let width = 230.0f32;
        let content_h: f32 = rows.iter().map(|(_, _, _, action)| {
            if action == "#header" { 34.0 }
            else if action.is_empty() { 9.0 }
            else { 32.0 }
        }).sum::<f32>() + 8.0;
        // Long menu_items lists scroll instead of running off screen.
        let height = content_h.min(ctx.screen_rect().height() - 16.0);
        let screen = ctx.screen_rect();
        let origin = egui::pos2(
            pos.x.min(screen.max.x - width - 4.0).max(screen.min.x + 4.0),
            pos.y.min(screen.max.y - height - 4.0).max(screen.min.y + 4.0));
        let rect = egui::Rect::from_min_size(origin, egui::vec2(width, height));

        // Close on Escape or a press outside (the opening right-click
        // lands on the menu origin, i.e. inside, so it cannot self-close).
        let pressed_outside = ctx.input(|i| {
            i.pointer.any_pressed()
                && i.pointer.interact_pos()
                    .map(|p| !rect.contains(p)).unwrap_or(false)
        });
        if pressed_outside
            || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.ctx_menu = None;
            return;
        }

        let mut chosen: Option<String> = None;
        egui::Area::new(egui::Id::new("ctx-menu"))
            .order(egui::Order::Foreground)
            .fixed_pos(origin)
            .show(ctx, |ui| {
                let p = ui.painter().with_clip_rect(rect.expand(10.0));
                for i in 1..=3 {
                    p.rect_filled(rect.expand(i as f32 * 3.0), 4.0,
                                  alpha(egui::Color32::BLACK, 60));
                }
                p.rect_filled(rect, 4.0, BG_TERTIARY);
                p.rect_stroke(rect, 4.0,
                              egui::Stroke::new(1.0_f32, BORDER_COLOR),
                              egui::StrokeKind::Inside);
                let offset = toolmenu::scroll_offset(
                    ui, rect, content_h, &mut self.tool_scroll, "ctx");
                let mut y = rect.min.y + 4.0 - offset;
                for (icon, label, danger, action) in &rows {
                    if action == "#header" {
                        let mut parts = label.split('\0');
                        let name = parts.next().unwrap_or("");
                        let version = parts.next().unwrap_or("");
                        let level = parts.next()
                            .and_then(|s| s.parse::<i64>().ok()).unwrap_or(-1);
                        let ptext = fit_text(&p, name, &mono(11.0),
                                             rect.width() - 100.0);
                        p.text(egui::pos2(rect.min.x + 14.0, y + 8.0),
                               egui::Align2::LEFT_TOP, ptext,
                               mono(11.0), TEXT_PRIMARY);
                        let mut rx = rect.max.x - 12.0;
                        if level >= 0 {
                            let plabel = match level {
                                0 => "Basic", 1 => "Storage", 2 => "User Files",
                                3 => "Network", 4 => "System", 5 => "Admin",
                                _ => "Level",
                            };
                            let pcol = match level {
                                0 => ACCENT_GREEN,
                                1 | 2 => ACCENT_CYAN,
                                3 => ACCENT_ORANGE,
                                4 => egui::Color32::from_rgb(255, 0x66, 0x00),
                                _ => ACCENT_RED,
                            };
                            let lw = text_width(&p, plabel, mono(8.5), 0.0) + 12.0;
                            let lr = egui::Rect::from_min_size(
                                egui::pos2(rx - lw, y + 8.0),
                                egui::vec2(lw, 16.0));
                            p.rect_filled(lr, 3.0, egui::Color32::TRANSPARENT);
                            p.rect_stroke(lr, 3.0, egui::Stroke::new(1.0, pcol),
                                          egui::StrokeKind::Inside);
                            p.text(lr.center(), egui::Align2::CENTER_CENTER,
                                   plabel, mono(8.5), pcol);
                            rx -= lw + 6.0;
                        }
                        if !version.is_empty() {
                            p.text(egui::pos2(rx, y + 9.0),
                                   egui::Align2::RIGHT_TOP, version,
                                   mono(10.0), TEXT_MUTED);
                        }
                        p.line_segment(
                            [egui::pos2(rect.min.x, y + 30.0),
                             egui::pos2(rect.max.x, y + 30.0)],
                            egui::Stroke::new(1.0_f32, BORDER_COLOR));
                        y += 34.0;
                    } else if action.is_empty() {
                        p.line_segment(
                            [egui::pos2(rect.min.x + 8.0, y + 4.0),
                             egui::pos2(rect.max.x - 8.0, y + 4.0)],
                            egui::Stroke::new(1.0_f32, BORDER_COLOR));
                        y += 9.0;
                    } else {
                        let row = egui::Rect::from_min_size(
                            egui::pos2(rect.min.x, y),
                            egui::vec2(width, 32.0));
                        let resp = ui.interact(
                            row, egui::Id::new(format!("ctx-{action}")),
                            egui::Sense::click());
                        if resp.hovered() {
                            p.rect_filled(row, 0.0, alpha(ACCENT_CYAN, 20));
                        }
                        let color = if *danger {
                            ACCENT_RED
                        } else if resp.hovered() {
                            ACCENT_CYAN
                        } else {
                            TEXT_SECONDARY
                        };
                        let mut text_x = rect.min.x + 14.0;
                        if let Some(icon) = icon {
                            feather::draw(&p, icon,
                                          egui::pos2(text_x + 8.0, y + 16.0),
                                          16.0, color);
                            text_x += 24.0;
                        }
                        p.text(egui::pos2(text_x, y + 9.0),
                               egui::Align2::LEFT_TOP, label,
                               mono(11.0), color);
                        if resp.clicked() {
                            chosen = Some(action.clone());
                        }
                        y += 32.0;
                    }
                }
                ui.allocate_rect(rect, egui::Sense::hover());
            });

        let Some(action) = chosen else { return };
        self.ctx_menu = None;
        match (&kind, action.as_str()) {
            (MenuKind::Scene(id), "icon") => {
                self.icon_picker = Some(id.clone());
                self.picker_query.clear();
                self.picker_scroll = 0.0;
            }
            (MenuKind::Scene(id), "size") => {
                let (cols, rows) = self.scenes.iter()
                    .find(|sc| &sc.id == id)
                    .map(|sc| (sc.cols, sc.rows)).unwrap_or((12, 6));
                self.size_editor = Some((id.clone(), cols, rows));
            }
            (MenuKind::Scene(id), "delete") => {
                self.confirm_delete_scene = Some(id.clone());
            }
            (MenuKind::Card(ext_id), "refresh") => {
                self.refresh_extension(ext_id);
            }
            (MenuKind::Card(ext_id), "hide") => self.hide_card(ext_id),
            (MenuKind::Card(_), "edit-mode") => {
                // Web enterEditMode is idempotent; Exit lives in the top bar
                // and Escape.
                self.edit_mode = true;
            }
            (MenuKind::Card(ext_id), "active-on") => {
                let _ = self.act_tx.send(ActCmd::ActiveSet {
                    ext: ext_id.clone(), pinned: true });
            }
            (MenuKind::Card(ext_id), "active-off") => {
                let _ = self.act_tx.send(ActCmd::ActiveSet {
                    ext: ext_id.clone(), pinned: false });
            }
            (MenuKind::Card(ext_id), "resize-w") =>
                self.resize_card(ext_id, true),
            (MenuKind::Card(ext_id), "resize-h") =>
                self.resize_card(ext_id, false),
            (_, "show-hidden") => {
                self.tool_scroll = 0.0;
                self.hidden_panel = true;
            }
            (_, "marketplace") => self.open_marketplace(),
            (_, "settings") => self.open_settings(),
            (_, "new-scene") => self.add_scene(),
            (_, "refresh-all") => self.refresh_all(),
            (MenuKind::Card(ext_id), a) if a.starts_with("menu:") => {
                let act = &a["menu:".len()..];
                let label = self.ext(ext_id)
                    .and_then(|e| e.menu_items.iter()
                        .find(|m| m.action == act)
                        .map(|m| m.label.clone()))
                    .unwrap_or_else(|| act.to_string());
                self.run_action(ext_id, act, None, &label, true, None);
            }
            (MenuKind::Dropdown(ext_id, items), a)
                if a.starts_with("dropdown:") => {
                if let Ok(i) = a["dropdown:".len()..].parse::<usize>() {
                    if let Some(it) = items.get(i) {
                        if it.action == "toggle" {
                            self.toast(
                                "toggle is a web-card effect; nothing to run"
                                    .into());
                        } else {
                            let body = if it.method == "POST" {
                                Some(if it.data.is_null() {
                                    serde_json::json!({})
                                } else {
                                    it.data.clone()
                                })
                            } else {
                                None
                            };
                            self.run_action(ext_id, &it.action, body,
                                            &it.label, false, None);
                        }
                    }
                }
            }
            _ => {}
        }
    }

    /// Icon picker (showIconPicker): search + full feather grid; click
    /// persists {label, image: null} through the scenes API.
    fn icon_picker_window(&mut self, ctx: &egui::Context) {
        let Some(scene_id) = self.icon_picker.clone() else { return };
        let current = self.scenes.iter().find(|sc| sc.id == scene_id)
            .map(|sc| (sc.label.clone(), sc.image.clone()))
            .unwrap_or_default();
        let mut close = false;
        let mut picked: Option<String> = None;
        egui::Window::new("icon-picker").title_bar(false).resizable(false).order(egui::Order::Foreground)
            .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
            .fixed_size(egui::vec2(520.0, 470.0))
            .frame(egui::Frame::new().fill(BG_SECONDARY)
                .stroke(egui::Stroke::new(1.0_f32, alpha(ACCENT_CYAN, 90)))
                .corner_radius(4.0).inner_margin(16.0))
            .show(ctx, |ui| {
                ui.allocate_exact_size(egui::vec2(488.0, 438.0), egui::Sense::hover());
                let origin = ui.min_rect().min;
                let p = ui.painter().clone();
                draw_spaced(&p, origin,
                            &format!("CHANGE ICON - {}", scene_id.to_uppercase()),
                            mono(12.0), TEXT_PRIMARY, 1.5);
                let search = egui::Rect::from_min_size(
                    origin + egui::vec2(0.0, 26.0), egui::vec2(488.0, 26.0));
                let mut q = std::mem::take(&mut self.picker_query);
                text_input(ui, search, &mut q, "Search icons...", false,
                           "icon-search");
                self.picker_query = q;
                if current.1.is_some() {
                    p.text(origin + egui::vec2(0.0, 58.0),
                           egui::Align2::LEFT_TOP,
                           "This scene uses an uploaded image; picking an icon replaces it.",
                           sans(11.0), ACCENT_YELLOW);
                }
                let query = self.picker_query.to_lowercase();
                let names: Vec<&str> = feather::names()
                    .filter(|n| query.is_empty() || n.contains(&query))
                    .collect();
                let grid_top = origin.y + 82.0;
                let grid_rect = egui::Rect::from_min_size(
                    egui::pos2(origin.x, grid_top), egui::vec2(488.0, 320.0));
                let scroll = ui.input(|i| i.smooth_scroll_delta.y);
                if ui.rect_contains_pointer(grid_rect) {
                    self.picker_scroll =
                        (self.picker_scroll - scroll).max(0.0);
                }
                let cols = 12usize;
                let cell = 40.0f32;
                let rows = names.len().div_ceil(cols);
                let max_scroll =
                    (rows as f32 * cell - grid_rect.height()).max(0.0);
                self.picker_scroll = self.picker_scroll.min(max_scroll);
                let clip = ui.painter().with_clip_rect(grid_rect);
                for (i, name) in names.iter().enumerate() {
                    let r = egui::Rect::from_min_size(
                        egui::pos2(grid_rect.min.x + (i % cols) as f32 * cell,
                                   grid_rect.min.y + (i / cols) as f32 * cell
                                       - self.picker_scroll),
                        egui::vec2(cell - 4.0, cell - 4.0));
                    if r.max.y < grid_rect.min.y || r.min.y > grid_rect.max.y {
                        continue;
                    }
                    let resp = ui.interact(
                        r, egui::Id::new(format!("pick-{name}")),
                        egui::Sense::click());
                    let is_current = current.1.is_none() && current.0 == *name;
                    if is_current {
                        clip.rect_filled(r, 2.0, alpha(ACCENT_CYAN, 64));
                        clip.rect_stroke(r, 2.0,
                                         egui::Stroke::new(1.0_f32, ACCENT_CYAN),
                                         egui::StrokeKind::Inside);
                    } else if resp.hovered() {
                        clip.rect_filled(r, 2.0, alpha(ACCENT_CYAN, 20));
                    }
                    feather::draw(&clip, name, r.center(), 18.0,
                                  if is_current || resp.hovered() {
                                      ACCENT_CYAN
                                  } else {
                                      TEXT_PRIMARY
                                  });
                    if resp.hovered() {
                        resp.clone().on_hover_text(*name);
                    }
                    if resp.clicked() {
                        picked = Some(name.to_string());
                    }
                }
                p.text(origin + egui::vec2(0.0, 410.0),
                       egui::Align2::LEFT_TOP,
                       format!("{} icons \u{00b7} scroll for more", names.len()),
                       mono(10.0), TEXT_SECONDARY);
                let cancel = egui::Rect::from_min_size(
                    origin + egui::vec2(488.0 - 96.0, 404.0),
                    egui::vec2(96.0, 28.0));
                if widget_button(ui, cancel, "Cancel", "picker-cancel") {
                    close = true;
                }
            });
        if let Some(icon) = picked {
            self.set_scene_icon(&scene_id, &icon);
            close = true;
        }
        if close
            || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.icon_picker = None;
        }
    }

    /// Grid size editor (showSizeEditor): cols 4-24, rows 1-24,
    /// cramped warning above 16, persisted through the scenes API.
    fn size_editor_window(&mut self, ctx: &egui::Context) {
        let Some((scene_id, mut cols, mut rows)) = self.size_editor.clone()
            else { return };
        let mut close = false;
        let mut save = false;
        egui::Window::new("size-editor").title_bar(false).resizable(false).order(egui::Order::Foreground)
            .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
            .fixed_size(egui::vec2(360.0, 250.0))
            .frame(egui::Frame::new().fill(BG_SECONDARY)
                .stroke(egui::Stroke::new(1.0_f32, alpha(ACCENT_CYAN, 90)))
                .corner_radius(4.0).inner_margin(16.0))
            .show(ctx, |ui| {
                ui.allocate_exact_size(egui::vec2(328.0, 218.0), egui::Sense::hover());
                let origin = ui.min_rect().min;
                let p = ui.painter().clone();
                draw_spaced(&p, origin,
                            &format!("GRID SIZE - {}", scene_id.to_uppercase()),
                            mono(12.0), TEXT_PRIMARY, 1.5);
                for (i, (label, value, min, max)) in [
                    ("Columns", &mut cols, 4usize, 24usize),
                    ("Rows", &mut rows, 1usize, 24usize),
                ].into_iter().enumerate() {
                    let y = origin.y + 36.0 + i as f32 * 52.0;
                    p.text(egui::pos2(origin.x, y), egui::Align2::LEFT_TOP,
                           label, mono(10.0), TEXT_MUTED);
                    let minus = egui::Rect::from_min_size(
                        egui::pos2(origin.x, y + 16.0), egui::vec2(32.0, 28.0));
                    let plus = egui::Rect::from_min_size(
                        egui::pos2(origin.x + 120.0, y + 16.0),
                        egui::vec2(32.0, 28.0));
                    if icon_button(ui, minus, Icon::Minus,
                                   &format!("size-minus-{i}"), false,
                                   IconStyle::Card).clicked() {
                        *value = value.saturating_sub(1).max(min);
                    }
                    p.text(egui::pos2(origin.x + 76.0, y + 20.0),
                           egui::Align2::CENTER_TOP, format!("{value}"),
                           mono(16.0), ACCENT_CYAN);
                    if icon_button(ui, plus, Icon::Plus,
                                   &format!("size-plus-{i}"), false,
                                   IconStyle::Card).clicked() {
                        *value = (*value + 1).min(max);
                    }
                }
                if cols > 16 || rows > 16 {
                    p.text(origin + egui::vec2(0.0, 146.0),
                           egui::Align2::LEFT_TOP,
                           "Values above 16 may look cramped or overflow.",
                           sans(11.0), ACCENT_YELLOW);
                }
                let cancel = egui::Rect::from_min_size(
                    origin + egui::vec2(328.0 - 208.0, 182.0),
                    egui::vec2(96.0, 28.0));
                let go = egui::Rect::from_min_size(
                    origin + egui::vec2(328.0 - 100.0, 182.0),
                    egui::vec2(100.0, 28.0));
                if widget_button(ui, cancel, "Cancel", "size-cancel") {
                    close = true;
                }
                if widget_button(ui, go, "Save", "size-save") {
                    save = true;
                }
            });
        self.size_editor = Some((scene_id.clone(), cols, rows));
        if save {
            self.set_scene_size(&scene_id, cols, rows);
            close = true;
        }
        if close || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.size_editor = None;
        }
    }

    fn confirm_delete_scene_window(&mut self, ctx: &egui::Context) {
        let Some(scene_id) = self.confirm_delete_scene.clone() else { return };
        let name = self.scenes.iter().find(|sc| sc.id == scene_id)
            .map(|sc| sc.name.clone()).unwrap_or_else(|| scene_id.clone());
        let mut close = false;
        let mut go = false;
        egui::Window::new("confirm-delete-scene").title_bar(false).order(egui::Order::Foreground)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
            .fixed_size(egui::vec2(420.0, 170.0))
            .frame(egui::Frame::new().fill(BG_SECONDARY)
                .stroke(egui::Stroke::new(1.0_f32, alpha(ACCENT_RED, 120)))
                .corner_radius(4.0).inner_margin(16.0))
            .show(ctx, |ui| {
                ui.allocate_exact_size(egui::vec2(388.0, 138.0), egui::Sense::hover());
                let origin = ui.min_rect().min;
                let p = ui.painter().clone();
                draw_spaced(&p, origin, "DELETE SCENE",
                            mono(12.0), TEXT_PRIMARY, 1.5);
                p.text(origin + egui::vec2(0.0, 30.0),
                       egui::Align2::LEFT_TOP,
                       format!("Are you sure you want to delete scene \u{201c}{name}\u{201d}?"),
                       sans(12.5), TEXT_SECONDARY);
                let cancel = egui::Rect::from_min_size(
                    origin + egui::vec2(388.0 - 208.0, 104.0),
                    egui::vec2(96.0, 28.0));
                let del = egui::Rect::from_min_size(
                    origin + egui::vec2(388.0 - 100.0, 104.0),
                    egui::vec2(100.0, 28.0));
                if widget_button(ui, cancel, "Cancel", "del-scene-cancel") {
                    close = true;
                }
                if widget_button(ui, del, "Delete", "del-scene-go") {
                    go = true;
                }
            });
        if go {
            self.delete_scene(&scene_id);
            close = true;
        }
        if close || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.confirm_delete_scene = None;
        }
    }

    /// Hidden widgets panel (showHiddenPanel): Show unhides/places.
    fn hidden_panel_window(&mut self, ctx: &egui::Context) {
        if !self.hidden_panel {
            return;
        }
        let hidden = self.hidden_cards();
        let mut close = false;
        let mut show: Option<String> = None;
        egui::Window::new("hidden-panel").title_bar(false).resizable(false).order(egui::Order::Foreground)
            .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
            .fixed_size(egui::vec2(460.0, 420.0))
            .frame(egui::Frame::new().fill(BG_SECONDARY)
                .stroke(egui::Stroke::new(1.0_f32, alpha(ACCENT_CYAN, 90)))
                .corner_radius(4.0).inner_margin(16.0))
            .show(ctx, |ui| {
                ui.allocate_exact_size(egui::vec2(428.0, 388.0), egui::Sense::hover());
                let origin = ui.min_rect().min;
                let p = ui.painter().clone();
                draw_spaced(&p, origin, "HIDDEN WIDGETS",
                            mono(12.0), TEXT_PRIMARY, 1.5);
                if hidden.is_empty() {
                    p.text(origin + egui::vec2(0.0, 40.0),
                           egui::Align2::LEFT_TOP, "No hidden widgets",
                           mono(12.0), TEXT_SECONDARY);
                }
                let list = egui::Rect::from_min_max(
                    origin + egui::vec2(0.0, 32.0),
                    origin + egui::vec2(428.0, 374.0));
                let offset = toolmenu::scroll_offset(
                    ui, list, hidden.len() as f32 * 38.0,
                    &mut self.tool_scroll, "hidden");
                let clip = ui.painter().with_clip_rect(list);
                for (i, ext_id) in hidden.iter().enumerate() {
                    let y = origin.y + 36.0 + i as f32 * 38.0 - offset;
                    if y + 34.0 < list.min.y || y > list.max.y {
                        continue;
                    }
                    let (name, version, icon) = match self.ext(ext_id) {
                        Some(e) => (e.name.clone(), e.version.clone(),
                                    ext_icon_name(e)),
                        None => (ext_id.clone(), String::new(),
                                 "box".to_string()),
                    };
                    feather::draw(&clip, &icon,
                                  egui::pos2(origin.x + 12.0, y + 12.0),
                                  18.0, ACCENT_CYAN);
                    clip.text(egui::pos2(origin.x + 32.0, y),
                           egui::Align2::LEFT_TOP, &name,
                           sans(12.5), TEXT_PRIMARY);
                    if !version.is_empty() {
                        clip.text(egui::pos2(origin.x + 32.0, y + 16.0),
                               egui::Align2::LEFT_TOP,
                               format!("v{version}"), mono(10.0),
                               TEXT_SECONDARY);
                    }
                    let btn = egui::Rect::from_min_size(
                        egui::pos2(origin.x + 428.0 - 84.0, y),
                        egui::vec2(84.0, 26.0));
                    if widget_button(ui, btn, "Show",
                                     &format!("show-{ext_id}")) {
                        show = Some(ext_id.clone());
                    }
                }
                if hidden.len() > 9 {
                    p.text(origin + egui::vec2(0.0, 382.0),
                           egui::Align2::LEFT_TOP,
                           format!("{} hidden \u{00b7} scroll", hidden.len()),
                           mono(10.0), TEXT_SECONDARY);
                }
                let close_btn = egui::Rect::from_min_size(
                    origin + egui::vec2(428.0 - 96.0, 382.0),
                    egui::vec2(96.0, 28.0));
                if widget_button(ui, close_btn, "Close", "hidden-close") {
                    close = true;
                }
            });
        if let Some(ext_id) = show {
            self.show_card(&ext_id);
            if self.hidden_cards().is_empty() {
                close = true;
            }
        }
        if close || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.hidden_panel = false;
        }
    }

    /// Menu/click action result (menu.js result panel).
    fn result_panel_window(&mut self, ctx: &egui::Context) {
        let Some((title, body, is_error)) = self.result_panel.clone()
            else { return };
        let mut close = false;
        egui::Window::new("result-panel").title_bar(false).resizable(false).order(egui::Order::Foreground)
            .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
            .fixed_size(egui::vec2(520.0, 380.0))
            .frame(egui::Frame::new().fill(BG_SECONDARY)
                .stroke(egui::Stroke::new(1.0_f32, alpha(ACCENT_CYAN, 90)))
                .corner_radius(4.0).inner_margin(16.0))
            .show(ctx, |ui| {
                ui.allocate_exact_size(egui::vec2(488.0, 348.0), egui::Sense::hover());
                let origin = ui.min_rect().min;
                let p = ui.painter().clone();
                draw_spaced(&p, origin, &title.to_uppercase(),
                            mono(12.0), TEXT_PRIMARY, 1.5);
                let color = if is_error { ACCENT_RED } else { TEXT_PRIMARY };
                // Wrap by characters to the panel width, cap the lines.
                let mut lines: Vec<String> = Vec::new();
                for raw in body.lines() {
                    let mut line = String::new();
                    for word in raw.split_whitespace() {
                        if line.len() + word.len() > 72 && !line.is_empty() {
                            lines.push(std::mem::take(&mut line));
                        }
                        if !line.is_empty() { line.push(' '); }
                        line.push_str(word);
                    }
                    lines.push(line);
                }
                let list = egui::Rect::from_min_max(
                    origin + egui::vec2(0.0, 28.0),
                    origin + egui::vec2(488.0, 324.0));
                let offset = toolmenu::scroll_offset(
                    ui, list, lines.len() as f32 * 16.0,
                    &mut self.tool_scroll, "result");
                let clip = ui.painter().with_clip_rect(list);
                for (i, line) in lines.iter().enumerate() {
                    let y = origin.y + 30.0 + i as f32 * 16.0 - offset;
                    if y + 16.0 < list.min.y || y > list.max.y {
                        continue;
                    }
                    clip.text(egui::pos2(origin.x, y),
                              egui::Align2::LEFT_TOP, line,
                              mono(11.0), color);
                }
                let close_btn = egui::Rect::from_min_size(
                    origin + egui::vec2(488.0 - 96.0, 332.0),
                    egui::vec2(96.0, 28.0));
                if widget_button(ui, close_btn, "Close", "result-close") {
                    close = true;
                }
            });
        if close || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.result_panel = None;
        }
    }

    /// Floating version of a dashboard card (generic large widget window).
    fn floating_window(&mut self, ctx: &egui::Context) {
        let Some(fl) = self.floating.clone() else { return; };
        let screen = ctx.screen_rect();
        let mut pos = fl.pos;
        let mut size = fl.size;
        size.x = size.x.clamp(360.0, (screen.width() - 24.0).max(360.0));
        size.y = size.y.clamp(260.0, (screen.height() - 60.0).max(260.0));
        if pos.x <= 0.0 && pos.y <= 0.0 {
            pos = egui::pos2(((screen.width() - size.x) / 2.0).max(8.0),
                             ((screen.height() - size.y) / 2.0).max(44.0));
        }
        pos.x = pos.x.clamp(screen.min.x + 4.0,
                            (screen.max.x - size.x - 4.0).max(screen.min.x + 4.0));
        pos.y = pos.y.clamp(screen.min.y + 4.0,
                            (screen.max.y - size.y - 4.0).max(screen.min.y + 4.0));
        let ext_id = fl.ext_id.clone();
        let name = self.ext(&ext_id).map(|e| e.name.clone()).unwrap_or_else(|| ext_id.clone());
        let mut close = false;
        let mut new_pos = pos;
        let mut new_size = size;
        if !self.screenshot_path.is_some() {
            egui::Area::new(egui::Id::new("float-backdrop"))
                .order(egui::Order::Middle)
                .fixed_pos(screen.min)
                .show(ctx, |ui| {
                    let (r, _) = ui.allocate_exact_size(screen.size(), egui::Sense::click());
                    ui.painter().rect_filled(r, 0.0,
                        egui::Color32::from_rgba_unmultiplied(0, 0, 0, 150));
                });
        }
        egui::Area::new(egui::Id::new(("float-window", ext_id.clone())))
            .order(egui::Order::Foreground)
            .fixed_pos(pos)
            .show(ctx, |ui| {
                let (rect, _) = ui.allocate_exact_size(new_size, egui::Sense::hover());
                let p = ui.painter().clone();
                p.rect_filled(rect.translate(egui::vec2(0.0, 3.0)), 8.0,
                              egui::Color32::from_black_alpha(120));
                p.rect_filled(rect, 8.0, BG_PRIMARY);
                p.rect_stroke(rect, 8.0,
                    egui::Stroke::new(1.0_f32, alpha(ACCENT_CYAN, 90)),
                    egui::StrokeKind::Inside);
                let tb = egui::Rect::from_min_size(
                    rect.min, egui::vec2(rect.width(), 32.0));
                p.rect_filled(egui::Rect::from_min_max(
                    tb.min, egui::pos2(tb.max.x, tb.max.y - 1.0)), 8.0, BG_SECONDARY);
                let title = format!("{}  \u{00b7}  ventana", name);
                p.with_clip_rect(tb).text(
                    egui::pos2(tb.min.x + 12.0, tb.center().y),
                    egui::Align2::LEFT_CENTER,
                    fit_text(&p, &title, &sans(13.0), tb.width() - 48.0),
                    sans(13.0), TEXT_PRIMARY);
                let drag_rect = egui::Rect::from_min_max(
                    tb.min, egui::pos2(tb.max.x - 34.0, tb.max.y));
                let drag_resp = ui.interact(
                    drag_rect, ui.id().with(("float-drag", "bar")),
                    egui::Sense::click_and_drag());
                if drag_resp.hovered() || drag_resp.dragged() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
                }
                if drag_resp.dragged() {
                    new_pos += drag_resp.drag_delta();
                }
                let close_rect = egui::Rect::from_min_size(
                    egui::pos2(rect.max.x - 28.0, rect.min.y + 6.0),
                    egui::vec2(20.0, 20.0));
                let cr = ui.interact(
                    close_rect, ui.id().with(("float-close", "x")),
                    egui::Sense::click());
                if cr.hovered() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                feather::draw(&p, "x", close_rect.center(), 13.0,
                    if cr.hovered() { ACCENT_CYAN } else { TEXT_SECONDARY });
                if cr.clicked() { close = true; }
                let card_rect = egui::Rect::from_min_max(
                    egui::pos2(rect.min.x + 8.0, rect.min.y + 36.0),
                    egui::pos2(rect.max.x - 8.0, rect.max.y - 10.0));
                if card_rect.width() > 60.0 && card_rect.height() > 40.0 {
                    self.card_generic(ui, &ext_id, card_rect);
                }
                let grip = egui::Rect::from_min_size(
                    egui::pos2(rect.max.x - 20.0, rect.max.y - 20.0),
                    egui::vec2(18.0, 18.0));
                let gr = ui.interact(
                    grip, ui.id().with(("float-resize", "grip")),
                    egui::Sense::drag());
                if gr.hovered() || gr.dragged() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeNwSe);
                }
                if gr.dragged() { new_size += gr.drag_delta(); }
                for i in 0..3 {
                    let o = 1.0 + i as f32 * 4.0;
                    p.line_segment([
                        egui::pos2(grip.max.x - o, grip.max.y - 2.0),
                        egui::pos2(grip.max.x - 2.0, grip.min.y + o)],
                        egui::Stroke::new(1.0_f32, alpha(TEXT_SECONDARY, 140)));
                }
            });
        if close || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.floating = None;
        } else if let Some(f) = &mut self.floating {
            f.pos = new_pos;
            f.size = new_size;
        }
    }

    /// Manifest-declared extension dialog/toolmenu (same layout engine).
    fn escalation_window(&mut self, ctx: &egui::Context) {
        let Some(run) = self.escalation.clone() else { return };
        let mut deny = false;
        egui::Window::new("escalation")
            .title_bar(false)
            .resizable(false)
            .collapsible(false)
            .order(egui::Order::Foreground)
            .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
            .show(ctx, |ui| {
                ui.set_width(360.0);
                ui.add_space(4.0);
                ui.label(egui::RichText::new(format!(
                    "La extensión {} pide permiso de administrador para «{}».",
                    run.ext_id, run.action)).color(TEXT_PRIMARY).size(13.0));
                ui.label(egui::RichText::new(
                    "Puede tocar servicios, registro o procesos del sistema.")
                    .color(TEXT_SECONDARY).size(11.0));
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    if ui.button("Denegar").clicked() { deny = true; }
                    if ui.button("Permitir una vez").clicked() {
                        let _ = self.act_tx.send(ActCmd::GrantEscalation {
                            ext: run.ext_id.clone(), method: run.action.clone(),
                            once: true });
                    }
                    if ui.button(egui::RichText::new("Permitir siempre")
                        .color(ACCENT_GREEN)).clicked() {
                        let _ = self.act_tx.send(ActCmd::GrantEscalation {
                            ext: run.ext_id.clone(), method: run.action.clone(),
                            once: false });
                    }
                });
            });
        if deny { self.escalation = None; }
    }

    fn confirm_window(&mut self, ctx: &egui::Context) {
        let Some(run) = self.confirm_run.clone() else { return };
        egui::Window::new("confirm-run")
            .title_bar(false)
            .resizable(false)
            .collapsible(false)
            .order(egui::Order::Foreground)
            .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
            .show(ctx, |ui| {
                ui.set_width(320.0);
                ui.add_space(4.0);
                ui.label(egui::RichText::new(&run.prompt)
                    .color(TEXT_PRIMARY).size(13.0));
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    let cancel = ui.button("Cancelar");
                    let accept = ui.button(egui::RichText::new("Sí, ejecutar")
                        .color(ACCENT_RED));
                    if std::env::var("CF_DEBUG_RECTS").is_ok() {
                        eprintln!("confirm_prompt {:?}", run.prompt);
                        if let Some(arr) = run.body.as_array() {
                            eprintln!("confirm_batch {}", arr.len());
                        }
                        eprintln!("confirm_cancel {} {} {} {}", cancel.rect.min.x,
                                  cancel.rect.min.y, cancel.rect.max.x,
                                  cancel.rect.max.y);
                        eprintln!("confirm_ok {} {} {} {}", accept.rect.min.x,
                                  accept.rect.min.y, accept.rect.max.x,
                                  accept.rect.max.y);
                    }
                    if cancel.clicked() {
                        self.confirm_run = None;
                    }
                    if accept.clicked() {
                        self.confirm_run = None;
                        // An array body is a batch: run the action per item.
                        match run.body.as_array() {
                            Some(arr) => {
                                for b in arr {
                                    self.run_action(&run.ext_id, &run.action,
                                                    Some(b.clone()), &run.label,
                                                    false, None);
                                }
                            }
                            None => {
                                self.run_action(&run.ext_id, &run.action,
                                                Some(run.body.clone()), &run.label,
                                                false, None);
                            }
                        }
                    }
                });
            });
    }

    fn dialog_window(&mut self, ctx: &egui::Context) {
        let Some(ext_id) = self.dialog_open.as_ref().map(|(e, _)| e.clone())
            else { return; };
        let dlg_id = match &self.dialog_open {
            Some((_, d)) => d.clone(),
            None => return,
        };
        let Some(ext) = self.ext(&ext_id).cloned() else { return; };
        let Some(dlg) = ext.dialogs.get(&dlg_id).cloned() else { return; };
        let screen = ctx.screen_rect();
        // height_vh dialogs mirror the web shell modal: width is the
        // modal outer width (panel CSS width, shrink-to-fit), height is
        // the panel vh plus the 54px shell header, body padding 18px.
        // Legacy dialogs keep content-box width/height (+24 frame).
        let vh_panel = dlg.height_vh > 0.0;
        let (w, h, margin, header_h, inset): (f32, f32, f32, f32, f32) =
            if vh_panel {
            let outer_w = dlg.width.max(260.0).min(screen.width() - 32.0);
            let outer_h = (screen.height() * dlg.height_vh / 100.0 + 54.0)
                .min(screen.height() - 32.0);
            (outer_w, outer_h, 0.0, 54.0, 18.0)
        } else {
            (dlg.width.max(260.0), dlg.height.max(160.0), 12.0, 28.0, 2.0)
        };
        let mut close = false;
        egui::Area::new(egui::Id::new("dlg-backdrop"))
            .order(egui::Order::Foreground)
            .fixed_pos(screen.min)
            .show(ctx, |ui| {
                let (r, resp) = ui.allocate_exact_size(screen.size(), egui::Sense::click());
                ui.painter().rect_filled(r, 0.0,
                    egui::Color32::from_rgba_unmultiplied(0, 0, 0, 150));
                if resp.clicked() { close = true; }
            });
        let mut dext = ext.clone();
        dext.widgets = dlg.widgets.clone();
        let title = dlg.title.clone();
        egui::Window::new(format!("cf-dialog-{ext_id}-{dlg_id}"))
            .title_bar(false)
            .resizable(false)
            .order(egui::Order::Foreground)
            .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
            .fixed_size(egui::vec2(w + margin * 2.0, h + margin * 2.0))
            .frame(egui::Frame::new().fill(BG_SECONDARY)
                .stroke(egui::Stroke::new(1.0_f32, alpha(ACCENT_CYAN, 90)))
                .corner_radius(6.0).inner_margin(margin))
            .show(ctx, |ui| {
                let (rect, _) = ui.allocate_exact_size(egui::vec2(w, h),
                                                      egui::Sense::hover());
                let origin = rect.min;
                let p = ui.painter().clone();
                p.rect_filled(egui::Rect::from_min_size(
                    origin, egui::vec2(w, header_h - 1.0)), 0.0, BG_TERTIARY);
                p.text(egui::pos2(origin.x + inset.max(8.0),
                                  origin.y + header_h / 2.0),
                       egui::Align2::LEFT_CENTER,
                       fit_text(&p, &title, &sans(13.0), w - 40.0),
                       sans(13.0), TEXT_PRIMARY);
                let close_rect = egui::Rect::from_min_size(
                    egui::pos2(origin.x + w - inset.max(8.0) - 20.0,
                               origin.y + (header_h - 20.0) / 2.0),
                    egui::vec2(20.0, 20.0));
                let cr = ui.interact(
                    close_rect, ui.id().with(("dlg-close", "x")),
                    egui::Sense::click());
                if cr.hovered() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                feather::draw(&p, "x", close_rect.center(), 13.0,
                    if cr.hovered() { ACCENT_CYAN } else { TEXT_SECONDARY });
                if cr.clicked() { close = true; }
                let content = egui::Rect::from_min_max(
                    egui::pos2(origin.x + inset,
                               origin.y + header_h
                                   + if vh_panel { inset } else { 6.0 }),
                    egui::pos2(origin.x + w - inset, origin.y + h - inset));
                if content.height() > 8.0 {
                    let clip = p.with_clip_rect(content);
                    self.paint_widget_tree(ui, &clip, content, &dext,
                                           &dlg.widgets);
                }
            });
        if close || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.dialog_open = None;
        }
    }

    /// Install confirmation: nothing is installed without this click.
    fn confirm_install_window(&mut self, ctx: &egui::Context) {
        let (item, provider_url) = match (&self.confirm_install,
                                          &self.confirm_provider_install) {
            (Some(item), _) => (item.clone(), None),
            (None, Some((url, item))) => (item.clone(), Some(url.clone())),
            (None, None) => return,
        };
        let mut close = false;
        let mut install = false;
        egui::Window::new("confirm-install").title_bar(false).resizable(false).order(egui::Order::Foreground)
            .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
            .fixed_size(egui::vec2(460.0, 190.0))
            .frame(egui::Frame::new().fill(BG_SECONDARY)
                .stroke(egui::Stroke::new(1.0_f32, alpha(ACCENT_CYAN, 90)))
                .corner_radius(4.0).inner_margin(16.0))
            .show(ctx, |ui| {
                let origin = ui.min_rect().min;
                let p = ui.painter().clone();
                draw_spaced(&p, origin, "INSTALL EXTENSION",
                            mono(12.0), TEXT_PRIMARY, 1.5);
                p.text(origin + egui::vec2(0.0, 26.0),
                       egui::Align2::LEFT_TOP,
                       format!("{} v{} by {}", item.name, item.version,
                               item.author),
                       sans(13.0), ACCENT_CYAN);
                p.text(origin + egui::vec2(0.0, 50.0),
                       egui::Align2::LEFT_TOP,
                       "The host downloads it from the registry, verifies                         its\nsha256 and installs it as an isolated process.                         It may\nask for permissions on first load.",
                       sans(11.5), TEXT_SECONDARY);
                let cancel = egui::Rect::from_min_size(
                    origin + egui::vec2(428.0 - 208.0, 128.0),
                    egui::vec2(96.0, 28.0));
                let go = egui::Rect::from_min_size(
                    origin + egui::vec2(428.0 - 100.0, 128.0),
                    egui::vec2(100.0, 28.0));
                if widget_button(ui, cancel, "Cancel", "install-cancel") {
                    close = true;
                }
                if widget_button(ui, go, "Install", "install-go") {
                    install = true;
                }
            });
        if install {
            match &provider_url {
                Some(url) => {
                    let _ = self.cmd_tx.send(Cmd::Tool(
                        toolmenu::ToolCmd::ProviderInstall(
                            url.clone(), item.id.clone())));
                }
                None => {
                    let _ = self.cmd_tx.send(Cmd::Install(item.id.clone()));
                }
            }
            self.toast(format!("installing {} via host\u{2026}", item.name));
            close = true;
        }
        if close {
            self.confirm_install = None;
            self.confirm_provider_install = None;
        }
    }

    /// Bottom-left connection/status pill (the one new chrome element;
    /// dashboard composition is otherwise the parity layout).
    fn status_pill(&mut self, ctx: &egui::Context) {
        let screen = ctx.screen_rect();
        let text = if Instant::now() < self.status_until
            && !self.status_line.is_empty() {
            self.status_line.clone()
        } else if self.connected {
            format!("HOST {}:{} \u{00b7} v{} \u{00b7} {} extensions \u{00b7} scene {}",
                    self.host_addr, self.host_port, self.host_version,
                    self.extensions.len(),
                    self.active().map(|s| s.name.clone()).unwrap_or_default())
        } else {
            format!("OFFLINE \u{00b7} no host at {}:{} \u{00b7} local layout",
                    self.host_addr, self.host_port)
        };
        let color = if self.connected { ACCENT_GREEN } else { ACCENT_YELLOW };
        let painter = ctx.layer_painter(egui::LayerId::new(
            egui::Order::Foreground, egui::Id::new("status-pill")));
        let font = mono(10.0);
        let w = text_width(&painter, &text, font.clone(), 0.5) + 28.0;
        let rect = egui::Rect::from_min_size(
            egui::pos2(screen.min.x + 24.0, screen.max.y - 30.0),
            egui::vec2(w, 20.0));
        painter.rect_filled(rect, 10.0, alpha(BG_SECONDARY, 220));
        painter.rect_stroke(rect, 10.0,
                            egui::Stroke::new(1.0_f32, alpha(color, 120)),
                            egui::StrokeKind::Inside);
        painter.circle_filled(rect.min + egui::vec2(12.0, 10.0), 3.5, color);
        draw_spaced(&painter, rect.min + egui::vec2(21.0, 4.0), &text,
                    font, TEXT_SECONDARY, 0.5);
    }

    fn palette_window(&mut self, ctx: &egui::Context) {
        egui::Window::new("palette").title_bar(false).resizable(false).order(egui::Order::Foreground)
            .anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, 90.0))
            .fixed_size(egui::vec2(560.0, 320.0))
            .frame(egui::Frame::new().fill(BG_SECONDARY)
                .stroke(egui::Stroke::new(1.0_f32, alpha(ACCENT_CYAN, 90)))
                .corner_radius(4.0).inner_margin(14.0))
            .show(ctx, |ui| {
                let rect = egui::Rect::from_min_size(ui.min_rect().min,
                                                     egui::vec2(532.0, 28.0));
                let mut q = std::mem::take(&mut self.palette_query);
                let resp = text_input(
                    ui, rect, &mut q,
                    "Search actions, workspaces, clipboard, snippets...",
                    false, "palette-search");
                if !resp.has_focus() { resp.request_focus(); }
                self.palette_query = q;
                ui.add_space(44.0);
                let mut actions: Vec<String> = self.scenes.iter()
                    .map(|sc| format!("Switch scene: {}", sc.name)).collect();
                actions.push("Open Marketplace".into());
                actions.push("Open Settings".into());
                actions.push("Reload host data".into());
                for e in &self.extensions {
                    actions.push(format!("Extension: {} v{}", e.name, e.version));
                }
                let query = self.palette_query.to_lowercase();
                for a in actions.iter().filter(|a| query.is_empty()
                    || a.to_lowercase().contains(&query)) {
                    let (r, resp) = ui.allocate_exact_size(
                        egui::vec2(532.0, 26.0), egui::Sense::click());
                    if resp.hovered() {
                        ui.painter().rect_filled(r, 2.0, alpha(ACCENT_CYAN, 20));
                    }
                    ui.painter().text(r.min + egui::vec2(8.0, 5.0),
                                      egui::Align2::LEFT_TOP, a,
                                      mono(12.0), TEXT_PRIMARY);
                    if resp.clicked() {
                        self.palette = false;
                        if let Some(name) = a.strip_prefix("Switch scene: ") {
                            if let Some(id) = self.scenes.iter()
                                .find(|sc| sc.name == name)
                                .map(|sc| sc.id.clone()) {
                                self.switch_scene(&id);
                            }
                        } else if a == "Open Marketplace" {
                            self.open_marketplace();
                        } else if a == "Open Settings" {
                            self.open_settings();
                        } else if a == "Reload host data" {
                            self.refresh_all();
                        }
                    }
                }
            });
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) { self.palette = false; }
    }
}


/// Custom-JS placeholder card: every widget is a value widget with no
/// action to fetch (the real UI is the extension's JS in the web shell).
fn is_custom_only(widgets: &[WidgetDef]) -> bool {
    !widgets.is_empty() && widgets.iter().all(|w| w.action.is_empty()
        && w.config_action.is_empty()
        && w.click_action.is_none()
        && w.children.is_empty()
        && !is_layout_kind(&w.kind)
        && !matches!(w.kind.as_str(),
                     "button" | "input" | "form" | "dropdown" |
                     "heading" | "title" | "paragraph" | "subtitle" |
                     "muted" | "caption" | "divider" | "spacer" | "image" |
                     "tiles" | "cards" | "chips" | "tags" | "checkbox" |
                     "toggle" | "switch" | "icon_button" | "iconbutton" |
                     "select" | "textarea" | "slider" | "range" | "icon" |
                     "field" | "text_entry" | "bar" | "gauge" | "count" |
                     "choice" | "media_list" | "audio_time" |
                     "image_grid" | "dot" | "array_editor" | "image_viewer" |
                     "canvas" | "status_text" |
                     "timeline" | "history" | "status" | "alert" | "notice"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn widget(kind: &str, action: &str) -> WidgetDef {
        WidgetDef {
            kind: kind.to_string(), action: action.to_string(),
            ..Default::default()
        }
    }

    #[test]
    fn custom_placeholder_widgets_have_nothing_to_fetch() {
        assert!(is_custom_only(&[widget("text", "")]));
        assert!(!is_custom_only(&[widget("text", "get_data")]));
        assert!(!is_custom_only(&[widget("button", "")]));
        assert!(!is_custom_only(&[widget("slider", "")]));
        assert!(!is_custom_only(&[widget("tiles", "")]));
        assert!(!is_custom_only(&[widget("checkbox", "")]));
        assert!(!is_custom_only(&[]));
    }

    #[test]
    fn vt_cursor_stays_on_its_row_and_hides_on_dectcem() {
        let mut screen = VtScreen::new(80, 24);
        screen.feed("root@host:~# ls\r\n\r\nfile.txt\r\nroot@host:~# ");
        assert_eq!((screen.cx, screen.cy), (13, 3));
        let rows = screen.paint_rows();
        // The blank row survives: the cursor paints on row 3, not row 2.
        assert_eq!(rows.len(), 4);
        assert_eq!(rows[1], "");
        assert_eq!(rows[3], "root@host:~#");
        assert!(screen.cursor_visible);
        assert!(!screen.cursor_initialized);
        screen.feed("\u{1b}[?25l");
        assert!(!screen.cursor_visible);
        screen.feed("\u{1b}[?25h");
        assert!(screen.cursor_visible);
        screen.feed("\u{1b}[?1049h");
        assert!(screen.cursor_initialized);
    }

    #[test]
    fn terminal_cursor_matches_xterm_focus_and_blink() {
        // Before the first focus xterm paints no cursor at all.
        assert_eq!(terminal_cursor_paint(false, false, true, true,
                                         "block", "outline"), None);
        // After focus, blur leaves the inactive outline.
        assert_eq!(terminal_cursor_paint(false, true, true, true,
                                         "block", "outline"),
                   Some("outline"));
        assert_eq!(terminal_cursor_paint(false, true, true, true,
                                         "block", "none"), None);
        // Focused blink disappears in the off-phase, no hollow box.
        assert_eq!(terminal_cursor_paint(true, true, true, false,
                                         "block", "outline"), None);
        assert_eq!(terminal_cursor_paint(true, true, true, true,
                                         "bar", "outline"), Some("bar"));
        assert!((terminal_row_height(13.0, Some(1.0)) - 15.34).abs() < 0.01);
        assert!((terminal_row_height(13.0, Some(1.2)) - 18.408).abs() < 0.01);
    }

    #[test]
    fn terminal_keys_encode_like_xterm() {
        let none = egui::Modifiers::default();
        assert_eq!(terminal_key_bytes(egui::Key::Enter, none).unwrap(), "\r");
        assert_eq!(terminal_key_bytes(egui::Key::Backspace, none).unwrap(),
                   "\u{7f}");
        assert_eq!(terminal_key_bytes(egui::Key::ArrowUp, none).unwrap(),
                   "\u{1b}[A");
        assert_eq!(terminal_key_bytes(egui::Key::Delete, none).unwrap(),
                   "\u{1b}[3~");
        let ctrl = egui::Modifiers { ctrl: true, ..Default::default() };
        assert_eq!(terminal_key_bytes(egui::Key::C, ctrl).unwrap(), "\u{3}");
        assert_eq!(terminal_key_bytes(egui::Key::K, ctrl).unwrap(), "\u{b}");
        let shift = egui::Modifiers { shift: true, ..Default::default() };
        assert_eq!(terminal_key_bytes(egui::Key::Tab, shift).unwrap(),
                   "\u{1b}[Z");
        assert!(terminal_key_bytes(egui::Key::A, none).is_none());
    }

    #[test]
    fn leaf_value_path_fallback_chain_picks_first_non_empty() {
        let mut w = widget("paragraph", "get_status");
        w.value_path = "paste.reason||paste.method".into();
        w.format = "No paste: {}".into();
        let with_reason = serde_json::json!({"paste": {
            "reason": "install xclip", "method": "none"}});
        assert_eq!(leaf_value_text(&w, &with_reason).unwrap(),
                   "No paste: install xclip");
        let empty_reason = serde_json::json!({"paste": {
            "reason": "", "method": "x11-xclip+xdotool"}});
        assert_eq!(leaf_value_text(&w, &empty_reason).unwrap(),
                   "No paste: x11-xclip+xdotool");
        let missing = serde_json::json!({"paste": {"method": "wayland"}});
        assert_eq!(leaf_value_text(&w, &missing).unwrap(),
                   "No paste: wayland");
        // Named placeholders: several live fields in one line.
        let mut multi = widget("paragraph", "get_brief");
        multi.value_path = "downloads.count".into();
        multi.format = "Downloads: {downloads.count} files - {downloads.bytes:bytes}".into();
        let brief = serde_json::json!({"downloads": {"count": 0, "bytes": 0}});
        assert_eq!(leaf_value_text(&multi, &brief).unwrap(),
                   "Downloads: 0 files - 0 B");
    }

    #[test]
    fn list_rows_read_title_body_or_name() {
        let items = serde_json::json!([
            {"id": 1, "title": "Shopping", "body": "milk"},
            {"id": 2, "name": "Project A"},
            "plain",
        ]);
        let rows = list_rows(Some(&items));
        assert_eq!(rows[0], ("Shopping".into(), "milk".into()));
        assert_eq!(rows[1].0, "Project A");
        assert_eq!(rows[2], (String::new(), "plain".into()));
        assert!(list_rows(Some(&serde_json::json!([]))).is_empty());
    }

    #[test]
    fn grid_cell_at_maps_pointer_to_cell() {
        let origin = egui::pos2(10.0, 20.0);
        // 3 columns, stride 50 (side 45 + gap 5), 7 slots.
        let at = |x: f32, y: f32| grid_cell_at(origin, 50.0, 3, 7,
                                             egui::pos2(x, y));
        assert_eq!(at(12.0, 22.0), Some(0));
        assert_eq!(at(112.0, 22.0), Some(2));   // third column
        assert_eq!(at(12.0, 72.0), Some(3));    // second row
        assert_eq!(at(12.0, 122.0), Some(6));   // last slot (row 2, col 0)
        assert_eq!(at(112.0, 122.0), None);     // row 2 col 2 is beyond 7 slots
        assert_eq!(at(9.0, 22.0), None);        // left of the grid
        assert_eq!(at(12.0, 19.0), None);       // above the grid
        assert_eq!(at(162.0, 22.0), None);      // col 3 does not exist
        assert_eq!(at(12.0, 172.0), None);      // row 3 beyond 7 slots
    }

    #[test]
    fn condition_match_empty_shorthands_follow_js_falsiness() {
        let m = |exp: serde_json::Value, act: serde_json::Value| {
            condition_match(&exp, &act)
        };
        // A zero count / disabled flag is empty, not present.
        assert!(m(serde_json::json!("$empty"), serde_json::json!(0)));
        assert!(m(serde_json::json!("$empty"), serde_json::json!(false)));
        assert!(m(serde_json::json!("$empty"), serde_json::json!([])));
        assert!(m(serde_json::json!("$empty"), serde_json::Value::Null));
        assert!(!m(serde_json::json!("$not_empty"), serde_json::json!(0)));
        assert!(m(serde_json::json!("$not_empty"), serde_json::json!(3)));
        assert!(m(serde_json::json!("$not_empty"),
                  serde_json::json!({"title": "x"})));
        assert!(!m(serde_json::json!("$not_empty"), serde_json::json!({})));
        // `!field` also holds when the field is missing or 0.
        assert!(m(serde_json::json!(false), serde_json::Value::Null));
        assert!(m(serde_json::json!(false), serde_json::json!(0)));
        assert!(!m(serde_json::json!(false), serde_json::json!(true)));
        assert!(m(serde_json::json!(true), serde_json::json!(true)));
        assert!(!m(serde_json::json!(true), serde_json::json!(false)));
    }

    #[test]
    fn grid_rows_are_content_sized_not_card_sized() {
        // Level buttons (29) + badge (24) + item (28) + summary (30)
        // in a 500px card: rows keep their content height instead of
        // stretching into giant bars.
        let heights = grid_row_heights(
            &[29.0, 24.0, 28.0, 30.0], &[0.0; 4], 1, 4, 500.0, 6.0);
        assert_eq!(heights, vec![29.0, 24.0, 28.0, 30.0]);
        // Leftover goes to grow rows only.
        let heights = grid_row_heights(
            &[29.0, 28.0], &[0.0, 1.0], 1, 2, 200.0, 6.0);
        assert_eq!(heights, vec![29.0, 165.0]);
        // Overflow shrinks proportionally to fit.
        let heights = grid_row_heights(
            &[100.0, 100.0], &[0.0; 2], 1, 2, 106.0, 6.0);
        assert_eq!(heights, vec![50.0, 50.0]);
        // Natural height ignores the available box.
        let heights = grid_row_heights(
            &[29.0, 24.0], &[0.0, 1.0], 1, 2, f32::INFINITY, 6.0);
        assert_eq!(heights, vec![29.0, 24.0]);
    }

    #[test]
    fn template_colour_is_not_a_colour() {
        assert!(parse_css_color_loose(
            "{{(0 === data.level) ? var(--accent) : transparent}}").is_none());
        assert!(parse_css_color_loose("var(--accent)").is_some());
    }

    #[test]
    fn scroll_column_grow_child_keeps_natural_height() {
        // Process table shape: one grow child (natural 290) inside a
        // scroll wrap taller than the content: it fills the box
        // instead of collapsing to zero and clipping the table.
        let mut h = vec![290.0];
        resolve_column_heights(&mut h, &[1.0], &[1.0], &[0.0],
                               500.0, 0.0, true);
        assert_eq!(h, vec![500.0]);
        // Content taller than the scroll box: natural height stands,
        // the container scrolls instead of shrinking the child.
        let mut h = vec![290.0];
        resolve_column_heights(&mut h, &[1.0], &[1.0], &[0.0],
                               200.0, 0.0, true);
        assert_eq!(h, vec![290.0]);
        // Fixed box overflow still shrinks, respecting minimums.
        let mut h = vec![100.0, 100.0];
        resolve_column_heights(&mut h, &[0.0, 0.0], &[1.0, 1.0],
                               &[80.0, 0.0], 120.0, 0.0, false);
        assert!(h[0] >= 80.0 && (h.iter().sum::<f32>() - 120.0).abs() < 0.5,
                "heights {h:?}");
    }

    #[test]
    fn sort_data_rows_numeric_and_descending() {
        let mut rows = vec![
            serde_json::json!({"name": "b", "cpu": 10.0}),
            serde_json::json!({"name": "a", "cpu": 2.0}),
        ];
        sort_data_rows(&mut rows, "-cpu");
        assert_eq!(rows[0]["name"], "b");
        sort_data_rows(&mut rows, "name");
        assert_eq!(rows[0]["name"], "a");
    }

    #[test]
    fn layout_schema_helpers_parse_css_like_props() {
        let style = serde_json::json!({
            "padding": "8px 10px", "gap": 6, "columns": 3, "rows": 2,
            "bg": "rgba(10, 20, 30, 0.5)", "border": "1px solid #2a2a5e",
            "radius": 8, "color": "var(--accent-cyan)", "font_size": "13px",
            "bold": true, "justify": "space-between", "align": "center"
        });
        let st = BoxStyle::parse(&style);
        assert_eq!((st.pad_t, st.pad_r, st.pad_b, st.pad_l), (8.0, 10.0, 8.0, 10.0));
        assert_eq!(st.gap, Some(6.0));
        assert_eq!((st.columns, st.rows), (Some(3), Some(2)));
        assert_eq!(st.bg, Some(egui::Color32::from_rgba_unmultiplied(10, 20, 30, 128)));
        assert_eq!(st.border, Some(egui::Color32::from_rgb(0x2a, 0x2a, 0x5e)));
        assert_eq!(st.border_w, Some(1.0));
        assert_eq!(st.color, Some(ACCENT_CYAN));
        assert_eq!(st.font_size, Some(13.0));
        assert!(st.bold);
        assert_eq!(st.justify, Some(Justify::SpaceBetween));
        // A bar's progress `fill` is not its box background; an
        // explicit `bg` beside it still is.
        let bar = BoxStyle::parse(&serde_json::json!({
            "track": "#0d1622", "fill": "#35d0a5"}));
        assert!(bar.bg_from_fill);
        let boxed_bar = BoxStyle::parse(&serde_json::json!({
            "bg": "#101820", "fill": "#35d0a5"}));
        assert!(!boxed_bar.bg_from_fill);
        let none = BoxStyle::parse(&serde_json::json!({"border": "none"}));
        assert_eq!(none.border_w, Some(0.0));
        assert_eq!(none.border, Some(egui::Color32::TRANSPARENT));
        let dashed = BoxStyle::parse(
            &serde_json::json!({"border": "1px dashed rgba(255,255,255,0.2)"}));
        assert!(dashed.border_dashed);
        assert_eq!(dashed.border_w, Some(1.0));
        // Declared :focus paint: border colour/width and the
        // box-shadow glow travel as their own style keys.
        let focused = BoxStyle::parse(&serde_json::json!({
            "border": "1px solid rgba(0,212,255,0.12)",
            "focus_border": "var(--accent-cyan)",
            "focus_glow": "rgba(0,212,255,0.1)",
            "focus_glow_blur": 6.0}));
        assert_eq!(focused.focus_border, Some(ACCENT_CYAN));
        assert_eq!(focused.focus_glow_blur, 6.0);
        assert_eq!(focused.focus_glow.map(|c| c.a()), Some(26));
        let ring = BoxStyle::parse(&serde_json::json!({
            "focus_border": "#a9f542", "focus_border_width": 2.0,
            "focus_glow_spread": 2.0}));
        assert_eq!(ring.focus_border_w, Some(2.0));
        assert_eq!(ring.focus_glow_spread, 2.0);
        // A dashed drop zone (2px, radius 12) curves at the corners:
        // no dash point sits in the square corner cut-out, and dashes
        // stay on the centreline inset by half the border width.
        let rect = egui::Rect::from_min_size(
            egui::pos2(0.0, 0.0), egui::vec2(200.0, 100.0));
        let segs = dashed_rounded_segments(rect, 2.0, 12.0);
        assert!(!segs.is_empty());
        for seg in &segs {
            for pt in seg {
                assert!(pt.x >= 0.99 && pt.x <= 199.01
                        && pt.y >= 0.99 && pt.y <= 99.01, "{pt:?}");
                // Outside the corner arcs' cut-out squares.
                let in_cut = |cx: f32, cy: f32, sx: f32, sy: f32| {
                    (pt.x - cx) * sx > 0.0 && (pt.y - cy) * sy > 0.0
                        && egui::pos2(cx, cy).distance(*pt) > 11.5
                };
                assert!(!in_cut(12.0, 12.0, -1.0, -1.0)
                        && !in_cut(188.0, 12.0, 1.0, -1.0)
                        && !in_cut(188.0, 88.0, 1.0, 1.0)
                        && !in_cut(12.0, 88.0, -1.0, 1.0),
                        "{pt:?}");
            }
        }
        assert_eq!(st.align, Some(Align::Center));
        assert_eq!(Len::Pct(50.0).resolve(300.0), 150.0);
        let row = WidgetDef {
            kind: "row".into(),
            children: vec![
                widget("button", ""),
                WidgetDef { kind: "column".into(),
                    children: vec![widget("text", "get_a")],
                    ..Default::default() },
            ],
            ..Default::default()
        };
        assert!(is_layout_widget(&row));
        assert!(!is_custom_only(&[row.clone()]));
        assert!(estimate_node_height(&row, 200.0) >= 18.0);
        let padded = WidgetDef {
            kind: "button".into(),
            style: serde_json::json!({"padding": "6px", "font_size": 11}),
            ..Default::default()
        };
        assert!(estimate_node_height(&padded, 200.0) >= 26.0);
    }

    #[test]
    fn padded_leaves_count_padding_once_and_empty_text_is_zero() {
        // Button padding 3px 9px, font 11: web box ~22px tall, not 28.
        let btn = WidgetDef {
            kind: "button".into(), label: "Dormir".into(),
            style: serde_json::json!({"padding": "3px 9px",
                                      "font_size": 11, "mono": false}),
            ..Default::default()
        };
        let h = estimate_node_height(&btn, 200.0);
        assert!(h > 20.0 && h < 24.0, "button height {h}");
        // Field padding 3px 7px, font 11: ~21px, not the fixed 26.
        let field = WidgetDef {
            kind: "field".into(),
            style: serde_json::json!({"padding": "3px 7px",
                                      "font_size": 11}),
            ..Default::default()
        };
        let h = estimate_node_height(&field, 200.0);
        assert!(h > 19.0 && h < 23.0, "field height {h}");
        // Empty static paragraph: no line box (web error/save lines).
        let empty = WidgetDef {
            kind: "paragraph".into(),
            style: serde_json::json!({"font_size": 10.5}),
            ..Default::default()
        };
        assert_eq!(estimate_node_height(&empty, 200.0), 0.0);
        let dynamic = WidgetDef {
            kind: "paragraph".into(), action: "get_config".into(),
            style: serde_json::json!({"font_size": 10.5}),
            ..Default::default()
        };
        assert!(estimate_node_height(&dynamic, 200.0) > 0.0);
        // icon_size/opacity style keys parse.
        let st = BoxStyle::parse(&serde_json::json!({
            "icon_size": 16, "opacity": 0.45}));
        assert_eq!(st.icon_size, Some(16.0));
        assert!((st.opacity - 0.45).abs() < 0.001);
        // Disabled opacity: declared 1.0 stays full white (plain
        // button, no :disabled rule), declared .55 dims to .55,
        // absent keeps the host widget-button 0.5.
        let full = BoxStyle::parse(&serde_json::json!({
            "disabled_opacity": 1.0, "bold": true, "mono": false}));
        assert_eq!(button_opacity(&full, true), 1.0);
        assert_eq!(button_opacity(&full, false), 1.0);
        assert_eq!(button_font(&full, 13.0).family,
                   egui::FontFamily::Name("bold".into()));
        let dimmed = BoxStyle::parse(&serde_json::json!({
            "disabled_opacity": 0.55}));
        assert!((button_opacity(&dimmed, true) - 0.55).abs() < 0.001);
        assert_eq!(button_opacity(&dimmed, false), 1.0);
        let legacy = BoxStyle::parse(&serde_json::json!({}));
        assert_eq!(button_opacity(&legacy, true), 0.5);
        // dim() on a translucent colour scales premultiplied
        // channels once: rgba(255,255,255,0.1) at 0.45 keeps
        // r=a=11 (a visible disabled box), not r=1 (double
        // premultiply, box gone).
        let ghost = parse_css_color("rgba(255, 255, 255, 0.1)").unwrap();
        let dimmed_ghost = dim(ghost, 0.45);
        assert_eq!(dimmed_ghost.a(), 11);
        assert_eq!(dimmed_ghost.r(), 11);
        assert_eq!(dim(egui::Color32::WHITE, 0.5).a(), 127);
    }

    #[test]
    fn declarative_css_style_value_paths_and_templates() {
        let st = BoxStyle::parse(&serde_json::json!({
            "flex": "1 1 0%", "wrap": true, "min_width": "80px",
            "padding": "9px 11px 8px 11px",
            "background": "linear-gradient(150deg, #171b23 0%, #12151b 100%)"
        }));
        assert_eq!(st.grow, 1.0);
        assert_eq!(st.basis, Some(Len::Pct(0.0)));
        assert!(st.wrap);
        assert_eq!((st.pad_t, st.pad_r, st.pad_b, st.pad_l),
                   (9.0, 11.0, 8.0, 11.0));
        assert!(st.bg.is_some());
        let w = WidgetDef {
            value_path: "snapshot.brightness|div:2.55,round:0".into(),
            format: "RGB {}%".into(),
            ..Default::default()
        };
        let v = serde_json::json!({"snapshot": {"brightness": 13}});
        assert_eq!(leaf_value_text(&w, &v).as_deref(), Some("RGB 5%"));
        // Epoch seconds get a UTC date via `|date` / `|datetime`.
        assert_eq!(fmt_epoch_utc(0), ("01/01/1970".into(), "00:00".into()));
        assert_eq!(fmt_epoch_utc(1797784179),
                   ("20/12/2026".into(), "16:29".into()));
        let wd = WidgetDef { value_path: "checked_at|datetime".into(),
            format: "\u{00da}ltimo chequeo: {}".into(), ..Default::default() };
        assert_eq!(leaf_value_text(&wd,
                    &serde_json::json!({"checked_at": 1797784179})).as_deref(),
                   Some("\u{00da}ltimo chequeo: 20/12/2026 16:29"));
        assert_eq!(leaf_value_text(&wd,
                    &serde_json::json!({"checked_at": 0})).as_deref(),
                   Some("\u{00da}ltimo chequeo: nunca"));
        // Crop fractions: top-left and size fraction, clamped.
        assert_eq!(crop_fractions(128.0, 128.0, 384.0, 384.0, 512.0, 512.0),
                   (0.25, 0.25, 0.5));
        assert_eq!(crop_fractions(-10.0, -10.0, 400.0, 300.0, 200.0, 100.0),
                   (0.0, 0.0, 1.0));
        let wc = WidgetDef { value_path: "$count".into(),
            format: "{} notes".into(), ..Default::default() };
        assert_eq!(leaf_value_text(&wc, &serde_json::json!([1, 2])).as_deref(),
                   Some("2 notes"));
        assert_eq!(apply_item_template("{updated:preview10}  {body:preview50}",
                    &serde_json::json!({"updated": "2026-09-04T12:00:00",
                                        "body": "sdsx"})),
                   "2026-09-04  sdsx");
        assert_eq!(apply_item_template("{modified:date}",
                    &serde_json::json!({"modified": "2026-10-22T10:00:00"})),
                   "22/10/2026");
        assert!(condition_match(&serde_json::json!(["downloading", "cancelling"]),
                                &serde_json::json!("downloading")));
        assert!(!condition_match(&serde_json::json!(["downloading"]),
                                 &serde_json::json!("idle")));
        assert_eq!(condition_match(&serde_json::json!("1"),
                                   &serde_json::json!(1)),true);
        for kind in ["field", "bar", "count", "status_text", "tiles", "icon_button"] {
            assert!(is_layout_widget(&WidgetDef { kind: kind.into(),
                                                   ..Default::default() }));
        }
    }

    #[test]
    fn nested_conditional_template_chip_geometry() {
        // Workspace app chip: geometry arm nests placeholders and
        // `x != null` keeps a window at the screen edge (x = 0).
        let tmpl = "{label}{window.x!=null? \u{b7} {window.x},{window.y} \
                    {window.w}\u{d7}{window.h}:}";
        let with_geo = serde_json::json!({"label": "code",
            "window": {"x": 0, "y": 20, "w": 1200, "h": 800}});
        assert_eq!(apply_item_template(tmpl, &with_geo),
                   "code \u{b7} 0,20 1200\u{d7}800");
        let no_geo = serde_json::json!({"label": "terminal"});
        assert_eq!(apply_item_template(tmpl, &no_geo), "terminal");
        let null_geo = serde_json::json!({"label": "godot",
            "window": {"x": null}});
        assert_eq!(apply_item_template(tmpl, &null_geo), "godot");
    }

    #[test]
    fn select_width_counts_padding_once() {
        // Totals (body + pad_h) against Chrome boxes measured with
        // the shell font stack, longest option at CSS advance width:
        // buscador Documentos 79.9 -> 114 and Cualquier fecha 98.1
        // -> 133 (padding 6px), dictado Español 49.2 -> 82 (5px),
        // tiempo 25 at 15.2 -> 58 (5px 10px).
        for (longest, pad_h, want) in [(79.9, 12.0, 114.4),
                                       (98.1, 12.0, 132.6),
                                       (49.2, 10.0, 81.7),
                                       (15.2, 20.0, 57.7)] {
            let got = select_body_width(longest, pad_h, 700.0) + pad_h;
            assert!((got - want).abs() < 0.05, "{got} vs {want}");
        }
        // 48px floor is on the total box, not the body.
        assert_eq!(select_body_width(5.0, 20.0, 700.0) + 20.0, 48.0);
        assert_eq!(select_body_width(5.0, 10.0, 700.0) + 10.0, 48.0);
    }

    #[test]
    fn select_box_height_matches_ua_content() {
        // Chrome: 13.333px sans select, padding 6px -> 34px box
        // (buscador); padding 5px -> 32px (dictado/tiempo). The old
        // shared 1.2em control formula gave 30/28.
        let buscador = BoxStyle::parse(&serde_json::json!({
            "padding": "6px", "font_size": 13.333, "mono": false,
            "border": "1px solid #2a3a4a"}));
        assert!((select_box_height(&buscador, 700.0) - 34.0).abs() < 0.01);
        let dictado = BoxStyle::parse(&serde_json::json!({
            "padding": "5px", "font_size": 13.333, "mono": false,
            "border": "1px solid #2a3a4a"}));
        assert!((select_box_height(&dictado, 700.0) - 32.0).abs() < 0.01);
        // Mono 11px, padding 5px -> 27px; explicit height wins.
        let mono_sel = BoxStyle::parse(&serde_json::json!({
            "padding": "5px 8px", "font_size": 11, "mono": true,
            "border": "1px solid #2a3a4a"}));
        assert!((select_box_height(&mono_sel, 700.0) - 26.96).abs() < 0.01);
        let fixed = BoxStyle::parse(&serde_json::json!({
            "padding": "6px", "font_size": 13.333, "mono": false,
            "height": 26}));
        assert_eq!(select_box_height(&fixed, 700.0), 26.0);
    }

    #[test]
    fn header_icon_fits_content_box_and_text_inherits_primary() {
        // metadata_stripper reset: 30x30 header button, padding
        // 4px 10px, feather width 16. The web flex item squeezes
        // to a 10px glyph; the header painter drew 16px.
        let st = BoxStyle::parse(&serde_json::json!({
            "width": 30, "height": 30, "padding": "4px 10px",
            "icon_size": 16}));
        let rect = egui::Rect::from_min_size(
            egui::pos2(0.0, 0.0), egui::vec2(30.0, 30.0));
        assert_eq!(icon_glyph_fit(rect, &st, 16.0), 10.0);
        // No padding: the declared icon size stands.
        let bare = BoxStyle::parse(&serde_json::json!({}));
        assert_eq!(icon_glyph_fit(rect, &bare, 16.0), 16.0);
        // morning_brief date: no declared colour is shell-body
        // inheritance (--text-primary), not the secondary ink.
        assert_eq!(text_default_color("paragraph"), TEXT_PRIMARY);
        assert_eq!(text_default_color("heading"), TEXT_PRIMARY);
        assert_eq!(text_default_color("muted"), TEXT_SECONDARY);
        assert_eq!(text_default_color("caption"), TEXT_SECONDARY);
    }

    #[test]
    fn dynamic_select_options_unwrap_value_key() {
        // JS reads r.value.extensions; host value is already unwrapped.
        let w = WidgetDef {
            kind: "select".into(),
            data_key: "value.extensions".into(),
            style: serde_json::json!({
                "option_label_template": "{name} \u{b7} v{version}",
                "option_value_field": "id"}),
            ..Default::default()
        };
        let v = serde_json::json!({"extensions": [
            {"id": "msd_deck", "name": "MSD Deck", "version": "0.1"},
            {"id": "native_converter", "name": "Native Converter",
             "version": "1.0.0"}]});
        let options = dynamic_select_options(&v, &w);
        assert_eq!(options.len(), 2);
        assert_eq!(options[0].0, "MSD Deck \u{b7} v0.1");
        assert_eq!(options[0].1, serde_json::json!("msd_deck"));
    }

    #[test]
    fn svg_paths_become_segments() {
        let segs = svg_path_segments("M0 0 L10 0 L10 10");
        assert_eq!(segs.len(), 2);
        assert_eq!(segs[0], ((0.0, 0.0), (10.0, 0.0)));
        let rel = svg_path_segments("m5 5 l5 0");
        assert_eq!(rel[0], ((5.0, 5.0), (10.0, 5.0)));
        assert!(!svg_path_segments("M0 0 C0 10 10 10 10 0").is_empty());
    }

    #[test]
    fn line_segments_read_shapes() {
        let value = serde_json::json!({"links": [
            {"x1": 0, "y1": 0, "x2": 10, "y2": 5},
            {"d": "M1 1 L4 4"},
            {"points": [[0, 0], [2, 2], [4, 0]]}
        ]});
        let style = serde_json::json!({"data_key": "links", "color": "#ff0000"});
        let segs = line_segments(&value, &style, None, None);
        assert!(segs.len() >= 4, "got {}", segs.len());
    }

    #[test]
    fn find_graph_prefers_selected_graph() {
        let value = serde_json::json!({
            "npc": "b", "conv": "k2",
            "graphs": {
                "a": {"k1": {"nodes": {"x": {"x": 0, "y": 0}}, "links": []}},
                "b": {"k2": {"nodes": {"y": {"x": 5, "y": 5}}, "links": []}}
            }
        });
        let (nodes, _) = find_graph(&value, 0, None, None).unwrap();
        assert!(nodes.get("y").is_some());
        assert!(nodes.get("x").is_none());
    }

    #[test]
    fn line_segments_joins_nodes_and_links() {
        let value = serde_json::json!({"graph": {
            "nodes": {"a": {"x": 0, "y": 0}, "b": {"x": 10, "y": 10}},
            "links": [{"from": "a", "to": "b"}]
        }});
        let segs = line_segments(&value, &serde_json::json!({}), None, None);
        assert_eq!(segs.len(), 1);
        assert_eq!(segs[0].a, (0.0, 0.0));
        assert_eq!(segs[0].b, (10.0, 10.0));
    }

    #[test]
    fn image_grid_cell_colors_resolve_by_key() {
        let colors = serde_json::json!({"0": "#ff0000", "a": "#00ff00"});
        let fallback = egui::Color32::BLACK;
        assert_eq!(cell_color(Some(&colors), "{key}", "0", 0, fallback),
                   egui::Color32::from_rgb(255, 0, 0));
        assert_eq!(cell_color(Some(&colors), "{key}", "a", 1, fallback),
                   egui::Color32::from_rgb(0, 255, 0));
        assert_eq!(cell_color(Some(&colors), "", "a", 1, fallback), fallback);
        assert_eq!(cell_color(None, "{key}", "0", 0, fallback), fallback);
        let wrapped = serde_json::json!({"value": {"0": "#ff0000"}});
        assert_eq!(cell_color(Some(&wrapped), "{key}", "0", 0, fallback),
                   egui::Color32::from_rgb(255, 0, 0));
        let nested = serde_json::json!({"active": "dev",
                                        "profiles": {"dev": {"slots": {"0": {"color": "#00ff00", "label": "Play"}}}}});
        assert_eq!(cell_color(Some(&nested), "profiles.{active}.slots.{key}.color",
                              "0", 0, fallback),
                   egui::Color32::from_rgb(0, 255, 0));
        assert_eq!(cell_label(Some(&nested),
                              "profiles.{active}.slots.{key}.label", "0", 0), "Play");
    }

    #[test]
    fn image_grid_array_payloads_thumbs_win_and_maps_stay_maps() {
        // Gallery get_config shape: 6 placeholders, thumbs per cell.
        let cfg = serde_json::json!({
            "per_row": 3,
            "images": ["/ext-data/image_gallery/images/placeholder-1.jpg",
                       "/ext-data/image_gallery/images/placeholder-2.jpg"],
            "thumbs": ["/ext-data/image_gallery/thumbs/placeholder-1.thumb.jpg", ""],
            "linked_folders": [], "syncing": false});
        let cells = image_grid_array(&cfg).unwrap();
        assert_eq!(cells, vec![
            "/ext-data/image_gallery/thumbs/placeholder-1.thumb.jpg",
            "/ext-data/image_gallery/images/placeholder-2.jpg"]);
        assert_eq!(image_grid_columns(&cfg), Some(3));
        // Bare array of objects.
        let arr = serde_json::json!([{"url": "/a.png"}, {"thumb": "/b.jpg"}]);
        assert_eq!(image_grid_array(&arr).unwrap(), vec!["/a.png", "/b.jpg"]);
        // MSD slot map / icon pack: not an array payload.
        let map = serde_json::json!({"0": "data:image/png;base64,x",
                                     "1": "data:image/png;base64,y"});
        assert!(image_grid_array(&map).is_none());
        let named = serde_json::json!({"play": "data:image/png;base64,x"});
        assert!(image_grid_array(&named).is_none());
        assert!(image_grid_array(&serde_json::json!({"per_row": 3})).is_none());
    }

    #[test]
    fn jpeg_photos_decode_and_cover_uv_crops() {
        // Encode a JPEG in-memory: decoding it proves the jpeg
        // feature (png-only left gallery thumbs as grey tiles).
        let img = image::RgbImage::from_pixel(8, 4, image::Rgb([200, 30, 30]));
        let mut bytes: Vec<u8> = Vec::new();
        image::codecs::jpeg::JpegEncoder::new(&mut bytes)
            .encode_image(&img).unwrap();
        let back = image::load_from_memory(&bytes).unwrap();
        assert_eq!((back.width(), back.height()), (8, 4));
        // 640x420 into a 4/3 cell: crop width, centred.
        let uv = cover_uv(egui::vec2(640.0, 420.0), egui::vec2(120.0, 90.0));
        assert!(uv.min.x > 0.0 && uv.max.x < 1.0);
        assert_eq!((uv.min.y, uv.max.y), (0.0, 1.0));
        let uv = cover_uv(egui::vec2(100.0, 100.0), egui::vec2(120.0, 90.0));
        assert_eq!((uv.min.x, uv.max.x), (0.0, 1.0));
        assert!(uv.min.y > 0.0);
        assert_eq!(parse_aspect(&serde_json::json!({"aspect_ratio": "4/3"})),
                   Some(4.0 / 3.0));
    }

    #[test]
    fn hold_button_press_release_leave() {
        use HoldPhase::*;
        use HoldState::*;
        assert_eq!(hold_transition(Idle, true, true), (Held, Some(Press)));
        assert_eq!(hold_transition(Held, true, true), (Held, None));
        assert_eq!(hold_transition(Held, false, true),
                   (Idle, Some(Release)));
        // Slide off while held: release, and no re-press on re-entry
        // until the pointer actually comes up.
        assert_eq!(hold_transition(Held, true, false),
                   (Suppressed, Some(Release)));
        assert_eq!(hold_transition(Suppressed, true, true),
                   (Suppressed, None));
        assert_eq!(hold_transition(Suppressed, false, false), (Idle, None));
        assert_eq!(hold_transition(Idle, false, true), (Idle, None));
    }

    #[test]
    fn process_emoji_paints_at_the_icon_cell_font_size() {
        // Widget `.proc-icon` is 14px, modal 16px; a flat 16 made
        // widget rows read bigger than the web's.
        assert_eq!(process_emoji_px(Some(14.0)), 14.0);
        assert_eq!(process_emoji_px(Some(16.0)), 16.0);
        assert_eq!(process_emoji_px(None), 16.0);
    }

    #[test]
    fn data_table_groups_by_name_with_counter_and_sums() {
        let rows = vec![
            serde_json::json!({"pid": 1, "name": "chrome", "cpu": 10.0, "mem": 2.0, "disk": 100.0}),
            serde_json::json!({"pid": 2, "name": "code", "cpu": 30.0, "mem": 5.0, "disk": 0.0}),
            serde_json::json!({"pid": 3, "name": "chrome", "cpu": 5.0, "mem": 1.0, "disk": 50.0}),
        ];
        let spec = vec![
            serde_json::json!({"field": "name", "icon_action": "get_process_icon",
                               "icon_key": "name", "icon_payload": {"pid": "{pid}"}}),
            serde_json::json!({"field": "name"}),
            serde_json::json!({"field": "cpu"}),
            serde_json::json!({"field": "mem"}),
            serde_json::json!({"field": "disk"}),
            serde_json::json!({"field": "pid", "action": "kill_process"}),
        ];
        let (group_by, sums) = table_group_spec(
            &serde_json::json!({}), &spec, &rows).unwrap();
        assert_eq!(group_by, "name");
        assert_eq!(sums, vec!["cpu", "mem", "disk"]);
        // Collapsed: code (30) sorts above chrome group (15 total).
        let out = group_data_rows(rows.clone(), &group_by, &sums,
                                  Some("-cpu"), &|_| false);
        assert_eq!(out.len(), 2);
        assert_eq!(out[0]["name"], "code");
        assert_eq!(out[1]["name"], "chrome");
        assert_eq!(out[1]["_count"], 2);
        assert_eq!(out[1]["cpu"], 15.0);
        assert_eq!(out[1]["disk"], 150.0);
        assert_eq!(out[1]["pid"], "");
        assert_eq!(out[1]["_members"].as_array().unwrap().len(), 2);
        // Expanded chrome: children follow with pids and index.
        let out = group_data_rows(rows, &group_by, &sums, Some("-cpu"),
                                  &|k| k == "chrome");
        assert_eq!(out.len(), 4);
        assert_eq!(out[2]["pid"], 1);
        assert_eq!(out[2]["_index"], 1);
        assert_eq!(out[3]["pid"], 3);
        // Opt-out and non-process tables stay ungrouped.
        assert!(table_group_spec(&serde_json::json!({"group_by": false}),
                                 &spec, &out).is_none());
        let plain = vec![serde_json::json!({"field": "name"})];
        assert!(table_group_spec(&serde_json::json!({}), &plain, &out)
            .is_none());
        // Explicit spec wins.
        let (g, s) = table_group_spec(
            &serde_json::json!({"group_by": "user", "group_sum": ["cpu"]}),
            &plain, &out).unwrap();
        assert_eq!((g.as_str(), s.len()), ("user", 1));
        assert_eq!(initial_tile("chrome.exe").1, "C");
        assert_eq!(initial_tile("").1, "?");
        assert_eq!(initial_tile("firefox"), initial_tile("Firefox"));
        // Web getProcessIcon categories, not initial tiles.
        assert_eq!(process_emoji("chrome"), "🌐");
        assert_eq!(process_emoji("python"), "⚙️");
        assert_eq!(process_emoji("systemd-journald"), "⚡");
        assert_eq!(process_emoji("bash"), "💻");
        assert_eq!(process_emoji("hatch"), "⚪");
        // Header total formats.
        let sys = serde_json::json!({"system": {
            "cpu": 1.54, "ram": 91.64,
            "ram_used": 7_700_000_000u64, "ram_total": 8_400_000_000u64}});
        assert_eq!(apply_item_template(
            "{system.ram:.1}% ({system.ram_used:gb1}/{system.ram_total:gb1} GB) MEM%",
            &sys), "91.6% (7.7/8.4 GB) MEM%");
    }

    #[test]
    fn margins_auto_and_footer_pin() {
        let st = BoxStyle::parse(&serde_json::json!({
            "margin": "auto 0 4px", "margin_left": "auto"}));
        assert_eq!(st.margin_t, Margin::Auto);
        assert_eq!(st.margin_b, Margin::Px(4.0));
        assert_eq!(st.margin_l, Margin::Auto);
        let st = BoxStyle::parse(&serde_json::json!({"margin_top": "auto"}));
        assert!(st.margin_t.is_auto());
        let st = BoxStyle::parse(&serde_json::json!({"pin": "bottom"}));
        assert!(st.pin_bottom);
        assert_eq!(auto_margin_shares(100.0, &[true, false, true]),
                   vec![50.0, 0.0, 50.0]);
        assert_eq!(auto_margin_shares(0.0, &[true]), vec![0.0]);
        let ids = vec!["head".to_string(), "dg-foot_then".to_string()];
        assert_eq!(footer_pin_index(&ids, true, false, false, 80.0), Some(1));
        assert_eq!(footer_pin_index(&ids, false, false, false, 80.0), None);
        assert_eq!(footer_pin_index(&ids, true, true, false, 80.0), None);
        assert_eq!(footer_pin_index(&ids, true, false, false, 0.0), None);
        let ids = vec!["head".to_string(), "body".to_string()];
        assert_eq!(footer_pin_index(&ids, true, false, false, 80.0), None);
    }

    #[test]
    fn style_when_merges_matching_state() {
        let style = serde_json::json!({
            "bg": "#111111",
            "style_when": {"$state:sort": {
                "name": {"bg": "#222222", "border": "#00d4ff"},
                "*": {"bg": "#333333"}
            }}
        });
        let mut inputs = std::collections::HashMap::new();
        inputs.insert("ext/state/sort".to_string(), "name".to_string());
        let merged = merge_style_when(&style, &inputs, "ext", None,
                                      &std::collections::HashMap::new(),
                                      &std::collections::HashMap::new());
        assert_eq!(merged["bg"], "#222222");
        assert_eq!(merged["border"], "#00d4ff");
        assert!(merged.get("style_when").is_none());
        let other = merge_style_when(&style, &inputs, "other", None,
                                     &std::collections::HashMap::new(),
                                     &std::collections::HashMap::new());
        assert_eq!(other["bg"], "#333333");
        let slot_style = serde_json::json!({"style_when": {"$slot:item.open": {
            "1": {"bg": "#123456"}}}});
        let mut slots = std::collections::HashMap::new();
        slots.insert("ext/item".to_string(), serde_json::json!({"open": "1"}));
        let from_slot = merge_style_when(&slot_style, &inputs, "ext", None,
                                         &std::collections::HashMap::new(), &slots);
        assert_eq!(from_slot["bg"], "#123456");
    }

    #[test]
    fn data_condition_paths_resolve() {
        let value = serde_json::json!({"test": {"quest_done": true}, "n": 3});
        assert_eq!(condition_data_value(&value, "test.quest_done"),
                   serde_json::json!(true));
        assert_eq!(condition_data_value(&value, "n"), serde_json::json!(3));
        assert_eq!(condition_data_value(&value, ""), value);
    }

    #[test]
    fn color_when_reads_state() {
        let style = serde_json::json!({"color_when": {"$state:sort": {
            "name": "#00d4ff", "-name": "#ffd166", "*": "#7a8ba8"}}});
        let mut inputs = std::collections::HashMap::new();
        inputs.insert("ext/state/sort".to_string(), "-name".to_string());
        assert_eq!(resolve_color_when(&style, &inputs, "ext", egui::Color32::WHITE),
                   egui::Color32::from_rgb(255, 209, 102));
        assert_eq!(resolve_color_when(&style, &inputs, "other", egui::Color32::WHITE),
                   egui::Color32::from_rgb(0x7a, 0x8b, 0xa8));
    }

    #[test]
    fn repeat_item_scope_suffixes_ids_and_state() {
        let mut w = WidgetDef {
            id: "row".into(),
            kind: "details".into(),
            style: serde_json::json!({"visible_when": {"$state:expanded": "1"}}),
            state_key: "sort".into(),
            children: vec![WidgetDef { id: "inner".into(), ..Default::default() }],
            ..Default::default()
        };
        scope_item_ids(&mut w, "proc-1");
        assert_eq!(w.id, "row@proc-1");
        assert_eq!(w.children[0].id, "inner@proc-1");
        assert_eq!(w.state_key, "sort@proc-1");
        assert_eq!(w.style["visible_when"]["$state:expanded@proc-1"], "1");
        assert!(w.style.get("$state:expanded").is_none());
    }

    #[test]
    fn multi_select_toggles_items() {
        let mut list = Vec::new();
        let a = serde_json::json!({"id": "x", "manager": "winget"});
        let b = serde_json::json!({"id": "y", "manager": "scoop"});
        toggle_selected(&mut list, &a);
        toggle_selected(&mut list, &b);
        assert_eq!(list.len(), 2);
        toggle_selected(&mut list, &a);
        assert_eq!(list, vec![b.clone()]);
    }

    #[test]
    fn templated_slot_paths_resolve_inputs_and_source_fields() {
        let v = serde_json::json!({
            "active": "Main",
            "profiles": {"Main": {"slots": {"7": {"label": "L", "actions": [{"type": "launch"}]}}}}
        });
        let mut inputs = HashMap::new();
        inputs.insert("msd/ed_key".to_string(), "7".to_string());
        let got = resolve_path_templated(&v, "profiles.{@active}.slots.{ed_key}.actions",
                                         &inputs, "msd").unwrap();
        assert_eq!(got, &serde_json::json!([{"type": "launch"}]));
        assert!(resolve_path_templated(&v, "profiles.{@active}.slots.{nope}.actions",
                                       &inputs, "msd").is_none());
    }

    #[test]
    fn leaf_text_and_conditions_follow_input_indexed_paths() {
        // `models[lang.value].label` on the web: the model row follows
        // the language select, in the label and in visible_when alike.
        let v = serde_json::json!({"models": {
            "es": {"ready": false, "label": "Español (small, 38 MB)"},
            "en": {"ready": true, "label": "English (small)"}}});
        let mut inputs = HashMap::new();
        inputs.insert("dictado_global/dg-lang".to_string(), "es".to_string());
        let w = WidgetDef {
            value_path: "models.{dg-lang}.label".into(),
            format: "Modelo no descargado: {models.{dg-lang}.label}"
                .into(),
            ..Default::default()
        };
        assert_eq!(
            leaf_value_text_ctx(&w, &v, Some((&inputs, "dictado_global")))
                .as_deref(),
            Some("Modelo no descargado: Español (small, 38 MB)"));
        assert_eq!(
            resolve_path_templated(&v, "models.{dg-lang}.ready",
                                   &inputs, "dictado_global"),
            Some(&serde_json::json!(false)));
    }

    #[test]
    fn qr_svg_paths_become_module_rects() {
        // shape of qr_svg.py output: one subpath per dark module
        let rects = qr_rects("M4 4h1v1h-1zM5 4h1v1h-1zM10 4h1v1h-1z");
        assert_eq!(rects.len(), 3);
        assert_eq!(rects[0], egui::Rect::from_min_max(
            egui::pos2(4.0, 4.0), egui::pos2(5.0, 5.0)));
        assert_eq!(rects[2].min, egui::pos2(10.0, 4.0));
        // spaces between command and numbers, and multi-digit coordinates
        assert_eq!(qr_rects("M 12 9 h 1 v 1 h -1 z").len(), 1);
        assert_eq!(qr_rects("M 12 9 h 1 v 1 h -1 z")[0].min,
                   egui::pos2(12.0, 9.0));
    }

    #[test]
    fn cover_uv_centre_crops_longer_axis() {
        // 320x180 capture into a 56x34 history thumb (object-fit
        // cover): full height, centred horizontal crop.
        let uv = cover_uv(egui::vec2(320.0, 180.0), egui::vec2(56.0, 34.0));
        assert_eq!(uv.min.y, 0.0);
        assert_eq!(uv.max.y, 1.0);
        assert!(uv.min.x > 0.0 && uv.max.x < 1.0);
        assert!((uv.width() - (56.0 / 34.0) / (320.0 / 180.0)).abs() < 0.001);
        let same = cover_uv(egui::vec2(56.0, 34.0), egui::vec2(56.0, 34.0));
        assert_eq!(same, egui::Rect::from_min_max(
            egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)));
    }

    #[test]
    fn image_editor_composites_and_encodes_png() {
        let (w, h) = (20usize, 10usize);
        let rgba = vec![255u8; w * h * 4];
        let strokes = vec![ImgStroke {
            tool: ImgTool::Rect,
            pts: vec![egui::pos2(2.0, 2.0), egui::pos2(10.0, 8.0)],
            color: ACCENT_RED,
        }];
        let (rgba, _, _) = draw_strokes(&rgba, w, h, &strokes);
        let at = |x: usize, y: usize| {
            let i = (y * w + x) * 4;
            (rgba[i], rgba[i + 1], rgba[i + 2])
        };
        assert_eq!(at(2, 2), (ACCENT_RED.r(), ACCENT_RED.g(), ACCENT_RED.b()));
        assert_eq!(at(6, 2), (ACCENT_RED.r(), ACCENT_RED.g(), ACCENT_RED.b()));
        assert_eq!(at(6, 5), (255, 255, 255)); // interior untouched
        let png = encode_png(&rgba, w as u32, h as u32).unwrap();
        assert_eq!(&png[..4], b"\x89PNG");
        // roundtrip through the decoder used for editor sources
        let back = image::load_from_memory(&png).unwrap().to_rgba8();
        assert_eq!(back.dimensions(), (w as u32, h as u32));
        // blur softens a hard edge; crop changes the output size
        let mut checker = vec![0u8; w * h * 4];
        for y in 0..h { for x in 0..w {
            let v = if (x / 2 + y / 2) % 2 == 0 { 255 } else { 0 };
            let i = (y * w + x) * 4;
            checker[i] = v; checker[i + 1] = v; checker[i + 2] = v; checker[i + 3] = 255;
        }}
        let blur = vec![ImgStroke { tool: ImgTool::Blur,
            pts: vec![egui::pos2(0.0, 0.0), egui::pos2(w as f32, h as f32)],
            color: ACCENT_RED }];
        let (blurred, _, _) = draw_strokes(&checker, w, h, &blur);
        let spread = |b: &[u8]| b.chunks(4).map(|c| c[0] as i32).collect::<Vec<_>>();
        let mid = spread(&blurred)[w * 5 + 10];
        assert!(mid > 0 && mid < 255, "blurred midpoint {mid}");
        let crop = vec![ImgStroke { tool: ImgTool::Crop,
            pts: vec![egui::pos2(4.0, 2.0), egui::pos2(14.0, 8.0)],
            color: ACCENT_RED }];
        let (_, cw, ch) = draw_strokes(&checker, w, h, &crop);
        assert_eq!((cw, ch), (10, 6));
    }

    #[test]
    fn vt_screen_replays_cursor_addressed_output() {
        let mut vt = VtScreen::new(20, 5);
        vt.feed("\u{1b}[2Jhola\r\nmundo");
        let t = vt.text();
        assert!(t.contains("hola"), "{t:?}");
        assert!(t.contains("mundo"), "{t:?}");
        vt.feed("\u{1b}[1;1HL1");
        assert!(vt.text().starts_with("L1"), "{:?}", vt.text());
        vt.feed("\u{1b}[2J\u{1b}[1;1Hlimpio");
        assert_eq!(vt.text(), "limpio");
        // overwrite in place like a shell prompt
        vt.feed("\r\n$ abc\r\n$ xyz");
        assert!(vt.text().contains("$ xyz"), "{:?}", vt.text());
    }

    #[test]
    fn ansi_sequences_are_stripped_from_pty_output() {
        assert_eq!(strip_ansi("\u{1b}[0;96mhola\u{1b}[0m mundo"), "hola mundo");
        assert_eq!(strip_ansi("a\u{1b}[4;1Hb"), "ab");
        assert_eq!(strip_ansi("\u{1b}]0;title\u{7}text"), "text");
        assert_eq!(strip_ansi("line\r\nnext"), "line\nnext");
    }

    #[test]
    fn base64_roundtrip_and_mime() {
        for raw in [b"".as_slice(), b"f", b"fo", b"foo", b"foob", b"fooba", b"foobar"] {
            let enc = encode_base64(raw);
            assert_eq!(decode_base64(&enc).unwrap(), raw);
        }
        assert_eq!(encode_base64(b"foobar"), "Zm9vYmFy");
        assert_eq!(mime_for_name("a.PNG"), "image/png");
        assert_eq!(mime_for_name("m.glb"), "model/gltf-binary");
        assert_eq!(mime_for_name("x.bin"), "application/octet-stream");
        assert_eq!(decode_base64(&encode_base64(&[0u8, 255, 128, 7])).unwrap(),
                   vec![0u8, 255, 128, 7]);
    }

    #[test]
    fn table_cell_format_filter_and_data_templates() {
        // Web template formats: toFixed percent, formatDisk, glyph.
        assert_eq!(format_table_cell(&serde_json::json!(0), "{:.1}%"), "0.0%");
        assert_eq!(format_table_cell(&serde_json::json!(12.34), "{:.1}%"), "12.3%");
        assert_eq!(format_table_cell(&serde_json::json!(0), "{:bytes_rate}"), "-");
        assert_eq!(format_table_cell(&serde_json::json!(2048), "{:bytes_rate}"),
                   "2.0 KB/s");
        assert_eq!(format_table_cell(&serde_json::json!(66839653), "{:bytes}"),
                   "63.7 MB");
        assert_eq!(format_table_cell(&serde_json::json!(9305), "{:duration}"),
                   "2.6 h");
        assert_eq!(format_table_cell(&serde_json::json!(7), "✕"), "✕");
        assert_eq!(format_table_cell(&serde_json::json!("x"), ""), "x");
        // Search field live-filter, case-insensitive.
        let rows = vec![serde_json::json!({"name": "Firefox", "cpu": 1}),
                        serde_json::json!({"name": "code", "cpu": 2})];
        assert_eq!(filter_data_rows(rows.clone(), " fire ").len(), 1);
        assert_eq!(filter_data_rows(rows.clone(), "").len(), 2);
        assert_eq!(filter_data_rows(rows, "zzz").len(), 0);
        // Button data templates: repeat item, then data-action value.
        let item = serde_json::json!({"path": "/repo", "pid": 42});
        assert_eq!(expand_data_templates(
            &serde_json::json!({"path": "{path}"}), Some(&item), None),
            serde_json::json!({"path": "/repo"}));
        assert_eq!(expand_data_templates(
            &serde_json::json!({"pid": "{pid}"}), Some(&item), None),
            serde_json::json!({"pid": 42}));
        let brief = serde_json::json!({"downloads": {"folder": "/dl"}});
        assert_eq!(expand_data_templates(
            &serde_json::json!({"path": "{downloads.folder}"}),
            None, Some(&brief)),
            serde_json::json!({"path": "/dl"}));
    }

    #[test]
    fn data_array_maps_objects_and_templates_keep_types() {
        let v = serde_json::json!({
            "downloads": {"by_category": {"Comprimidos": 2, "Otros": 1}},
            "tweaks": {"dark_mode": true},
            "models": {"es": {"label": "Español", "ready": false}},
            "items": [1, 2]
        });
        let cats = data_array(&v, "downloads.by_category", &serde_json::json!({}))
            .unwrap();
        assert_eq!(cats.len(), 2);
        assert_eq!(cats[0]["key"], "Comprimidos");
        assert_eq!(cats[0]["value"], 2);
        let models = data_array(&v, "models", &serde_json::json!({})).unwrap();
        assert_eq!(models[0]["key"], "es");
        assert_eq!(models[0]["label"], "Español");
        assert_eq!(data_array(&v, "items", &serde_json::json!({})).unwrap().len(), 2);
        assert_eq!(apply_item_template("{key:pretty}", &cats[0]), "Comprimidos");
        assert_eq!(apply_item_template("{value:bool}", &serde_json::json!({"value": true})), "On");
        assert_eq!(apply_item_template("{value:bool}", &serde_json::json!({"value": false})), "Off");
        assert_eq!(apply_item_template("{size:bytes}", &serde_json::json!({"size": 66839653})), "63.7 MB");
        assert_eq!(apply_item_template("{secs:duration}", &serde_json::json!({"secs": 9305})), "2.6 h");
        assert_eq!(apply_item_template("{value}", &serde_json::json!("C:\\foto.jpg")), "C:\\foto.jpg");
        // item_payload templates keep bool/number JSON types for the action body
        let it = serde_json::json!({"id": 7, "enabled": false, "name": "x"});
        assert_eq!(apply_item_value_template("{enabled:not}", &it), serde_json::json!(true));
        assert_eq!(apply_item_value_template("{id}", &it), serde_json::json!(7));
        assert_eq!(apply_item_value_template("{name}", &it), serde_json::json!("x"));
        assert_eq!(apply_item_value_template("x-{name}", &it), serde_json::json!("x-x"));
        assert_eq!(apply_item_value_template("{value}", &serde_json::json!("/ext-static/x.jpg")),
                   serde_json::json!("/ext-static/x.jpg"));
        // nested input paths build objects for rule/action payloads
        let mut obj = serde_json::Map::new();
        insert_nested(&mut obj, "trigger.type", serde_json::json!("file_new"));
        insert_nested(&mut obj, "trigger.folder", serde_json::json!("C:/tmp"));
        insert_nested(&mut obj, "name", serde_json::json!("A"));
        let val = serde_json::Value::Object(obj);
        assert_eq!(val["trigger"]["type"], "file_new");
        assert_eq!(val["trigger"]["folder"], "C:/tmp");
        assert_eq!(val["name"], "A");
        // special formats
        let wb = WidgetDef { value_path: "n".into(), format: "bytes".into(), ..Default::default() };
        assert_eq!(leaf_value_text(&wb, &serde_json::json!({"n": 66839653})).as_deref(), Some("63.7 MB"));
        let wd = WidgetDef { value_path: "n".into(), format: "duration".into(), ..Default::default() };
        assert_eq!(leaf_value_text(&wd, &serde_json::json!({"n": 9305})).as_deref(), Some("2.6 h"));
    }

    #[test]
    fn widget_action_payloads_match_extension_signatures() {
        let mut inputs: HashMap<String, String> = HashMap::new();
        inputs.insert("spotify_downloader/url".into(),
                      "  https://open.spotify.com/playlist/x  ".into());
        inputs.insert("notes/f_title".into(), "Title".into());
        inputs.insert("notes/f_body".into(), "Body".into());
        let dl = WidgetDef {
            action: "start_download".into(), from_input: "url".into(),
            input_name: "url".into(), method: "POST".into(),
            ..Default::default()
        };
        let (action, body) = build_widget_action_payload(
            "spotify_downloader", &dl, &inputs, None).unwrap();
        assert_eq!(action, "start_download");
        assert_eq!(body, Some(serde_json::json!(
            {"url": "https://open.spotify.com/playlist/x"})));
        let cancel = WidgetDef {
            action: "cancel_download".into(), method: "POST".into(),
            ..Default::default()
        };
        assert_eq!(build_widget_action_payload(
            "spotify_downloader", &cancel, &inputs, None),
            Some(("cancel_download".into(), Some(serde_json::json!({})))));
        let save = WidgetDef {
            action: "create".into(), method: "POST".into(),
            input_map: vec![("title".into(), "f_title".into()),
                            ("body".into(), "f_body".into())],
            ..Default::default()
        };
        assert_eq!(build_widget_action_payload("notes", &save, &inputs, None),
            Some(("create".into(),
                   Some(serde_json::json!({"title": "Title", "body": "Body"})))));
        let cfg = WidgetDef { action: "get_config".into(), ..Default::default() };
        assert_eq!(build_widget_action_payload("meshy_downloader", &cfg, &inputs, None),
                   Some(("get_config".into(), None)));
        // Form-helper payload: checkbox state under `check/<id>`
        // sends a real bool; the number field keeps its JSON type.
        inputs.insert("inbox_descargas/ib-folder".into(), "/tmp/dl".into());
        inputs.insert("inbox_descargas/check/ib-type".into(), "1".into());
        inputs.insert("inbox_descargas/check/ib-month".into(), "0".into());
        inputs.insert("inbox_descargas/ib-inst".into(), "30".into());
        let preview = WidgetDef {
            action: "preview".into(), method: "POST".into(),
            input_map: vec![("folder".into(), "ib-folder".into()),
                            ("archive_by_type".into(), "ib-type".into()),
                            ("archive_by_month".into(), "ib-month".into()),
                            ("old_installers_days".into(), "ib-inst".into())],
            json_inputs: vec!["archive_by_type".into(),
                              "archive_by_month".into(),
                              "old_installers_days".into()],
            ..Default::default()
        };
        assert_eq!(build_widget_action_payload(
            "inbox_descargas", &preview, &inputs, None),
            Some(("preview".into(), Some(serde_json::json!({
                "folder": "/tmp/dl", "archive_by_type": true,
                "archive_by_month": false,
                "old_installers_days": 30})))));
        let toggle_only = WidgetDef { toggle_state: "x".into(), ..Default::default() };
        assert_eq!(build_widget_action_payload("notes", &toggle_only, &inputs, None),
                   None);
    }

    #[test]
    fn conditional_and_index_placeholders_render() {
        let v = serde_json::json!({"all_pass": false, "level": 5,
            "summary": "8/10 passed", "status": "PASS"});
        assert_eq!(apply_item_template(
            "{summary}{all_pass? \u{2014} All secure : \u{2014} Vulnerabilities found}", &v),
            "8/10 passed \u{2014} Vulnerabilities found");
        assert_eq!(apply_item_template("{status=='PASS'?\u{2713}:\u{2717}}", &v),
                   "\u{2713}");
        assert_eq!(apply_item_template(
            "Level {level}: {level@Basic|Storage|User Files|Network|System|Admin}", &v),
            "Level 5: Admin");
        let ok = serde_json::json!({"all_pass": true, "status": "FAIL"});
        assert_eq!(apply_item_template("{all_pass?yes:no}", &ok), "yes");
        assert_eq!(apply_item_template("{status=='PASS'?\u{2713}:\u{2717}}", &ok),
                   "\u{2717}");
    }

    #[test]
    fn backdate_clamps_on_fresh_windows_uptime() {
        let t = backdate(3600);
        assert!(t <= Instant::now());
        assert!(backdate(0) <= Instant::now());
    }

    #[test]
    fn gradient_stops_and_centre_parse() {
        // meshy viewer: flat first-stop fill lost the dark edges.
        let g = parse_gradient(
            "radial-gradient(circle at 50% 38%, #3b5168 0%, #2a3a4c 55%, #1f2c3a 100%)")
            .expect("gradient");
        assert!(g.radial);
        assert_eq!(g.center, (0.5, 0.38));
        assert_eq!(g.stops.len(), 3);
        assert_eq!(g.color_at(0.0), egui::Color32::from_rgb(0x3b, 0x51, 0x68));
        assert_eq!(g.color_at(1.0), egui::Color32::from_rgb(0x1f, 0x2c, 0x3a));
        let lin = parse_gradient("linear-gradient(150deg, #171b23 0%, #12151b 100%)")
            .expect("linear");
        assert!(!lin.radial && lin.angle_deg == 150.0);
        assert!(parse_gradient("#123456").is_none());
    }

    #[test]
    fn absolute_static_position_follows_flex_parent() {
        // Row canvas box, align+justify center: empty-state centred.
        assert_eq!(absolute_static_offset(
            "row", Some(Align::Center), Some(Justify::Center),
            400.0, 300.0, 400.0, 40.0), (0.0, 130.0));
        // Column: align is horizontal, justify vertical.
        assert_eq!(absolute_static_offset(
            "column", Some(Align::Center), Some(Justify::End),
            400.0, 300.0, 100.0, 40.0), (150.0, 260.0));
        // No centering declared: top-left, as before.
        assert_eq!(absolute_static_offset(
            "row", None, None, 400.0, 300.0, 100.0, 40.0), (0.0, 0.0));
    }

    #[test]
    fn flex_basis_grows_from_its_base_size() {
        // Buttons 28+28, time 80, seek basis 60 grow 1, volume 28;
        // usable 600 -> seek absorbs the 376 leftover.
        let widths = flex_row_widths(
            &[Some(28.0), Some(28.0), Some(80.0), Some(60.0),
              Some(28.0)],
            &[0.0, 0.0, 0.0, 1.0, 0.0], 376.0);
        assert_eq!(widths, vec![28.0, 28.0, 80.0, 436.0, 28.0]);
        // Basis-free grow item starts from zero.
        assert_eq!(flex_row_widths(&[Some(50.0), None],
                                   &[0.0, 1.0], 150.0),
                   vec![50.0, 150.0]);
    }

    #[test]
    fn badge_payload_handles_custom_ui_status_shapes() {
        let (status, text) = badge_payload(Some(&serde_json::json!({
            "status": "ok", "text": "31% \u{00b7} 2600 DPI"
        })), false);
        assert_eq!((status.as_str(), text.as_str()),
                   ("ok", "31% \u{00b7} 2600 DPI"));
        let (status, text) = badge_payload(Some(&serde_json::json!({
            "all_pass": true, "summary": "10/10 passed"
        })), false);
        assert_eq!((status.as_str(), text.as_str()), ("ok", "10/10 passed"));
        let (_, text) = badge_payload(Some(&serde_json::json!({
            "admin": false, "total": 24, "tweaks": {"dark_mode": true}
        })), false);
        assert_eq!(text, "admin=false \u{00b7} total=24");
        let (_, text) = badge_payload(Some(&serde_json::json!("23 CONFLICTOS")),
                                      false);
        assert_eq!(text, "23 CONFLICTOS");
    }

    #[test]
    fn textarea_rows_fit_the_allocated_box() {
        // command_palette: 52px box, 5+5 padding, ~14.5px rows = 2
        // rows like the web rows=2, not egui's 4-row default slab.
        assert_eq!(text_edit_rows(52.0, 10.0, 14.5), 2);
        assert_eq!(text_edit_rows(64.0, 8.0, 14.5), 3);
        assert_eq!(text_edit_rows(160.0, 10.0, 14.5), 10);
        assert_eq!(text_edit_rows(20.0, 10.0, 14.5), 1);
        assert_eq!(text_edit_rows(52.0, 10.0, 0.0), 1);
    }

    #[test]
    fn text_line_box_never_shaves_the_galley() {
        // spotzero times: 11px font, line-height:1 -> 11px CSS box,
        // native reserves the font row so the clip cannot shave it.
        assert_eq!(text_line_box(11.0, Some(11.0)), 13.75);
        assert_eq!(text_line_box(11.0, Some(16.5)), 16.5);
        assert_eq!(text_line_box(12.0, None), 18.0);
    }

    #[test]
    fn chart_value_text_matches_web_format_value() {
        // Backend label wins over percent (RAM/GPU).
        assert_eq!(chart_value_text(
            &serde_json::json!({"percent": 91.0, "label": "91% 7.7/8.4G"}), ""),
            "91% 7.7/8.4G");
        assert_eq!(chart_value_text(
            &serde_json::json!({"percent": 0, "label": "N/A"}), ""), "N/A");
        // Object without label or format reads "--" (CPU/DISK web).
        assert_eq!(chart_value_text(
            &serde_json::json!({"percent": 42.5}), ""), "--");
        assert_eq!(chart_value_text(
            &serde_json::json!({"percent": 42.5}), "percent"), "42.5%");
        assert_eq!(chart_value_text(&serde_json::json!(7), ""), "7");
    }
}

fn main() -> eframe::Result {
    let args: Vec<String> = std::env::args().collect();
    let opt = |name: &str| args.windows(2).find(|w| w[0] == name)
        .map(|w| w[1].clone());
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!("cf-native â€” CoreFrame native shell (egui, no web engine)\n\
            \n  --host <addr>     host address (default 127.0.0.1, env CF_NATIVE_HOST)\
            \n  --port <n>        host port (default 8420, env CF_NATIVE_PORT)\
            \n  --hotkey <combo>  global palette hotkey (default alt+space,\
            \n                    env CF_NATIVE_HOTKEY; e.g. ctrl+k)\
            \n  --palette         open with the command palette shown\
            \n  --view <name>     dashboard|marketplace|settings|palette\
            \n  --toolmenu <name> settings|window|engine|autostart|scenes|\
            \n                    extensions|install|marketplace|providers|package\
            \n  --scene <id>      start on this scene (local view; host active\
            \n                    scene is adopted on connect)\
            \n  --screenshot <p>  save a PNG after connecting, then exit\
            \n  --simulate-drag <ext:col,row>  QA: move a card, persist, \
            \n                    (0-based cells, same path as a mouse drag)\
            \n  --click x,y       QA: synthetic click at a client point (repeatable)\
            \n  --drag x1,y1,x2,y2 QA: press, move and release (repeatable)\
            \n  --drag-when ext:id hold --drag until that widget is painted\
            \n  --wait-widget ext:id hold --screenshot until it is painted\
            \n  --wheel x,y,dy    QA: synthetic wheel event (repeatable)\
            \n  --type text      QA: typed text into the focused field\
            \n  --key combo      QA: key press (ctrl+a, backspace, enter, ...)\
            \n  --drop x,y|path  QA: OS file drop at a client point\
            \n  --dialog <ext:id> open an extension manifest dialog on start\
            \n  --float <ext>     open a card in the floating large window");
        return Ok(());
    }
    let screenshot = opt("--screenshot");
    let view_arg = opt("--view");
    let toolmenu_arg = opt("--toolmenu");
    let host_addr = opt("--host")
        .or_else(|| std::env::var("CF_NATIVE_HOST").ok())
        .unwrap_or_else(|| "127.0.0.1".into());
    let host_port: u16 = opt("--port")
        .or_else(|| std::env::var("CF_NATIVE_PORT").ok())
        .and_then(|v| v.parse().ok())
        .unwrap_or(host::DEFAULT_PORT);
    let combo_str = opt("--hotkey")
        .or_else(|| std::env::var("CF_NATIVE_HOTKEY").ok())
        .unwrap_or_else(|| "alt+space".into());
    let combo = hotkey::parse_combo(&combo_str).unwrap_or_else(|e| {
        eprintln!("bad --hotkey {combo_str:?}: {e}; using alt+space");
        hotkey::parse_combo("alt+space").unwrap()
    });
    let simulate_drag = opt("--simulate-drag").and_then(|v| {
        let (ext, cells) = v.split_once(':')?;
        let (col, row) = cells.split_once(',')?;
        Some((ext.to_string(), col.parse().ok()?, row.parse().ok()?))
    });
    // --click x,y (repeatable, client points): QA synthetic clicks.
    let escalate_arg = opt("--escalate").and_then(|v| {
        let (e, a) = v.split_once(':')?;
        Some((e.to_string(), a.to_string()))
    });
    // QA steps in argument order: --click x,y[@ext:id], --drag x1,y1,x2,y2,
    // --wheel x,y,dy, --type text.
    let mut sim_steps: Vec<SimStep> = Vec::new();
    let mut ai = 0usize;
    while ai < args.len() {
        let arg = args[ai].as_str();
        let val = args.get(ai + 1).map(|s| s.as_str());
        match (arg, val) {
            ("--click", Some(v)) => {
                let (coords, when) = match v.split_once('@') {
                    Some((c, w)) => (c, Some(w.trim().replace(':', "/"))),
                    None => (v, None),
                };
                if let Some((x, y)) = coords.split_once(',') {
                    if let (Ok(x), Ok(y)) = (x.trim().parse(), y.trim().parse()) {
                        sim_steps.push(SimStep::Click {
                            pos: egui::pos2(x, y), when });
                    }
                }
                ai += 2;
            }
            ("--drag", Some(v)) => {
                let parts: Vec<f32> = v.split(',')
                    .filter_map(|x| x.trim().parse().ok()).collect();
                if parts.len() == 4 {
                    sim_steps.push(SimStep::Drag {
                        a: egui::pos2(parts[0], parts[1]),
                        b: egui::pos2(parts[2], parts[3]) });
                }
                ai += 2;
            }
            ("--wheel", Some(v)) => {
                let parts: Vec<f32> = v.split(',')
                    .filter_map(|x| x.trim().parse().ok()).collect();
                if parts.len() == 3 {
                    sim_steps.push(SimStep::Wheel {
                        pos: egui::pos2(parts[0], parts[1]), dy: parts[2] });
                }
                ai += 2;
            }
            ("--type", Some(v)) => {
                sim_steps.push(SimStep::Text(v.to_string()));
                ai += 2;
            }
            ("--key", Some(v)) => {
                let mut mods = egui::Modifiers::default();
                let mut key = None;
                for part in v.split('+') {
                    match part.trim().to_ascii_lowercase().as_str() {
                        "ctrl" | "control" => mods.ctrl = true,
                        "alt" => mods.alt = true,
                        "shift" => mods.shift = true,
                        other => key = egui::Key::from_name(other),
                    }
                }
                if let Some(key) = key {
                    sim_steps.push(SimStep::Key { key, mods });
                }
                ai += 2;
            }
            ("--drop", Some(v)) => {
                // --drop x,y|path
                if let Some((coords, path)) = v.split_once('|') {
                    if let Some((x, y)) = coords.split_once(',') {
                        if let (Ok(x), Ok(y)) = (x.trim().parse(), y.trim().parse()) {
                            sim_steps.push(SimStep::Drop {
                                pos: egui::pos2(x, y), path: path.to_string() });
                        }
                    }
                }
                ai += 2;
            }
            _ => ai += 1,
        }
    }
    let drag_when = opt("--drag-when").map(|s| s.trim().replace(':', "/"));
    let wait_widget = opt("--wait-widget").map(|s| s.trim().replace(':', "/"));
    let start_scene = opt("--scene");
    let dialog_arg = opt("--dialog");
    let float_arg = opt("--float");
    let open_palette = args.iter().any(|a| a == "--palette");
    // Window icon from the embedded logo (taskbar / Alt-Tab / title bar);
    // title CoreFrame like the web shell window.
    let mut viewport = egui::ViewportBuilder::default()
        .with_inner_size([1600.0, 1000.0])
        .with_title("CoreFrame")
        .with_app_id("coreframe");
    if let Ok(img) = image::load_from_memory(
        include_bytes!("../assets/logo.png")) {
        let rgba = img.to_rgba8();
        let (width, height) = (rgba.width(), rgba.height());
        viewport = viewport.with_icon(std::sync::Arc::new(egui::IconData {
            rgba: rgba.into_raw(), width, height,
        }));
    }
    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };
    eframe::run_native("CoreFrame", options, Box::new(move |cc| {
        configure_fonts(&cc.egui_ctx);
        let mut app = App::new(screenshot, host_addr, host_port, combo,
                               simulate_drag, drag_when, wait_widget, sim_steps);
        if let Some((e, a)) = escalate_arg.clone() {
            app.escalation = Some(EscalationReq {
                ext_id: e, action: a.clone(), body: None, label: a });
        }
        let anchor = egui::pos2(1560.0, 40.0);
        match view_arg.as_deref() {
            Some("marketplace") => app.open_toolmenu(
                toolmenu::ToolMenu::Marketplace, anchor),
            Some("settings") => app.open_toolmenu(
                toolmenu::ToolMenu::Settings, anchor),
            Some("palette") => app.palette = true,
            _ => {}
        }
        match toolmenu_arg.as_deref() {
            Some("settings") => app.open_toolmenu(
                toolmenu::ToolMenu::Settings, anchor),
            Some("window") => app.open_toolmenu(
                toolmenu::ToolMenu::Window, anchor),
            Some("engine") => app.open_toolmenu(
                toolmenu::ToolMenu::Engine, anchor),
            Some("autostart") => app.open_toolmenu(
                toolmenu::ToolMenu::Autostart, anchor),
            Some("scenes") => app.open_toolmenu(
                toolmenu::ToolMenu::Scenes, anchor),
            Some("extensions") => app.open_toolmenu(
                toolmenu::ToolMenu::Extensions, anchor),
            Some("install") => app.open_toolmenu(
                toolmenu::ToolMenu::Install, anchor),
            Some("marketplace") => app.open_toolmenu(
                toolmenu::ToolMenu::Marketplace, anchor),
            Some("providers") => app.open_toolmenu(
                toolmenu::ToolMenu::Providers, anchor),
            Some("package") => app.open_toolmenu(
                toolmenu::ToolMenu::Package, anchor),
            _ => {}
        }
        if open_palette { app.palette = true; }
        if let Some(id) = start_scene {
            if app.scenes.iter().any(|s| s.id == id) {
                app.active_scene = id;
            }
        }
        if let Some(ext) = float_arg {
            app.toggle_floating(&ext);
        }
        if let Some(v) = dialog_arg {
            if let Some((ext, dlg)) = v.split_once(':') {
                app.dialog_open = Some((ext.to_string(), dlg.to_string()));
            }
        }
        Ok(Box::new(app))
    }))
}







