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
mod sysinfo;

use eframe::egui;
use std::collections::HashMap;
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
// rgba(0,212,255,0.1) widget border, 0.25 on hover (components.css)
fn widget_border(hovered: bool) -> egui::Color32 {
    if hovered { alpha(ACCENT_CYAN, 64) } else { alpha(ACCENT_CYAN, 26) }
}

/// The dashboard is the only full-screen view; Settings, Marketplace
/// and friends are toolmenus over it (toolmenu.rs), like the web shell.
#[derive(PartialEq, Clone, Copy)]
enum View { Dashboard }

/// One fetched widget action value, keyed "ext_id\0action".
struct WidgetValue {
    value: Option<serde_json::Value>,
    error: Option<String>,
    fetched: Instant,
    inflight: bool,
}

/// Right-click menu (widget-control ctx-menu): scene button, card,
/// empty dashboard, or a dropdown sub-widget's items.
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

struct App {
    view: View,
    palette: bool,
    palette_query: String,
    started: Instant,
    clock_base_secs: u64,
    last_poll: Instant,
    // System/process data: local sampling (sysinfo.rs) overlaid with the
    // real system_monitor/process_manager host actions when installed.
    sys: sysinfo::SysPoller,
    sample: sysinfo::SysSample,
    host_sample: sysinfo::SysSample,
    host_sample_at: Instant,
    cpu_hist: Vec<f32>,
    ram_hist: Vec<f32>,
    fortune: String,
    spotify_url: String,
    vault_pw: String,
    vault_pw2: String,
    filter: String,
    screenshot_path: Option<String>,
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
    input_results: HashMap<String, String>,
    form_values: HashMap<String, serde_json::Value>,
    chart_hist: HashMap<String, Vec<f32>>,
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

struct Drag {
    ext_id: String,
    from: WidgetPos,
    pointer: egui::Pos2,
    grab: egui::Vec2,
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
    Fortune,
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
    Fortune(Result<String, String>),
    Tool(toolmenu::ToolMsg),
}

/// Extension-action worker: a second HostClient so a slow action (30 s
/// host timeout for non-data methods) never blocks snapshots or menus.
enum ActCmd {
    Fetch { key: String, ext: String, action: String },
    Run { ext: String, action: String, body: Option<serde_json::Value>,
          label: String, show_result: bool, input_key: Option<String> },
    Image { path: String },
}

enum ActMsg {
    Fetched { key: String, ext: String, action: String,
              result: Result<serde_json::Value, String> },
    Ran { ext: String, label: String, show_result: bool,
          input_key: Option<String>,
          result: Result<serde_json::Value, String> },
    Image { path: String, result: Result<Vec<u8>, String> },
}

fn spawn_action_worker(host: String, port: u16)
                       -> (Sender<ActCmd>, Receiver<ActMsg>) {
    let (cmd_tx, cmd_rx) = channel::<ActCmd>();
    let (msg_tx, msg_rx) = channel::<ActMsg>();
    std::thread::spawn(move || {
        let mut client = HostClient::new(host, port);
        while let Ok(cmd) = cmd_rx.recv() {
            let msg = match cmd {
                ActCmd::Fetch { key, ext, action } => {
                    let result = client.action(&ext, &action, None)
                        .map(|v| v.get("value").cloned().unwrap_or(v));
                    ActMsg::Fetched { key, ext, action, result }
                }
                ActCmd::Run { ext, action, body, label, show_result,
                              input_key } => {
                    // Menu/click actions wake a scene-frozen extension
                    // first, like menu.js executeMenuAction.
                    if show_result { client.wake(&ext); }
                    let result = client.action(&ext, &action, body.as_ref());
                    ActMsg::Ran { ext, label, show_result, input_key, result }
                }
                ActCmd::Image { path } => {
                    let result = client.fetch_bytes(&path);
                    ActMsg::Image { path, result }
                }
            };
            if msg_tx.send(msg).is_err() { break; }
        }
    });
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
                Cmd::Snapshot => Msg::Snapshot(client.snapshot()),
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
                Cmd::Fortune => Msg::Fortune(
                    client.action_value("fortune_cookie", "get_fortune")
                        .map(|v| v.as_str().unwrap_or_default().to_string())),
                Cmd::Tool(cmd) => Msg::Tool(cmd.execute(&mut client)),
            };
            if msg_tx.send(msg).is_err() { break; }
        }
    });
    (cmd_tx, msg_rx)
}

const FORTUNES: &[&str] = &[
    "Actions speak louder than words.",
    "Keep your friends close and your enemies closer.",
    "A journey of a thousand miles begins with a single step.",
    "Fortune favors the bold.",
];

impl App {
    fn new(screenshot_path: Option<String>, host_addr: String, host_port: u16,
           hotkey_combo: hotkey::Combo,
           simulate_drag: Option<(String, usize, usize)>) -> Self {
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
            last_poll: Instant::now() - Duration::from_secs(2),
            sys: sysinfo::SysPoller::default(),
            sample: sysinfo::SysSample::default(),
            host_sample: sysinfo::SysSample::default(),
            host_sample_at: Instant::now() - Duration::from_secs(60),
            cpu_hist: vec![0.0; 60], ram_hist: vec![0.0; 60],
            fortune: FORTUNES[0].to_string(),
            spotify_url: String::new(), vault_pw: String::new(),
            vault_pw2: String::new(), filter: String::new(),
            screenshot_path, frames: 0, first_frame_ms: None, logo: None,
            host_addr: host_addr.clone(), host_port,
            connected: false, host_checked: false, host_version: String::new(),
            scenes: Vec::new(), active_scene: String::new(),
            extensions: Vec::new(),
            cmd_tx: channel().0, msg_rx: channel().1,
            last_snapshot: Instant::now() - Duration::from_secs(60),
            last_local_edit: Instant::now() - Duration::from_secs(60),
            status_line: String::new(), status_until: Instant::now(),
            drag: None, edit_mode: false, marketplace: None, marketplace_error: None,
            marketplace_loading: false, confirm_install: None,
            hotkey: hotkey::spawn(hotkey_combo.clone()),
            hotkey_combo, hotkey_status: "registering".into(),
            simulate_drag, simulate_drag_done: false,
            ctx_menu: None, icon_picker: None, picker_query: String::new(),
            picker_scroll: 0.0, size_editor: None,
            confirm_delete_scene: None, hidden_panel: false,
            result_panel: None, values: HashMap::new(),
            inputs: HashMap::new(), input_results: HashMap::new(),
            form_values: HashMap::new(), chart_hist: HashMap::new(),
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
        app.poll();
        app.cpu_hist = vec![app.sample.cpu_pct.unwrap_or(0.0); 60];
        app.ram_hist = vec![app.sample.ram_pct().unwrap_or(0.0); 60];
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
                        if self.ext("fortune_cookie").is_some() {
                            let _ = self.cmd_tx.send(Cmd::Fortune);
                        }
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
                    self.last_snapshot = Instant::now() - Duration::from_secs(60);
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
                    self.last_snapshot = Instant::now() - Duration::from_secs(60);
                }
                Msg::Installed(Err(e)) =>
                    self.toast(format!("install failed: {e}")),
                Msg::Fortune(Ok(text)) => {
                    if !text.is_empty() { self.fortune = text; }
                }
                Msg::Fortune(Err(_)) => {}
                Msg::SceneUpdated(Ok(()), what) => {
                    self.toast(what);
                    self.last_snapshot = Instant::now() - Duration::from_secs(60);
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
                    self.last_snapshot = Instant::now() - Duration::from_secs(60);
                }
                Msg::SceneDeleted(_, Err(e)) =>
                    self.toast(format!("scene not deleted: {e}")),
                Msg::Tool(msg) => self.handle_tool_msg(msg),
            }
        }
        self.pump_actions(ctx);
    }

    /// Drain the extension-action worker: widget values, button/menu
    /// results, host images.
    fn pump_actions(&mut self, ctx: &egui::Context) {
        while let Ok(msg) = self.act_rx.try_recv() {
            match msg {
                ActMsg::Fetched { key, ext, action, result } => {
                    let entry = self.values.entry(key.clone())
                        .or_insert(WidgetValue {
                            value: None, error: None,
                            fetched: Instant::now(), inflight: false });
                    entry.inflight = false;
                    entry.fetched = Instant::now();
                    match result {
                        Ok(v) => {
                            entry.error = None;
                            // Chart history (web keeps 30 points).
                            if let Some(n) = sysinfo::parse_percent(&v) {
                                let hist = self.chart_hist
                                    .entry(key.clone()).or_default();
                                hist.push(n);
                                if hist.len() > 30 { hist.remove(0); }
                            }
                            entry.value = Some(v.clone());
                            self.absorb_host_sample(&ext, &action, &v);
                        }
                        Err(e) => entry.error = Some(e),
                    }
                }
                ActMsg::Ran { ext, label, show_result, input_key, result } => {
                    match result {
                        Ok(v) => {
                            let value = v.get("value").cloned().unwrap_or(v);
                            if show_result {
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
                            }
                        }
                        Err(e) => {
                            if show_result {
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
                    // Whatever the action changed, the card re-reads it.
                    self.invalidate_values(&ext);
                }
                ActMsg::Image { path, result } => {
                    let texture = result.ok().and_then(|bytes| {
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

    /// system_monitor / process_manager values feed the specialized
    /// cards (host first, local sysinfo underneath).
    fn absorb_host_sample(&mut self, ext: &str, action: &str,
                          v: &serde_json::Value) {
        let mut touched = false;
        if ext == "system_monitor" {
            match action {
                "get_cpu" => {
                    self.host_sample.cpu_pct = sysinfo::parse_percent(v);
                    touched = true;
                }
                "get_ram" => {
                    let (used, total) = sysinfo::parse_ram_gb(v);
                    if used.is_some() { self.host_sample.ram_used_gb = used; }
                    if total.is_some() {
                        self.host_sample.ram_total_gb = total;
                    }
                    if used.is_none() {
                        // Percent-only RAM: derive used from local total.
                        if let (Some(pct), Some(total)) = (
                            sysinfo::parse_percent(v),
                            self.sample.ram_total_gb) {
                            self.host_sample.ram_used_gb =
                                Some(total * pct / 100.0);
                            self.host_sample.ram_total_gb = Some(total);
                        }
                    }
                    touched = true;
                }
                "get_disk" => {
                    self.host_sample.disk_pct = sysinfo::parse_percent(v);
                    touched = true;
                }
                "get_gpu" => {
                    self.host_sample.gpu_pct = sysinfo::parse_percent(v);
                    touched = true;
                }
                _ => {}
            }
        } else if ext == "process_manager" {
            let procs = sysinfo::parse_procs(v);
            if !procs.is_empty() {
                self.host_sample.proc_count = procs.len();
                self.host_sample.procs = procs;
                touched = true;
            }
        }
        if touched {
            self.host_sample_at = Instant::now();
            self.refresh_sample_overlay();
        }
    }

    fn refresh_sample_overlay(&mut self) {
        // Host values older than 15 s stop overriding local sampling
        // (extension unloaded / host lost): no stale numbers.
        if self.host_sample_at.elapsed() < Duration::from_secs(15) {
            let host = self.host_sample.clone();
            self.sample.overlay(&host);
        }
    }

    /// Mark one extension's fetched values stale so the next paint
    /// re-reads them (manual refresh, after a button/menu action).
    fn invalidate_values(&mut self, ext_id: &str) {
        let prefix = format!("{ext_id}\0");
        for (key, entry) in self.values.iter_mut() {
            if key.starts_with(&prefix) {
                entry.fetched = Instant::now() - Duration::from_secs(3600);
            }
        }
    }

    fn refresh_extension(&mut self, ext_id: &str) {
        self.invalidate_values(ext_id);
        self.last_snapshot = Instant::now() - Duration::from_secs(60);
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
    }

    /// Fetch (or refetch when due) one widget action value. Cadence:
    /// widget poll_interval, else manifest refresh_interval; 0 = once.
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
                    value: None, error: None,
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

    /// QA hook (--simulate-drag ext:col,row): one real layout move through
    /// the same try_move + persist path a mouse drag uses.
    fn maybe_simulate_drag(&mut self) {
        if self.simulate_drag_done { return; }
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
        // Local sampling (Linux /proc + statvfs, Windows kernel32) with
        // the real system_monitor/process_manager host actions overlaid
        // when those extensions are installed.
        self.sample = self.sys.poll();
        self.refresh_sample_overlay();
        if let Some(cpu) = self.sample.cpu_pct {
            self.cpu_hist.push(cpu);
            self.cpu_hist.remove(0);
        }
        if let Some(ram) = self.sample.ram_pct() {
            self.ram_hist.push(ram);
            self.ram_hist.remove(0);
        }
        if self.connected {
            // Keep the specialized cards fed from the host at poll
            // cadence, whatever the manifest refresh_interval says:
            // these are the fast data actions (0.8 s host timeout).
            for ext_id in ["system_monitor", "process_manager"] {
                if let Some(ext) = self.ext(ext_id).cloned() {
                    if ext.disabled || ext.pending {
                        continue;
                    }
                    let actions: Vec<String> = if ext_id == "system_monitor" {
                        ["get_cpu", "get_ram", "get_gpu", "get_disk"]
                            .iter().map(|a| a.to_string()).collect()
                    } else {
                        ext.widgets.iter()
                            .map(|w| w.action.clone())
                            .filter(|a| !a.is_empty()).collect()
                    };
                    for action in actions {
                        // Force due: bypass ensure_value's cadence by
                        // stamping the entry stale, then let it fetch.
                        let key = format!("{ext_id}\0{action}");
                        if let Some(entry) = self.values.get_mut(&key) {
                            if !entry.inflight {
                                entry.fetched = Instant::now()
                                    - Duration::from_secs(3600);
                            }
                        }
                        self.ensure_value(&ext, &action, Some(1000));
                    }
                }
            }
        }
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
                .map(scalar_text).unwrap_or_default(),
            obj.get("value").or_else(|| obj.get("body"))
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

// ---- text helpers: CSS letter-spacing, mono headers, glow ----
fn mono(size: f32) -> egui::FontId { egui::FontId::monospace(size) }
fn sans(size: f32) -> egui::FontId { egui::FontId::proportional(size) }

fn text_width(p: &egui::Painter, s: &str, font: egui::FontId, spacing: f32) -> f32 {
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
fn wrap_text_px(p: &egui::Painter, text: &str, font: &egui::FontId,
                max_width: f32, max_lines: usize) -> Vec<String> {
    if max_width <= 1.0 || max_lines == 0 {
        return Vec::new();
    }
    let mut lines: Vec<String> = Vec::new();
    for raw in text.split('\n') {
        let mut cur = String::new();
        for word in raw.split_whitespace() {
            let candidate = if cur.is_empty() {
                word.to_string()
            } else {
                format!("{cur} {word}")
            };
            if text_width(p, &candidate, font.clone(), 0.0) <= max_width {
                cur = candidate;
                continue;
            }
            if !cur.is_empty() {
                lines.push(std::mem::take(&mut cur));
            }
            let chunks = split_long_word(p, word, font, max_width);
            if let Some((last, rest)) = chunks.split_last() {
                lines.extend(rest.iter().cloned());
                cur = last.clone();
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
    resp.clicked()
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

/// Text input styled as .widget-input / reset.css input.
fn text_input(ui: &mut egui::Ui, rect: egui::Rect, text: &mut String,
              hint: &str, password: bool, id: &str) -> egui::Response {
    ui.scope(|ui| {
        let v = &mut ui.style_mut().visuals;
        v.extreme_bg_color = BG_PRIMARY;
        v.widgets.inactive.bg_stroke = egui::Stroke::new(1.0_f32, BORDER_COLOR);
        v.widgets.hovered.bg_stroke = egui::Stroke::new(1.0_f32, BORDER_COLOR);
        v.widgets.active.bg_stroke = egui::Stroke::new(1.0_f32, ACCENT_CYAN);
        v.selection.stroke = egui::Stroke::new(1.0_f32, ACCENT_CYAN);
        ui.style_mut().spacing.button_padding = egui::vec2(8.0, 5.0);
        // Explicit id: auto ids clash when generic cards shift layout
        // as values arrive (egui paints the red ID-clash warning).
        let mut edit = egui::TextEdit::singleline(text)
            .id_salt(id.to_string())
            .hint_text(egui::RichText::new(hint).font(mono(11.0))
                       .color(alpha(TEXT_SECONDARY, 160)))
            .font(mono(11.0))
            .text_color(TEXT_PRIMARY)
            .frame(true);
        if password { edit = edit.password(true); }
        ui.put(rect, edit)
    }).inner
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if self.first_frame_ms.is_none() {
            self.first_frame_ms = Some(self.started.elapsed().as_millis());
            eprintln!("FIRST_FRAME_MS={}", self.first_frame_ms.unwrap());
        }
        self.frames += 1;
        self.pump(ctx);
        if self.last_poll.elapsed() > Duration::from_secs(2) { self.poll(); }
        // Idle repaint 1 s (clock tick); input events repaint immediately.
        // At 250 ms the software-GL frame cost dominated idle CPU in Xvfb.
        ctx.request_repaint_after(if self.screenshot_path.is_some() {
            Duration::from_millis(16)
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
                || self.tool_pending;
            if (self.frames >= 30 && self.host_checked && !values_pending
                    && !self.simulate_drag_done
                    && self.simulate_drag.is_none()
                    && (self.toolmenu
                            != Some(toolmenu::ToolMenu::Marketplace)
                        || self.marketplace.is_some()
                        || !self.connected))
                || (self.frames >= 60 && self.host_checked
                    && self.simulate_drag_done)
                || self.frames == 400 {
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
                std::process::exit(0);
            }
            if self.frames > 600 { std::process::exit(2); }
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

        if ctx.input(|i| i.modifiers.ctrl && i.key_pressed(egui::Key::K))
            || ctx.input(|i| i.modifiers.alt && i.key_pressed(egui::Key::Space)) {
            self.palette = !self.palette;
        }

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
            .filter(|(_, w)| !w.hidden).cloned().collect();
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

        // Target-cell highlight under the dragged card.
        if let Some(drag) = &self.drag {
            if let Some((col, row)) = self.drag_target(main, &scene, drag) {
                let target = self.cell(main, col, row, drag.from.w, drag.from.h);
                let p = ui.painter();
                p.rect_filled(target, 4.0, alpha(ACCENT_CYAN, 26));
                p.rect_stroke(target, 4.0,
                              egui::Stroke::new(1.5_f32, ACCENT_CYAN),
                              egui::StrokeKind::Inside);
            }
        }

        let mut drop: Option<(String, usize, usize)> = None;
        for (ext_id, pos) in &widgets {
            let rect = self.cell(main, pos.col, pos.row, pos.w, pos.h);
            let dragging_this = self.drag.as_ref()
                .map(|d| &d.ext_id == ext_id).unwrap_or(false);
            let draw_rect = if dragging_this {
                let d = self.drag.as_ref().unwrap();
                egui::Rect::from_min_size(d.pointer - d.grab, rect.size())
            } else { rect };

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
                if let Some(pointer) = resp.interact_pointer_pos() {
                    self.drag = Some(Drag {
                        ext_id: ext_id.clone(), from: *pos,
                        pointer, grab: pointer - rect.min,
                    });
                }
            }
            if dragging_this {
                if let Some(pointer) = resp.interact_pointer_pos() {
                    if let Some(d) = &mut self.drag { d.pointer = pointer; }
                }
                if resp.drag_stopped() {
                    if let Some(d) = self.drag.take() {
                        if let Some((col, row)) =
                            self.drag_target(main, &scene, &d) {
                            drop = Some((d.ext_id.clone(), col, row));
                        }
                    }
                }
            }
            if resp.hovered() || dragging_this {
                ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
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
                self.ctx_menu = Some(CtxMenu {
                    pos,
                    kind: match hit {
                        Some(id) => MenuKind::Card(id),
                        None => MenuKind::Empty,
                    },
                });
            }
        }

        if let Some((ext_id, col, row)) = drop {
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
            for ext in &self.extensions {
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
        // Specialized cards with real data behind them.
        match ext_id {
            "system_monitor" => return self.card_system(ui, rect),
            "process_manager" => return self.card_processes(ui, rect),
            "fortune_cookie" => return self.card_fortune(ui, rect),
            _ => {}
        }
        // A connected extension with declarative widgets/menu items gets
        // the generic native card (real values/actions) instead of the
        // offline parity mock for its id.
        if self.connected {
            if let Some(ext) = self.ext(ext_id) {
                if !ext.widgets.is_empty() || !ext.menu_items.is_empty()
                    || ext.load_error.is_some() || ext.disabled {
                    return self.card_generic(ui, ext_id, rect);
                }
            }
        }
        match ext_id {
            "console" => self.card_console(ui, rect),
            "image_gallery" => self.card_gallery(ui, rect),
            "ideas_canvas" => self.card_ideas(ui, rect),
            "metadata_stripper" => self.card_metadata(ui, rect),
            "notes" => self.card_notes(ui, rect),
            "vault_manager" => self.card_vault(ui, rect),
            "spotify_downloader" => self.card_spotify(ui, rect),
            "network_monitor" => self.card_network(ui, rect),
            other => self.card_generic(ui, other, rect),
        }
    }

    /// Declarative generic card: renders extension.json widgets[] with
    /// live action values (docs/EXTENSIONS.md types), menu_items and
    /// click_action as real buttons, and a dignified fallback
    /// (description/status/meta/actions) when there is nothing to fetch.
    /// No card ever says "native card not built yet".
    fn card_generic(&mut self, ui: &mut egui::Ui, ext_id: &str, rect: egui::Rect) {
        let hovered = self.hover(ui, rect, &format!("card-{ext_id}"));
        let p = ui.painter().clone();
        paint_card(&p, rect, hovered);
        let ext = self.ext(ext_id).cloned();
        let (name, version) = match &ext {
            Some(e) => (e.name.clone(), e.version.clone()),
            None => (ext_id.to_string(), String::new()),
        };
        // Header: extension icon (feather or host image) + name + version.
        let head = p.with_clip_rect(rect.shrink(1.0));
        let version_txt = if version.is_empty() {
            String::new()
        } else {
            format!("v{version}")
        };
        let version_w = if version_txt.is_empty() {
            0.0
        } else {
            text_width(&p, &version_txt, mono(9.0), 0.0)
        };
        let mut title_x = rect.min.x + 10.0;
        if let Some(e) = &ext {
            if e.icon.starts_with('/') {
                if let Some(tex) = self.host_image(&e.icon.clone()) {
                    let img_rect = egui::Rect::from_min_size(
                        egui::pos2(title_x, rect.min.y + 7.0),
                        egui::vec2(16.0, 16.0));
                    head.image(tex.id(), img_rect,
                               egui::Rect::from_min_max(
                                   egui::pos2(0.0, 0.0),
                                   egui::pos2(1.0, 1.0)),
                               egui::Color32::WHITE);
                    title_x += 22.0;
                }
            } else {
                feather::draw(&head, &ext_icon_name(e),
                              egui::pos2(title_x + 7.0, rect.min.y + 15.0),
                              14.0, ACCENT_CYAN);
                title_x += 22.0;
            }
        }
        let name_max = (rect.max.x - 10.0 - title_x
            - if version_txt.is_empty() { 0.0 } else { version_w + 6.0 })
            .max(0.0);
        let name_fit = fit_spaced(&p, &name.to_uppercase(), &mono(9.0),
                                  1.5, name_max);
        draw_spaced(&head, egui::pos2(title_x, rect.min.y + 9.0),
                    &name_fit, mono(9.0), TEXT_MUTED, 1.5);
        if !version_txt.is_empty() {
            head.text(egui::pos2(rect.max.x - 10.0, rect.min.y + 9.0),
                      egui::Align2::RIGHT_TOP, &version_txt,
                      mono(9.0), TEXT_SECONDARY);
        }

        let inner = egui::Rect::from_min_max(
            egui::pos2(rect.min.x + 10.0, rect.min.y + 30.0),
            egui::pos2(rect.max.x - 10.0, rect.max.y - 8.0));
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
        // action (spotify_downloader, meshy_downloader): there is no
        // value to fetch, so show description + status + menu actions
        // instead of a permanent "--".
        let custom_only = is_custom_only(&ext.widgets);
        if ext.widgets.is_empty() || custom_only {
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

        // Declarative widgets, stacked; each fetches its action value
        // on the manifest cadence through the action worker.
        let mut y = inner.min.y;
        for widget in &ext.widgets {
            if y > inner.max.y - 18.0 {
                clip.text(egui::pos2(inner.min.x, inner.max.y - 14.0),
                          egui::Align2::LEFT_TOP, "+ more (resize the card)",
                          mono(9.0), TEXT_SECONDARY);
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
        // Menu actions belong on the card too (notes/ideas declare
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
    fn paint_widget(&mut self, ui: &mut egui::Ui, p: &egui::Painter,
                    inner: egui::Rect, y: f32, ext: &Extension,
                    widget: &WidgetDef) -> f32 {
        let ext_id = &ext.id;
        // Fetch cadence per kind: button/dropdown/input actions are
        // commands, not data; form reads its config once.
        match widget.kind.as_str() {
            "button" | "dropdown" | "input" => {}
            "form" => {
                if !widget.config_action.is_empty() {
                    self.ensure_value(ext, &widget.config_action, Some(0));
                }
            }
            _ => self.ensure_value(ext, &widget.action,
                                   widget.poll_interval_ms),
        }
        let state = if widget.kind == "form" {
            self.value_of(ext_id, &widget.config_action)
        } else {
            self.value_of(ext_id, &widget.action)
        };
        let value = state.and_then(|s| s.value.clone());
        let error = state.and_then(|s| s.error.clone());
        let loading = state.map(|s| s.value.is_none() && s.error.is_none())
            .unwrap_or(true);

        match widget.kind.as_str() {
            "button" => {
                let label = if widget.label.is_empty() {
                    widget.action.clone()
                } else {
                    widget.label.clone()
                };
                let btn = egui::Rect::from_min_size(
                    egui::pos2(inner.min.x, y),
                    egui::vec2(inner.width(), 26.0));
                if widget_button(ui, btn, &label,
                                 &format!("gen-btn-{ext_id}-{}", widget.id)) {
                    // GET like menu/dropdown actions: actions.py passes a
                    // data dict only on POST, which no-arg methods reject.
                    self.run_action(ext_id, &widget.action, None,
                                    &label, false, None);
                }
                y + 26.0
            }
            "input" => {
                let key = format!("{ext_id}/{}", widget.id);
                let btn_w = 76.0;
                let input_rect = egui::Rect::from_min_size(
                    egui::pos2(inner.min.x, y),
                    egui::vec2((inner.width() - btn_w - 6.0).max(60.0), 26.0));
                let mut text = self.inputs.get(&key).cloned()
                    .unwrap_or_default();
                let resp = text_input(
                    ui, input_rect, &mut text, &widget.placeholder,
                    widget.input_type == "password",
                    &format!("gen-input-text-{ext_id}-{}", widget.id));
                self.inputs.insert(key.clone(), text.clone());
                let btn = egui::Rect::from_min_size(
                    egui::pos2(inner.max.x - btn_w, y),
                    egui::vec2(btn_w, 26.0));
                let submit = widget_button(
                    ui, btn, &widget.button_label,
                    &format!("gen-input-{ext_id}-{}", widget.id))
                    || (resp.lost_focus()
                        && ui.input(|i| i.key_pressed(egui::Key::Enter)));
                if submit {
                    let body = serde_json::json!({
                        widget.input_name.clone(): text });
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
            "badge" => {
                let (status, text) = match &value {
                    Some(serde_json::Value::Object(obj)) => (
                        obj.get("status").and_then(|s| s.as_str())
                            .unwrap_or("warn").to_string(),
                        obj.get("text").and_then(|s| s.as_str())
                            .or_else(|| obj.get("status")
                                .and_then(|s| s.as_str()))
                            .unwrap_or("--").to_string()),
                    Some(v) => ("warn".to_string(), scalar_text(v)),
                    None => ("warn".to_string(),
                             if loading { "Loading...".into() }
                             else { "(no data)".into() }),
                };
                let color = match status.as_str() {
                    "ok" => ACCENT_GREEN,
                    "error" => ACCENT_RED,
                    _ => ACCENT_YELLOW,
                };
                p.circle_filled(egui::pos2(inner.min.x + 4.0, y + 8.0),
                                5.0, alpha(color, 70));
                p.circle_filled(egui::pos2(inner.min.x + 4.0, y + 8.0),
                                4.0, color);
                let font = mono(13.0);
                let text_w = (inner.width() - 16.0).max(20.0);
                let max_lines = (((inner.max.y - y) / 16.0).floor() as usize)
                    .clamp(1, 4);
                let lines = wrap_text_px(p, &text, &font, text_w, max_lines);
                for (i, line) in lines.iter().enumerate() {
                    p.text(egui::pos2(inner.min.x + 16.0,
                                      y + i as f32 * 16.0),
                           egui::Align2::LEFT_TOP, line,
                           font.clone(), TEXT_SECONDARY);
                }
                y + lines.len() as f32 * 16.0 + 2.0
            }
            "list" => {
                let rows = list_rows(value.as_ref());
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
                let mut yy = y;
                for (idx, (label, val)) in rows.iter().enumerate() {
                    if yy > inner.max.y - 16.0 {
                        p.text(egui::pos2(inner.min.x, yy),
                               egui::Align2::LEFT_TOP,
                               format!("+{} more", rows.len() - idx),
                               mono(10.0), TEXT_SECONDARY);
                        yy += 15.0;
                        break;
                    }
                    draw_kv_row(p, inner, yy, label, val,
                                mono(10.0), mono(10.0));
                    p.line_segment(
                        [egui::pos2(inner.min.x, yy + 16.0),
                         egui::pos2(inner.max.x, yy + 16.0)],
                        egui::Stroke::new(1.0_f32, alpha(ACCENT_CYAN, 13)));
                    yy += 19.0;
                }
                yy
            }
            "chart" => {
                let chart_h = 64.0f32.min((inner.max.y - y).max(30.0));
                let chart = egui::Rect::from_min_size(
                    egui::pos2(inner.min.x, y),
                    egui::vec2(inner.width(), chart_h));
                let color = match widget.id.as_str() {
                    "cpu" => ACCENT_CYAN,
                    "ram" => ACCENT_PURPLE,
                    "disk" => ACCENT_GREEN,
                    "gpu" => ACCENT_YELLOW,
                    _ => ACCENT_BLUE,
                };
                let key = format!("{ext_id}\0{}", widget.action);
                if let Some(hist) = self.chart_hist.get(&key) {
                    if hist.len() > 1 {
                        let pts: Vec<egui::Pos2> = hist.iter().enumerate()
                            .map(|(i, v)| egui::pos2(
                                chart.min.x + chart.width() * i as f32
                                    / (hist.len() - 1) as f32,
                                chart.max.y - 2.0
                                    - (v.clamp(0.0, 100.0) / 100.0)
                                        * (chart.height() - 8.0)))
                            .collect();
                        for w in pts.windows(2) {
                            p.line_segment([w[0], w[1]],
                                           egui::Stroke::new(1.6_f32, color));
                        }
                    }
                }
                let text = match &value {
                    Some(v) => match sysinfo::parse_percent(v) {
                        Some(n) => format!("{n:.1}%"),
                        None => scalar_text(v),
                    },
                    None => if loading {
                        "loading\u{2026}".to_string()
                    } else {
                        "N/A".to_string()
                    },
                };
                let label = fit_text(p, &text, &mono(16.0), chart.width() - 4.0);
                p.text(chart.center(), egui::Align2::CENTER_CENTER,
                       &label, mono(16.0), ACCENT_CYAN);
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
            "progress" => {
                let obj = value.as_ref()
                    .and_then(|v| v.as_object()).cloned()
                    .unwrap_or_default();
                let progress = obj.get("progress")
                    .and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
                let total = obj.get("total")
                    .and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
                let status = obj.get("status").and_then(|s| s.as_str())
                    .unwrap_or(if loading { "loading" } else { "idle" });
                let current = obj.get("current").and_then(|s| s.as_str())
                    .unwrap_or("");
                let frac = if total > 0.0 {
                    (progress / total).clamp(0.0, 1.0)
                } else if status == "completed" {
                    1.0
                } else {
                    0.0
                };
                let bar = egui::Rect::from_min_size(
                    egui::pos2(inner.min.x, y),
                    egui::vec2(inner.width(), 8.0));
                p.rect_filled(bar, 4.0, BG_PRIMARY);
                p.rect_stroke(bar, 4.0,
                              egui::Stroke::new(1.0_f32, BORDER_COLOR),
                              egui::StrokeKind::Inside);
                if frac > 0.0 {
                    let fill = egui::Rect::from_min_size(
                        bar.min, egui::vec2(bar.width() * frac, 8.0));
                    p.rect_filled(fill, 3.0, ACCENT_CYAN);
                }
                let label = if total > 0.0 {
                    format!("{progress:.0} / {total:.0}")
                } else {
                    status.to_string()
                };
                let label = fit_text(p, &label, &mono(10.0), inner.width());
                p.text(egui::pos2(inner.center().x, y + 12.0),
                       egui::Align2::CENTER_TOP, &label,
                       mono(10.0), ACCENT_CYAN);
                if current.is_empty() {
                    y + 28.0
                } else {
                    let cur = fit_text(p, current, &mono(10.0), inner.width());
                    p.text(egui::pos2(inner.center().x, y + 26.0),
                           egui::Align2::CENTER_TOP, &cur,
                           mono(10.0), TEXT_SECONDARY);
                    y + 42.0
                }
            }
            // text and anything unknown: scalar big, object as rows.
            _ => {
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
                        let mut yy = y;
                        let mut shown = 0usize;
                        for (k, v) in obj.iter().take(12) {
                            if yy > inner.max.y - 16.0 {
                                break;
                            }
                            draw_kv_row(p, inner, yy, k, &scalar_text(v),
                                        mono(10.5), mono(10.5));
                            yy += 18.0;
                            shown += 1;
                        }
                        if obj.len() > shown && yy <= inner.max.y - 14.0 {
                            p.text(egui::pos2(inner.min.x, yy),
                                   egui::Align2::LEFT_TOP,
                                   format!("+{} more", obj.len() - shown),
                                   mono(10.0), TEXT_SECONDARY);
                            yy += 15.0;
                        }
                        yy
                    }
                    Some(serde_json::Value::Array(_)) => {
                        // A list value in a text widget: rows, not JSON.
                        // An empty list (no notes/projects yet) is a
                        // state to say, not a blank card.
                        let rows = list_rows(value.as_ref());
                        if rows.is_empty() {
                            p.text(egui::pos2(inner.min.x, y),
                                   egui::Align2::LEFT_TOP,
                                   "(no items yet)",
                                   mono(12.0), TEXT_SECONDARY);
                            return y + 20.0;
                        }
                        let mut yy = y;
                        for (idx, (label, val)) in rows.iter().enumerate() {
                            if yy > inner.max.y - 16.0 {
                                p.text(egui::pos2(inner.min.x, yy),
                                       egui::Align2::LEFT_TOP,
                                       format!("+{} more",
                                               rows.len() - idx),
                                       mono(10.0), TEXT_SECONDARY);
                                yy += 15.0;
                                break;
                            }
                            draw_kv_row(p, inner, yy, label, val,
                                        mono(10.5), mono(10.5));
                            yy += 18.0;
                        }
                        yy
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

    fn hover(&self, ui: &mut egui::Ui, rect: egui::Rect, id: &str) -> bool {
        ui.interact(rect, egui::Id::new(id), egui::Sense::hover()).hovered()
    }

    fn card_console(&mut self, ui: &mut egui::Ui, rect: egui::Rect) {
        let p = ui.painter().clone();
        // .widget-terminal: rgba(0,0,0,0.6), border rgba(green,0.15)
        p.rect_filled(rect, 4.0, egui::Color32::from_rgb(5, 7, 10));
        p.rect_stroke(rect, 4.0, egui::Stroke::new(1.0_f32, alpha(ACCENT_GREEN, 38)),
                      egui::StrokeKind::Inside);
        let host = std::fs::read_to_string("/etc/hostname")
            .map(|s| s.trim().to_string()).ok()
            .filter(|s| !s.is_empty())
            .or_else(|| std::env::var("HOSTNAME").ok())
            .unwrap_or_else(|| "coreframe".into());
        let user = std::env::var("USER").unwrap_or_else(|_| "root".into());
        p.text(rect.min + egui::vec2(6.0, 5.0), egui::Align2::LEFT_TOP,
               format!("{user}@{host}:~#"), mono(11.0),
               egui::Color32::from_rgb(0xd0, 0xd8, 0xe0));
    }

    fn card_gallery(&mut self, ui: &mut egui::Ui, rect: egui::Rect) {
        let hovered = self.hover(ui, rect, "card-gallery");
        let p = ui.painter().clone();
        paint_card(&p, rect, hovered);
        // Tile colours sampled from the reference dashboard capture.
        let colors = [(0x00, 0xb4, 0xdd), (0x76, 0x52, 0xdd), (0xd9, 0x79, 0x3f),
                      (0x3c, 0xc8, 0x8c), (0xdc, 0x3c, 0x78), (0xf0, 0xc8, 0x3c)];
        let inner = rect.shrink(10.0);
        let tw = (inner.width() - 16.0) / 3.0;
        let th = 118.0;
        for (i, (r, g, b)) in colors.iter().enumerate() {
            let tile = egui::Rect::from_min_size(
                egui::pos2(inner.min.x + (i % 3) as f32 * (tw + 8.0),
                           inner.min.y + (i / 3) as f32 * (th + 8.0)),
                egui::vec2(tw, th));
            p.rect_filled(tile, 0.0, egui::Color32::from_rgb(*r, *g, *b));
            p.circle_filled(tile.center(), 34.0,
                            egui::Color32::from_rgb(0x0a, 0x0e, 0x1a));
            p.text(tile.center(), egui::Align2::CENTER_CENTER,
                   format!("{}", i + 1), mono(9.0), TEXT_SECONDARY);
        }
    }

    fn card_processes(&mut self, ui: &mut egui::Ui, rect: egui::Rect) {
        let hovered = self.hover(ui, rect, "card-procs");
        let p = ui.painter().clone();
        paint_card(&p, rect, hovered);
        card_header(&p, rect, "PROCESS MANAGER");
        let inner = rect.shrink(10.0);
        let filter_rect = egui::Rect::from_min_size(
            egui::pos2(inner.min.x, rect.min.y + 26.0),
            egui::vec2(inner.width() - 64.0, 24.0));
        let mut filter = std::mem::take(&mut self.filter);
        text_input(ui, filter_rect, &mut filter, "Filter processes...",
                   false, "process-filter");
        self.filter = filter;
        p.text(egui::pos2(filter_rect.max.x + 8.0, filter_rect.min.y + 5.0),
               egui::Align2::LEFT_TOP, format!("{}", self.sample.proc_count),
               mono(11.0), TEXT_SECONDARY);
        let exp = egui::Rect::from_min_size(
            egui::pos2(rect.max.x - 34.0, rect.min.y + 26.0), egui::vec2(24.0, 24.0));
        icon_button(ui, exp, Icon::Expand, "proc-expand", false, IconStyle::Card);

        let cpu_text = self.sample.cpu_pct
            .map(|v| format!("{v:.1}%")).unwrap_or_else(|| "N/A".into());
        let ram_text = self.sample.ram_pct()
            .map(|v| format!("{v:.1}%")).unwrap_or_else(|| "N/A".into());
        // Totals in one clipped summary line, never over the headers.
        let stats = format!("{} procs \u{00b7} CPU {} \u{00b7} RAM {}",
                            self.sample.proc_count, cpu_text, ram_text);
        p.text(egui::pos2(inner.min.x, rect.min.y + 55.0),
               egui::Align2::LEFT_TOP,
               fit_text(&p, &stats, &mono(9.0), inner.width()),
               mono(9.0), TEXT_SECONDARY);

        // Adaptive columns: 2-col cards keep NAME/CPU/MEM, wider cards
        // add DISK. Numeric columns are right-aligned and the name is
        // ellipsized inside its own column budget.
        let close_cx = inner.max.x - 6.0;
        let close_left = close_cx - 6.0;
        let wide = inner.width() >= 240.0;
        let col_w = 34.0;
        let (disk_right, mem_right, cpu_right) = if wide {
            let disk_right = close_left - 6.0;
            let mem_right = disk_right - col_w - 4.0;
            let cpu_right = mem_right - col_w - 4.0;
            (Some(disk_right), mem_right, cpu_right)
        } else {
            let mem_right = close_left - 6.0;
            let cpu_right = mem_right - 36.0;
            (None, mem_right, cpu_right)
        };
        let name_x = inner.min.x + 18.0;
        let name_max = (cpu_right - 34.0 - 6.0 - name_x).max(10.0);

        let head_y = rect.min.y + 72.0;
        let hfont = mono(8.5);
        p.text(egui::pos2(name_x, head_y), egui::Align2::LEFT_TOP,
               "NAME", hfont.clone(), TEXT_SECONDARY);
        p.text(egui::pos2(cpu_right, head_y), egui::Align2::RIGHT_TOP,
               "CPU%", hfont.clone(), ACCENT_CYAN);
        p.text(egui::pos2(mem_right, head_y), egui::Align2::RIGHT_TOP,
               "MEM%", hfont.clone(), TEXT_SECONDARY);
        if let Some(dr) = disk_right {
            p.text(egui::pos2(dr, head_y), egui::Align2::RIGHT_TOP,
                   "DISK", hfont, TEXT_SECONDARY);
        }

        let procs: Vec<(String, f32, f32)> = self.sample.procs.iter()
            .filter(|pr| self.filter.is_empty()
                || pr.name.to_lowercase().contains(&self.filter.to_lowercase()))
            .take(24).map(|pr| (pr.name.clone(), pr.cpu, pr.mem)).collect();
        if procs.is_empty() {
            p.text(egui::pos2(inner.min.x, head_y + 22.0),
                   egui::Align2::LEFT_TOP,
                   if self.sample.proc_count == 0 {
                       "no process data on this platform"
                   } else {
                       "no processes match the filter"
                   },
                   mono(11.0), TEXT_SECONDARY);
            return;
        }
        let row_font = mono(10.5);
        let first_row = rect.min.y + 90.0;
        for (i, (name, cpu, mem)) in procs.iter().enumerate() {
            let y = first_row + i as f32 * 21.0;
            if y > rect.max.y - 18.0 { break; }
            let icon = if name.starts_with("python") { Icon::Gear }
                else if name.starts_with("systemd") { Icon::Bolt }
                else if name.starts_with("bash") { Icon::Monitor }
                else { Icon::Circle };
            let icolor = if icon == Icon::Bolt { ACCENT_YELLOW }
                else if icon == Icon::Gear { TEXT_SECONDARY }
                else { TEXT_MUTED };
            draw_icon(&p, icon, egui::pos2(inner.min.x + 7.0, y + 6.0),
                      11.0, icolor);
            let nm = fit_text(&p, name, &row_font, name_max);
            p.text(egui::pos2(name_x, y), egui::Align2::LEFT_TOP,
                   &nm, row_font.clone(), TEXT_PRIMARY);
            p.text(egui::pos2(cpu_right, y), egui::Align2::RIGHT_TOP,
                   format!("{cpu:.1}%"), row_font.clone(), ACCENT_CYAN);
            p.text(egui::pos2(mem_right, y), egui::Align2::RIGHT_TOP,
                   format!("{mem:.1}%"), row_font.clone(), ACCENT_PURPLE);
            if let Some(dr) = disk_right {
                p.text(egui::pos2(dr, y), egui::Align2::RIGHT_TOP,
                       "-", row_font.clone(), TEXT_SECONDARY);
            }
            draw_icon(&p, Icon::X, egui::pos2(close_cx, y + 6.0),
                      11.0, alpha(ACCENT_RED, 170));
        }
    }

    fn card_ideas(&mut self, ui: &mut egui::Ui, rect: egui::Rect) {
        let hovered = self.hover(ui, rect, "card-ideas");
        let p = ui.painter().clone();
        paint_card(&p, rect, hovered);
        card_header(&p, rect, "IDEAS CANVAS");
        p.text(rect.min + egui::vec2(14.0, 34.0), egui::Align2::LEFT_TOP,
               "Projects", sans(13.0), TEXT_PRIMARY);
        let new_btn = egui::Rect::from_min_size(
            egui::pos2(rect.max.x - 62.0, rect.min.y + 30.0), egui::vec2(48.0, 20.0));
        widget_button(ui, new_btn, "+ New", "ideas-new");
        let c = egui::pos2(rect.center().x, rect.min.y + rect.height() * 0.55);
        draw_icon(&p, Icon::Target, c, 28.0, alpha(ACCENT_RED, 220));
        p.text(egui::pos2(rect.center().x, c.y + 26.0), egui::Align2::CENTER_TOP,
               "No projects yet", sans(11.0), TEXT_SECONDARY);
    }

    fn card_metadata(&mut self, ui: &mut egui::Ui, rect: egui::Rect) {
        let hovered = self.hover(ui, rect, "card-metadata");
        let p = ui.painter().clone();
        paint_card(&p, rect, hovered);
        card_header(&p, rect, "METADATA STRIPPER");
        let refresh = egui::Rect::from_min_size(
            egui::pos2(rect.max.x - 40.0, rect.min.y + 8.0), egui::vec2(28.0, 28.0));
        p.rect_filled(refresh, 4.0, BG_TERTIARY);
        icon_button(ui, refresh, Icon::Refresh, "meta-refresh", false, IconStyle::Meta);
        // Upload / download / folder actions, centred low like the original.
        let icons = [Icon::Upload, Icon::Download, Icon::Folder];
        let total = 3.0 * 32.0 + 2.0 * 8.0;
        for (i, icon) in icons.iter().enumerate() {
            let r = egui::Rect::from_min_size(
                egui::pos2(rect.center().x - total / 2.0 + i as f32 * 40.0,
                           rect.max.y - 64.0),
                egui::vec2(32.0, 32.0));
            p.rect_filled(r, 4.0, BG_TERTIARY);
            icon_button(ui, r, *icon, &format!("meta-{i}"), false, IconStyle::Meta);
        }
    }

    fn card_notes(&mut self, ui: &mut egui::Ui, rect: egui::Rect) {
        let hovered = self.hover(ui, rect, "card-notes");
        let p = ui.painter().clone();
        paint_card(&p, rect, hovered);
        p.text(rect.min + egui::vec2(10.0, 9.0), egui::Align2::LEFT_TOP,
               "Notes", sans(10.0), TEXT_SECONDARY);
        p.text(egui::pos2(rect.max.x - 10.0, rect.min.y + 9.0),
               egui::Align2::RIGHT_TOP, "0 notes", sans(10.0), TEXT_SECONDARY);
        draw_icon(&p, Icon::File, egui::pos2(rect.center().x, rect.min.y + 58.0),
                  22.0, TEXT_SECONDARY);
        p.text(egui::pos2(rect.center().x, rect.min.y + 78.0),
               egui::Align2::CENTER_TOP, "No notes yet", sans(11.0), TEXT_SECONDARY);
        let add = egui::Rect::from_min_size(
            egui::pos2(rect.min.x + 10.0, rect.max.y - 34.0), egui::vec2(96.0, 22.0));
        widget_button(ui, add, "+ Add Note", "notes-add");
    }

    fn card_vault(&mut self, ui: &mut egui::Ui, rect: egui::Rect) {
        let hovered = self.hover(ui, rect, "card-vault");
        let p = ui.painter().clone();
        paint_card(&p, rect, hovered);
        card_header(&p, rect, "VAULT MANAGER");
        draw_icon(&p, Icon::Lock, rect.min + egui::vec2(16.0, 34.0), 12.0,
                  ACCENT_YELLOW);
        p.text(rect.min + egui::vec2(26.0, 28.0), egui::Align2::LEFT_TOP,
               "Vault", sans(11.0), TEXT_PRIMARY);
        // Locked badge: orange outline pill
        let badge = egui::Rect::from_min_size(
            egui::pos2(rect.max.x - 58.0, rect.min.y + 24.0), egui::vec2(48.0, 18.0));
        p.rect_stroke(badge, 9.0, egui::Stroke::new(1.0_f32, alpha(ACCENT_ORANGE, 160)),
                      egui::StrokeKind::Inside);
        p.text(badge.center(), egui::Align2::CENTER_CENTER, "Locked",
               sans(10.0), ACCENT_ORANGE);
        draw_icon(&p, Icon::Lock, egui::pos2(rect.center().x, rect.min.y + 72.0),
                  26.0, ACCENT_YELLOW);
        let desc = "Create your encrypted vault. Notes are\nencrypted with your password; there\nis no recovery if you forget it.";
        p.text(egui::pos2(rect.center().x, rect.min.y + 94.0),
               egui::Align2::CENTER_TOP, desc, sans(10.5), TEXT_SECONDARY);
        let inner = rect.shrink(10.0);
        let pw1 = egui::Rect::from_min_size(
            egui::pos2(inner.min.x, rect.min.y + 146.0),
            egui::vec2(inner.width(), 26.0));
        let pw2 = pw1.translate(egui::vec2(0.0, 34.0));
        let mut a = std::mem::take(&mut self.vault_pw);
        let mut b = std::mem::take(&mut self.vault_pw2);
        text_input(ui, pw1, &mut a, "Password", true, "vault-pw1");
        text_input(ui, pw2, &mut b, "Repeat password", true, "vault-pw2");
        self.vault_pw = a; self.vault_pw2 = b;
        let create = egui::Rect::from_min_size(
            egui::pos2(rect.center().x - 52.0, rect.max.y - 44.0),
            egui::vec2(104.0, 28.0));
        widget_button(ui, create, "Create vault", "vault-create");
    }

    fn card_system(&mut self, ui: &mut egui::Ui, rect: egui::Rect) {
        let hovered = self.hover(ui, rect, "card-system");
        let p = ui.painter().clone();
        paint_card(&p, rect, hovered);
        // 2x2 chart cells like the original System Monitor.
        let half_w = rect.width() / 2.0;
        let half_h = rect.height() / 2.0;
        let cells = [
            (egui::pos2(rect.min.x, rect.min.y), "CPU"),
            (egui::pos2(rect.min.x + half_w, rect.min.y), "RAM"),
            (egui::pos2(rect.min.x, rect.min.y + half_h), "GPU"),
            (egui::pos2(rect.min.x + half_w, rect.min.y + half_h), "DISK"),
        ];
        for (origin, label) in cells {
            let cell = egui::Rect::from_min_size(origin, egui::vec2(half_w, half_h));
            p.rect_stroke(cell, 0.0, egui::Stroke::new(1.0_f32, alpha(BORDER_COLOR, 160)),
                          egui::StrokeKind::Inside);
            // faint chart grid
            for i in 1..4 {
                let x = cell.min.x + cell.width() * i as f32 / 4.0;
                let y = cell.min.y + cell.height() * i as f32 / 4.0;
                p.line_segment([egui::pos2(x, cell.min.y), egui::pos2(x, cell.max.y)],
                               egui::Stroke::new(1.0_f32, alpha(BORDER_COLOR, 70)));
                p.line_segment([egui::pos2(cell.min.x, y), egui::pos2(cell.max.x, y)],
                               egui::Stroke::new(1.0_f32, alpha(BORDER_COLOR, 70)));
            }
            p.text(cell.min + egui::vec2(5.0, 4.0), egui::Align2::LEFT_TOP,
                   label, mono(8.0), TEXT_SECONDARY);
        }
        let chart = |hist: &[f32], cell: egui::Rect, color: egui::Color32,
                     fill: bool| {
            let pts: Vec<egui::Pos2> = hist.iter().enumerate().map(|(i, v)| {
                egui::pos2(cell.min.x + cell.width() * i as f32 / (hist.len() - 1) as f32,
                           cell.max.y - 4.0 - (v.clamp(0.0, 100.0) / 100.0)
                               * (cell.height() - 22.0))
            }).collect();
            if fill {
                let mut poly = pts.clone();
                poly.push(egui::pos2(cell.max.x, cell.max.y));
                poly.push(egui::pos2(cell.min.x, cell.max.y));
                p.add(egui::Shape::convex_polygon(poly, alpha(color, 40),
                                                  egui::Stroke::NONE));
            }
            for w in pts.windows(2) {
                p.line_segment([w[0], w[1]], egui::Stroke::new(1.4_f32, color));
            }
        };
        let cpu_cell = egui::Rect::from_min_size(rect.min, egui::vec2(half_w, half_h));
        let ram_cell = egui::Rect::from_min_size(
            egui::pos2(rect.min.x + half_w, rect.min.y), egui::vec2(half_w, half_h));
        chart(&self.cpu_hist, cpu_cell, egui::Color32::from_rgb(0xff, 0x44, 0x22), false);
        chart(&self.ram_hist, ram_cell, ACCENT_PURPLE, true);
        // Real values only: host system_monitor actions overlaid on
        // local sampling (sysinfo.rs); "N/A" when neither has a reading,
        // never an invented zero (disk used to be a hardcoded 3.2%).
        let pct_or_na = |v: Option<f32>| v
            .map(|n| format!("{n:.1}%")).unwrap_or_else(|| "N/A".into());
        p.text(cpu_cell.center() + egui::vec2(0.0, 6.0), egui::Align2::CENTER_CENTER,
               pct_or_na(self.sample.cpu_pct), mono(12.0), ACCENT_CYAN);
        p.text(egui::pos2(ram_cell.min.x + 22.0, ram_cell.min.y + 30.0),
               egui::Align2::LEFT_TOP,
               self.sample.ram_pct().map(|n| format!("{n:.0}%"))
                   .unwrap_or_else(|| "N/A".into()),
               mono(11.0), ACCENT_CYAN);
        if let (Some(used), Some(total)) =
            (self.sample.ram_used_gb, self.sample.ram_total_gb) {
            p.text(egui::pos2(ram_cell.min.x + 22.0, ram_cell.min.y + 46.0),
                   egui::Align2::LEFT_TOP,
                   format!("{used:.1}/{total:.1}G"),
                   mono(10.0), ACCENT_CYAN);
        }
        p.text(egui::pos2(rect.min.x + half_w / 2.0, rect.min.y + half_h + 38.0),
               egui::Align2::CENTER_CENTER,
               pct_or_na(self.sample.gpu_pct), mono(11.0), ACCENT_CYAN);
        p.text(egui::pos2(rect.min.x + half_w * 1.5, rect.min.y + half_h + 38.0),
               egui::Align2::CENTER_CENTER,
               pct_or_na(self.sample.disk_pct), mono(11.0), ACCENT_CYAN);
    }

    fn card_spotify(&mut self, ui: &mut egui::Ui, rect: egui::Rect) {
        let hovered = self.hover(ui, rect, "card-spotify");
        let p = ui.painter().clone();
        paint_card(&p, rect, hovered);
        let inner = rect.shrink(10.0);
        let input = egui::Rect::from_min_size(
            egui::pos2(inner.min.x, rect.min.y + 52.0),
            egui::vec2(inner.width(), 26.0));
        let mut url = std::mem::take(&mut self.spotify_url);
        text_input(ui, input, &mut url, "Spotify URL...", false,
                   "spotify-url");
        self.spotify_url = url;
        let dl = egui::Rect::from_min_size(
            egui::pos2(inner.min.x, rect.min.y + 86.0),
            egui::vec2(inner.width() - 36.0, 26.0));
        widget_button(ui, dl, "Download", "spotify-dl");
        let gear = egui::Rect::from_min_size(
            egui::pos2(dl.max.x + 8.0, dl.min.y), egui::vec2(28.0, 26.0));
        icon_button(ui, gear, Icon::Gear, "spotify-gear", false, IconStyle::Card);
    }

    fn card_fortune(&mut self, ui: &mut egui::Ui, rect: egui::Rect) {
        let hovered = self.hover(ui, rect, "card-fortune");
        let p = ui.painter().clone();
        paint_card(&p, rect, hovered);
        // Wrap long fortunes to the card width (real ones overflowed).
        let mut lines: Vec<String> = Vec::new();
        let mut line = String::new();
        for word in self.fortune.split_whitespace() {
            if line.len() + word.len() > 34 && !line.is_empty() {
                lines.push(std::mem::take(&mut line));
            }
            if !line.is_empty() { line.push(' '); }
            line.push_str(word);
        }
        if !line.is_empty() { lines.push(line); }
        let y0 = rect.min.y + 58.0 - (lines.len().saturating_sub(1)) as f32 * 8.0;
        for (i, l) in lines.iter().enumerate() {
            p.text(egui::pos2(rect.center().x, y0 + i as f32 * 16.0),
                   egui::Align2::CENTER_TOP, l, sans(12.0), TEXT_PRIMARY);
        }
        let crack = egui::Rect::from_min_size(
            egui::pos2(rect.center().x - 52.0, rect.min.y + 96.0),
            egui::vec2(64.0, 24.0));
        if widget_button(ui, crack, "Crack", "fortune-crack") {
            if self.connected && self.ext("fortune_cookie").is_some() {
                // Real action: GET /api/extension/fortune_cookie/get_fortune
                let _ = self.cmd_tx.send(Cmd::Fortune);
            } else {
                let idx = (self.started.elapsed().as_millis() as usize)
                    % FORTUNES.len();
                self.fortune = FORTUNES[idx].to_string();
            }
        }
        let gear = egui::Rect::from_min_size(
            egui::pos2(crack.max.x + 8.0, crack.min.y), egui::vec2(28.0, 24.0));
        icon_button(ui, gear, Icon::Gear, "fortune-gear", false, IconStyle::Card);
    }

    fn card_network(&mut self, ui: &mut egui::Ui, rect: egui::Rect) {
        let hovered = self.hover(ui, rect, "card-network");
        let p = ui.painter().clone();
        paint_card(&p, rect, hovered);
        card_header(&p, rect, "NETWORK MONITOR");
        draw_spaced(&p, rect.min + egui::vec2(10.0, 34.0), "PUBLIC IP",
                    mono(9.0), TEXT_SECONDARY, 1.0);
        // No network call from the shell: the original shows the live IP,
        // the native prototype keeps it on demand (privacy + offline).
        p.text(rect.min + egui::vec2(10.0, 50.0), egui::Align2::LEFT_TOP,
               "— check on demand —", mono(14.0), ACCENT_CYAN);
        p.text(rect.min + egui::vec2(10.0, 84.0), egui::Align2::LEFT_TOP,
               "VPN", mono(9.0), TEXT_SECONDARY);
        p.circle_filled(rect.min + egui::vec2(42.0, 90.0), 4.0, ACCENT_YELLOW);
        p.text(rect.min + egui::vec2(52.0, 84.0), egui::Align2::LEFT_TOP,
               "No VPN", mono(11.0), TEXT_SECONDARY);
        draw_spaced(&p, rect.min + egui::vec2(10.0, 116.0), "OPEN PORTS",
                    mono(9.0), TEXT_SECONDARY, 1.0);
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
            entry.fetched = Instant::now() - Duration::from_secs(3600);
        }
        self.last_snapshot = Instant::now() - Duration::from_secs(60);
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
                let label = "EDIT \u{2014} Drag to move, right-click a widget for size";
                p.text(bar.center() + egui::vec2(-40.0, 0.0),
                       egui::Align2::CENTER_CENTER, label,
                       mono(11.0), ACCENT_CYAN);
                let btn = egui::Rect::from_center_size(
                    bar.center() + egui::vec2(230.0, 0.0),
                    egui::vec2(76.0, 24.0));
                if widget_button(ui, btn, "Exit", "edit-exit") {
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
                let (name, version, menu_items, icon) = match self.ext(ext_id) {
                    Some(e) => (e.name.clone(), e.version.clone(),
                                e.menu_items.clone(), ext_icon_name(e)),
                    None => (ext_id.clone(), String::new(), Vec::new(),
                             "box".to_string()),
                };
                rows.push((None, format!("{name}\0v{version}"), false,
                           "#header".to_string()));
                for mi in &menu_items {
                    rows.push((Some(icon.clone()), mi.label.clone(), false,
                               format!("menu:{}", mi.action)));
                }
                if !menu_items.is_empty() {
                    rows.push((None, String::new(), false, String::new()));
                }
                item(&mut rows, "refresh-cw", "Refresh".into(), false,
                     "refresh");
                let (w, h) = self.active()
                    .and_then(|sc| sc.pos_of(ext_id))
                    .map(|p| (p.w, p.h)).unwrap_or((2, 2));
                item(&mut rows, "edit",
                     if self.edit_mode { "Exit edit mode".into() }
                     else { "Edit widget".into() }, false, "edit-mode");
                item(&mut rows, "edit",
                     format!("Edit width ({w})"), false, "resize-w");
                item(&mut rows, "edit",
                     format!("Edit height ({h})"), false, "resize-h");
                item(&mut rows, "trash-2", "Hide widget".into(), false,
                     "hide");
                rows.push((None, String::new(), false, String::new()));
                if !self.hidden_cards().is_empty() {
                    item(&mut rows, "eye", "Show hidden widgets...".into(),
                         false, "show-hidden");
                }
                item(&mut rows, "download", "Install extension...".into(),
                     false, "marketplace");
                item(&mut rows, "settings", "Settings".into(), false,
                     "settings");
            }
            MenuKind::Empty => {
                if !self.hidden_cards().is_empty() {
                    item(&mut rows, "eye", "Show hidden widgets...".into(),
                         false, "show-hidden");
                }
                item(&mut rows, "plus", "New scene".into(), false,
                     "new-scene");
                item(&mut rows, "refresh-cw", "Refresh".into(), false,
                     "refresh-all");
                rows.push((None, String::new(), false, String::new()));
                item(&mut rows, "download", "Install extension...".into(),
                     false, "marketplace");
                item(&mut rows, "settings", "Settings".into(), false,
                     "settings");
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
                        let (name, version) = label.split_once('\0')
                            .unwrap_or((label.as_str(), ""));
                        p.text(egui::pos2(rect.min.x + 14.0, y + 8.0),
                               egui::Align2::LEFT_TOP, name,
                               mono(11.0), TEXT_PRIMARY);
                        p.text(egui::pos2(rect.max.x - 14.0, y + 8.0),
                               egui::Align2::RIGHT_TOP, version,
                               mono(10.0), TEXT_MUTED);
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
                self.edit_mode = !self.edit_mode;
                if !self.edit_mode {
                    self.drag = None;
                }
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
        && !matches!(w.kind.as_str(),
                     "button" | "input" | "form" | "dropdown"))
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
        assert!(!is_custom_only(&[widget("text", "get_notes")]));
        assert!(!is_custom_only(&[widget("button", "")]));
        assert!(!is_custom_only(&[]));
    }

    #[test]
    fn list_rows_read_notes_and_projects() {
        let notes = serde_json::json!([
            {"id": 1, "title": "Shopping", "body": "milk"},
            {"id": 2, "name": "Project A"},
            "plain",
        ]);
        let rows = list_rows(Some(&notes));
        assert_eq!(rows[0], ("Shopping".into(), "milk".into()));
        assert_eq!(rows[1].0, "Project A");
        assert_eq!(rows[2], (String::new(), "plain".into()));
        assert!(list_rows(Some(&serde_json::json!([]))).is_empty());
    }
}

fn main() -> eframe::Result {
    let args: Vec<String> = std::env::args().collect();
    let opt = |name: &str| args.windows(2).find(|w| w[0] == name)
        .map(|w| w[1].clone());
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!("cf-native — CoreFrame native shell (egui, no web engine)\n\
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
            \n                    (0-based cells, same path as a mouse drag)");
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
    let start_scene = opt("--scene");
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
    eframe::run_native("CoreFrame", options, Box::new(move |_cc| {
        let mut app = App::new(screenshot, host_addr, host_port, combo,
                               simulate_drag);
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
        Ok(Box::new(app))
    }))
}
