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
//! Icons are the exact feather SVG contents from the web shell, flattened
//! to strokes in the CSS colour of each site; the logo is the real
//! static/logo.png, downscaled and embedded.

mod host;
mod hotkey;
mod layout;

use eframe::egui;
use std::collections::HashMap;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::{Duration, Instant};

use host::{Extension, HostClient, MarketItem, Snapshot};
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

#[derive(PartialEq, Clone, Copy)]
enum View { Dashboard, Marketplace, Settings }

struct Proc { name: String, cpu: f32, mem: f32 }

struct App {
    view: View,
    palette: bool,
    palette_query: String,
    started: Instant,
    clock_base_secs: u64,
    last_poll: Instant,
    cpu_pct: f32,
    cpu_hist: Vec<f32>,
    ram_hist: Vec<f32>,
    ram_used_gb: f32,
    ram_total_gb: f32,
    disk_pct: f32,
    procs: Vec<Proc>,
    proc_count: usize,
    prev_cpu: (u64, u64),
    prev_proc_ticks: HashMap<String, u64>,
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
    marketplace: Option<Vec<MarketItem>>,
    marketplace_error: Option<String>,
    marketplace_loading: bool,
    mkt_scroll: f32,
    confirm_install: Option<MarketItem>,
    hotkey: hotkey::HotkeyListener,
    hotkey_combo: hotkey::Combo,
    hotkey_status: String,
    simulate_drag: Option<(String, usize, usize)>,
    simulate_drag_done: bool,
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
    Marketplace,
    Install(String),
    Fortune,
}

enum Msg {
    Snapshot(Result<Snapshot, String>),
    Activated(Result<(), String>),
    SceneCreated(Result<String, String>),
    Saved(Result<(), String>),
    Marketplace(Result<Vec<MarketItem>, String>),
    Installed(Result<String, String>),
    Fortune(Result<String, String>),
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
                Cmd::Marketplace => Msg::Marketplace(client.marketplace()),
                Cmd::Install(id) => Msg::Installed(client.install(&id)),
                Cmd::Fortune => Msg::Fortune(
                    client.action_value("fortune_cookie", "get_fortune")
                        .map(|v| v.as_str().unwrap_or_default().to_string())),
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
            cpu_pct: 0.0, cpu_hist: vec![0.0; 60], ram_hist: vec![0.0; 60],
            ram_used_gb: 0.0, ram_total_gb: 0.0, disk_pct: 3.2,
            procs: Vec::new(), proc_count: 0, prev_cpu: (0, 0),
            prev_proc_ticks: HashMap::new(), fortune: FORTUNES[0].to_string(),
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
            drag: None, marketplace: None, marketplace_error: None,
            marketplace_loading: false, mkt_scroll: 0.0,
            confirm_install: None,
            hotkey: hotkey::spawn(hotkey_combo.clone()),
            hotkey_combo, hotkey_status: "registering".into(),
            simulate_drag, simulate_drag_done: false,
        };
        // Offline first paint: local state file (host widget_state shape)
        // or the reference layout. The host snapshot replaces it on connect.
        let (scenes, active) = layout::load_local()
            .unwrap_or_else(|| (vec![layout::default_scene()], "default".into()));
        app.scenes = scenes;
        app.active_scene = active;
        let (cmd_tx, msg_rx) = spawn_host_worker(host_addr, host_port);
        app.cmd_tx = cmd_tx;
        app.msg_rx = msg_rx;
        let _ = app.cmd_tx.send(Cmd::Snapshot);
        app.last_snapshot = Instant::now();
        app.poll();
        app.poll();
        let ram_pct = if app.ram_total_gb > 0.0 {
            100.0 * app.ram_used_gb / app.ram_total_gb } else { 0.0 };
        app.cpu_hist = vec![app.cpu_pct; 60];
        app.ram_hist = vec![ram_pct; 60];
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
        if id == self.active_scene || !self.scenes.iter().any(|s| s.id == id) {
            return;
        }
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
                label: "home".into(), cols: 12, rows: 6, widgets: Vec::new(),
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
                            self.active_scene = snap.active;
                        }
                    }
                    if first {
                        self.toast(format!(
                            "connected to CoreFrame host {}:{} (v{})",
                            self.host_addr, self.host_port, self.host_version));
                        if self.ext("fortune_cookie").is_some() {
                            let _ = self.cmd_tx.send(Cmd::Fortune);
                        }
                        if self.view == View::Marketplace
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
            }
        }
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
        // Real data from /proc, the same source System/Process Monitor use.
        let mut total_ticks = 0u64;
        if let Ok(stat) = std::fs::read_to_string("/proc/stat") {
            if let Some(line) = stat.lines().next() {
                let v: Vec<u64> = line.split_whitespace().skip(1)
                    .filter_map(|s| s.parse().ok()).collect();
                if v.len() >= 5 {
                    let idle = v[3] + v[4];
                    total_ticks = v.iter().sum();
                    let (pi, pt) = self.prev_cpu;
                    if pt > 0 && total_ticks > pt {
                        let dt = (total_ticks - pt) as f32;
                        self.cpu_pct = 100.0 * (1.0 - (idle - pi) as f32 / dt);
                    }
                    self.prev_cpu = (idle, total_ticks);
                }
            }
        }
        if let Ok(mem) = std::fs::read_to_string("/proc/meminfo") {
            let get = |k: &str| mem.lines().find(|l| l.starts_with(k))
                .and_then(|l| l.split_whitespace().nth(1))
                .and_then(|s| s.parse::<f32>().ok()).unwrap_or(0.0);
            let total = get("MemTotal:"); let avail = get("MemAvailable:");
            self.ram_total_gb = total / 1_048_576.0;
            self.ram_used_gb = (total - avail) / 1_048_576.0;
        }
        let ram_pct = if self.ram_total_gb > 0.0 {
            100.0 * self.ram_used_gb / self.ram_total_gb } else { 0.0 };
        self.cpu_hist.push(self.cpu_pct); self.cpu_hist.remove(0);
        self.ram_hist.push(ram_pct); self.ram_hist.remove(0);

        // Processes grouped by name, like the web Process Manager.
        let mut by_name: HashMap<String, (f32, u64, usize)> = HashMap::new();
        let mut ticks_now: HashMap<String, u64> = HashMap::new();
        let mut count = 0usize;
        if let Ok(rd) = std::fs::read_dir("/proc") {
            for e in rd.flatten() {
                let pid = e.file_name().to_string_lossy().to_string();
                if !pid.chars().all(|c| c.is_ascii_digit()) { continue; }
                let base = e.path();
                let comm = std::fs::read_to_string(base.join("comm"))
                    .map(|s| s.trim().to_string()).unwrap_or_default();
                if comm.is_empty() { continue; }
                count += 1;
                let rss_kb = std::fs::read_to_string(base.join("status")).ok()
                    .and_then(|s| s.lines().find(|l| l.starts_with("VmRSS:"))
                        .and_then(|l| l.split_whitespace().nth(1))
                        .and_then(|v| v.parse::<f32>().ok())).unwrap_or(0.0);
                let mem = if self.ram_total_gb > 0.0 {
                    100.0 * (rss_kb / 1_048_576.0) / self.ram_total_gb } else { 0.0 };
                // utime+stime (fields 14+15 of /proc/<pid>/stat)
                let ticks = std::fs::read_to_string(base.join("stat")).ok()
                    .and_then(|s| {
                        let rest = s.rsplit(") ").next()?.to_string();
                        let f: Vec<&str> = rest.split_whitespace().collect();
                        let u: u64 = f.get(11)?.parse().ok()?;
                        let st: u64 = f.get(12)?.parse().ok()?;
                        Some(u + st)
                    }).unwrap_or(0);
                ticks_now.insert(pid.clone(), ticks);
                let delta = ticks.saturating_sub(
                    *self.prev_proc_ticks.get(&pid).unwrap_or(&ticks));
                let entry = by_name.entry(comm).or_insert((0.0, 0, 0));
                entry.0 += mem; entry.1 += delta; entry.2 += 1;
            }
        }
        self.prev_proc_ticks = ticks_now;
        self.proc_count = count;
        let ncpu = std::thread::available_parallelism()
            .map(|n| n.get()).unwrap_or(1) as f32;
        let dt = 200.0f32; // ~2 s at USER_HZ=100, per-core basis
        let mut procs: Vec<Proc> = by_name.into_iter().map(|(name, (mem, delta, n))| {
            let label = if n > 1 { format!("{name} ({n})") } else { name };
            Proc { name: label, cpu: (delta as f32 / dt * 100.0 / ncpu).min(100.0), mem }
        }).collect();
        procs.sort_by(|a, b| b.cpu.partial_cmp(&a.cpu).unwrap()
            .then(b.mem.partial_cmp(&a.mem).unwrap()));
        procs.truncate(14);
        self.procs = procs;
        self.last_poll = Instant::now();
    }
}

// ---- text helpers: CSS letter-spacing, mono headers, glow ----
fn mono(size: f32) -> egui::FontId { egui::FontId::monospace(size) }
fn sans(size: f32) -> egui::FontId { egui::FontId::proportional(size) }

fn text_width(p: &egui::Painter, s: &str, font: egui::FontId, spacing: f32) -> f32 {
    let g = p.layout_no_wrap(s.to_string(), font, egui::Color32::WHITE);
    g.size().x + spacing * s.chars().count().saturating_sub(1) as f32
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
    p.rect_stroke(rect, 4.0, egui::Stroke::new(1.0, widget_border(hovered)),
                  egui::StrokeKind::Inside);
    let tick = alpha(ACCENT_CYAN, 51);
    p.line_segment([rect.min, rect.min + egui::vec2(8.0, 0.0)],
                   egui::Stroke::new(1.0, tick));
    p.line_segment([rect.min, rect.min + egui::vec2(0.0, 8.0)],
                   egui::Stroke::new(1.0, tick));
}

// ---- exact feather icons ----
// SVG contents copied verbatim from the web shell's static/js/feather.min.js
// (feather.icons[name].contents): plus, package, refresh-cw, settings, minus,
// file, upload, download, folder, lock, target, zap, monitor, circle, x,
// maximize-2. Feather defaults: viewBox 24, fill none, stroke currentColor,
// stroke-width 2, round caps/joins. Colour comes from the CSS `color` of
// each site, passed in by the caller.
#[derive(Clone, Copy, PartialEq)]
enum Icon { Plus, Package, Refresh, Gear, Minus, File, Upload, Download,
            Folder, Lock, Target, Bolt, Monitor, Circle, X, Expand, Home, Terminal }

fn feather_svg(icon: Icon) -> &'static str {
    match icon {
        Icon::Plus => "<line x1=\"12\" y1=\"5\" x2=\"12\" y2=\"19\"></line><line x1=\"5\" y1=\"12\" x2=\"19\" y2=\"12\"></line>",
        Icon::Package => "<line x1=\"16.5\" y1=\"9.4\" x2=\"7.5\" y2=\"4.21\"></line><path d=\"M21 16V8a2 2 0 0 0-1-1.73l-7-4a2 2 0 0 0-2 0l-7 4A2 2 0 0 0 3 8v8a2 2 0 0 0 1 1.73l7 4a2 2 0 0 0 2 0l7-4A2 2 0 0 0 21 16z\"></path><polyline points=\"3.27 6.96 12 12.01 20.73 6.96\"></polyline><line x1=\"12\" y1=\"22.08\" x2=\"12\" y2=\"12\"></line>",
        Icon::Refresh => "<polyline points=\"23 4 23 10 17 10\"></polyline><polyline points=\"1 20 1 14 7 14\"></polyline><path d=\"M3.51 9a9 9 0 0 1 14.85-3.36L23 10M1 14l4.64 4.36A9 9 0 0 0 20.49 15\"></path>",
        Icon::Gear => "<circle cx=\"12\" cy=\"12\" r=\"3\"></circle><path d=\"M19.4 15a1.65 1.65 0 0 0 .33 1.82l.06.06a2 2 0 0 1 0 2.83 2 2 0 0 1-2.83 0l-.06-.06a1.65 1.65 0 0 0-1.82-.33 1.65 1.65 0 0 0-1 1.51V21a2 2 0 0 1-2 2 2 2 0 0 1-2-2v-.09A1.65 1.65 0 0 0 9 19.4a1.65 1.65 0 0 0-1.82.33l-.06.06a2 2 0 0 1-2.83 0 2 2 0 0 1 0-2.83l.06-.06a1.65 1.65 0 0 0 .33-1.82 1.65 1.65 0 0 0-1.51-1H3a2 2 0 0 1-2-2 2 2 0 0 1 2-2h.09A1.65 1.65 0 0 0 4.6 9a1.65 1.65 0 0 0-.33-1.82l-.06-.06a2 2 0 0 1 0-2.83 2 2 0 0 1 2.83 0l.06.06a1.65 1.65 0 0 0 1.82.33H9a1.65 1.65 0 0 0 1-1.51V3a2 2 0 0 1 2-2 2 2 0 0 1 2 2v.09a1.65 1.65 0 0 0 1 1.51 1.65 1.65 0 0 0 1.82-.33l.06-.06a2 2 0 0 1 2.83 0 2 2 0 0 1 0 2.83l-.06.06a1.65 1.65 0 0 0-.33 1.82V9a1.65 1.65 0 0 0 1.51 1H21a2 2 0 0 1 2 2 2 2 0 0 1-2 2h-.09a1.65 1.65 0 0 0-1.51 1z\"></path>",
        Icon::Minus => "<line x1=\"5\" y1=\"12\" x2=\"19\" y2=\"12\"></line>",
        Icon::File => "<path d=\"M13 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V9z\"></path><polyline points=\"13 2 13 9 20 9\"></polyline>",
        Icon::Upload => "<path d=\"M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4\"></path><polyline points=\"17 8 12 3 7 8\"></polyline><line x1=\"12\" y1=\"3\" x2=\"12\" y2=\"15\"></line>",
        Icon::Download => "<path d=\"M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4\"></path><polyline points=\"7 10 12 15 17 10\"></polyline><line x1=\"12\" y1=\"15\" x2=\"12\" y2=\"3\"></line>",
        Icon::Folder => "<path d=\"M22 19a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h5l2 3h9a2 2 0 0 1 2 2z\"></path>",
        Icon::Lock => "<rect x=\"3\" y=\"11\" width=\"18\" height=\"11\" rx=\"2\" ry=\"2\"></rect><path d=\"M7 11V7a5 5 0 0 1 10 0v4\"></path>",
        Icon::Target => "<circle cx=\"12\" cy=\"12\" r=\"10\"></circle><circle cx=\"12\" cy=\"12\" r=\"6\"></circle><circle cx=\"12\" cy=\"12\" r=\"2\"></circle>",
        Icon::Bolt => "<polygon points=\"13 2 3 14 12 14 11 22 21 10 12 10 13 2\"></polygon>",
        Icon::Monitor => "<rect x=\"2\" y=\"3\" width=\"20\" height=\"14\" rx=\"2\" ry=\"2\"></rect><line x1=\"8\" y1=\"21\" x2=\"16\" y2=\"21\"></line><line x1=\"12\" y1=\"17\" x2=\"12\" y2=\"21\"></line>",
        Icon::Circle => "<circle cx=\"12\" cy=\"12\" r=\"10\"></circle>",
        Icon::X => "<line x1=\"18\" y1=\"6\" x2=\"6\" y2=\"18\"></line><line x1=\"6\" y1=\"6\" x2=\"18\" y2=\"18\"></line>",
        Icon::Expand => "<polyline points=\"15 3 21 3 21 9\"></polyline><polyline points=\"9 21 3 21 3 15\"></polyline><line x1=\"21\" y1=\"3\" x2=\"14\" y2=\"10\"></line><line x1=\"3\" y1=\"21\" x2=\"10\" y2=\"14\"></line>",
        Icon::Home => "<path d=\"M3 9l9-7 9 7v11a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z\"></path><polyline points=\"9 22 9 12 15 12 15 22\"></polyline>",
        Icon::Terminal => "<polyline points=\"4 17 10 11 4 5\"></polyline><line x1=\"12\" y1=\"19\" x2=\"20\" y2=\"19\"></line>",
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
    let mut toks: Vec<String> = Vec::new();
    let mut cur = String::new();
    for ch in d.chars() {
        if ch.is_ascii_alphabetic() {
            if !cur.trim().is_empty() { toks.push(cur.trim().to_string()); }
            cur = String::new();
            toks.push(ch.to_string());
        } else if ch == '-' && !cur.trim().is_empty()
            && !cur.trim_end().ends_with(['e', 'E']) {
            toks.push(cur.trim().to_string());
            cur = "-".to_string();
        } else {
            cur.push(ch);
        }
    }
    if !cur.trim().is_empty() { toks.push(cur.trim().to_string()); }

    let mut lines: Vec<Vec<(f32, f32)>> = Vec::new();
    let mut line: Vec<(f32, f32)> = Vec::new();
    let (mut x, mut y) = (0.0f32, 0.0f32);
    let (mut sx, mut sy) = (0.0f32, 0.0f32);
    let mut prev_c2: Option<(f32, f32)> = None;
    let mut cmd = 'M';
    let mut i = 0;
    let is_cmd = |t: &str| t.len() == 1 && t.chars().next().unwrap().is_ascii_alphabetic();
    while i < toks.len() {
        if is_cmd(&toks[i]) {
            cmd = toks[i].chars().next().unwrap();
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
            while v.len() < n && *i < toks.len() && !is_cmd(&toks[*i]) {
                v.extend(nums(&toks[*i]));
                *i += 1;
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

fn draw_icon(p: &egui::Painter, icon: Icon, c: egui::Pos2, size: f32,
             color: egui::Color32) {
    let s = size / 24.0;
    let pt = |x: f32, y: f32| c + egui::vec2((x - 12.0) * s, (y - 12.0) * s);
    // feather stroke-width 2 in viewBox units, round caps and joins
    let st = egui::Stroke::new(2.0 * s, color);
    let stroke_line = |pts: &[(f32, f32)]| {
        for w in pts.windows(2) {
            p.line_segment([pt(w[0].0, w[0].1), pt(w[1].0, w[1].1)], st);
        }
        for q in pts {
            p.circle_filled(pt(q.0, q.1), s, color);
        }
    };
    for tag in feather_svg(icon).split('<').skip(1) {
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

/// Scene label (feather name in widget_state) -> drawn icon.
fn scene_icon(label: &str) -> Icon {
    match label {
        "home" => Icon::Home,
        "terminal" => Icon::Terminal,
        "monitor" => Icon::Monitor,
        "folder" => Icon::Folder,
        "package" => Icon::Package,
        "settings" | "gear" => Icon::Gear,
        "lock" => Icon::Lock,
        "zap" | "bolt" => Icon::Bolt,
        _ => Icon::File,
    }
}

/// .widget-btn: padding 8px, rgba(cyan,0.06) fill, 1px rgba(cyan,0.15)
/// border, radius-sm 2px, cyan 11px mono uppercase letter-spacing 1px;
/// hover fill 0.15, border cyan, glow shadow.
fn widget_button(ui: &mut egui::Ui, rect: egui::Rect, label: &str,
                 id: &str) -> bool {
    let resp = ui.interact(rect, egui::Id::new(id), egui::Sense::click());
    let p = ui.painter();
    let (fill, border) = if resp.hovered() || resp.is_pointer_button_down_on() {
        for i in 1..=3 {
            p.rect_filled(rect.expand(i as f32 * 2.0), 2.0,
                          alpha(ACCENT_CYAN, 14));
        }
        (alpha(ACCENT_CYAN, 38), ACCENT_CYAN)
    } else {
        (alpha(ACCENT_CYAN, 15), alpha(ACCENT_CYAN, 38))
    };
    p.rect_filled(rect, 2.0, fill);
    p.rect_stroke(rect, 2.0, egui::Stroke::new(1.0, border),
                  egui::StrokeKind::Inside);
    let font = mono(11.0);
    let w = text_width(p, label, font.clone(), 1.0);
    draw_spaced(p, egui::pos2(rect.center().x - w / 2.0, rect.center().y - 7.0),
                label, font, ACCENT_CYAN, 1.0);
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
               active: bool, style: IconStyle) -> bool {
    let resp = ui.interact(rect, egui::Id::new(id), egui::Sense::click());
    let p = ui.painter();
    let hovered = resp.hovered();
    if active {
        // .scene-btn.active: fill rgba(cyan,0.25), glow, underline bar
        for i in 1..=3 {
            p.rect_filled(rect.expand(i as f32 * 2.0), 2.0, alpha(ACCENT_CYAN, 18));
        }
        p.rect_filled(rect, 2.0, alpha(ACCENT_CYAN, 64));
        p.rect_stroke(rect, 2.0, egui::Stroke::new(1.0, ACCENT_CYAN),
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
                               egui::Stroke::new(1.0, BORDER_COLOR));
                p.line_segment([egui::pos2(x, rect.max.y), egui::pos2(x2, rect.max.y)],
                               egui::Stroke::new(1.0, BORDER_COLOR));
                x += 7.0;
            }
            let mut y = rect.min.y;
            while y < rect.max.y {
                let y2 = (y + 4.0).min(rect.max.y);
                p.line_segment([egui::pos2(rect.min.x, y), egui::pos2(rect.min.x, y2)],
                               egui::Stroke::new(1.0, BORDER_COLOR));
                p.line_segment([egui::pos2(rect.max.x, y), egui::pos2(rect.max.x, y2)],
                               egui::Stroke::new(1.0, BORDER_COLOR));
                y += 7.0;
            }
        } else {
            p.rect_stroke(rect, 4.0, egui::Stroke::new(1.0, border),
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
    draw_icon(p, icon, rect.center(), icon_size, color);
    resp.clicked()
}

/// Text input styled as .widget-input / reset.css input.
fn text_input(ui: &mut egui::Ui, rect: egui::Rect, text: &mut String,
              hint: &str, password: bool) -> egui::Response {
    ui.scope(|ui| {
        let v = &mut ui.style_mut().visuals;
        v.extreme_bg_color = BG_PRIMARY;
        v.widgets.inactive.bg_stroke = egui::Stroke::new(1.0, BORDER_COLOR);
        v.widgets.hovered.bg_stroke = egui::Stroke::new(1.0, BORDER_COLOR);
        v.widgets.active.bg_stroke = egui::Stroke::new(1.0, ACCENT_CYAN);
        v.selection.stroke = egui::Stroke::new(1.0, ACCENT_CYAN);
        ui.style_mut().spacing.button_padding = egui::vec2(8.0, 5.0);
        let mut edit = egui::TextEdit::singleline(text)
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
            if (self.frames >= 30 && self.host_checked && !self.simulate_drag_done
                    && self.simulate_drag.is_none()
                    && (self.view != View::Marketplace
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
                self.topbar(ui, full);
                let main = egui::Rect::from_min_max(
                    egui::pos2(full.min.x, full.min.y + 40.0), full.max);
                match self.view {
                    View::Dashboard => self.dashboard(ui, main),
                    View::Marketplace => self.marketplace(ui, main),
                    View::Settings => self.settings(ui, main),
                }
                self.paint_scanlines(ui.painter(), full);
            });

        if self.palette { self.palette_window(ctx); }
        self.status_pill(ctx);
        self.confirm_install_window(ctx);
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
                           egui::Stroke::new(2.0, color));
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
                       egui::Stroke::new(1.0, BORDER_COLOR));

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
        let scene_list: Vec<(String, String, String)> = self.scenes.iter()
            .map(|sc| (sc.id.clone(), sc.name.clone(), sc.label.clone()))
            .collect();
        for (i, (id, name, label)) in scene_list.iter().enumerate() {
            let r = egui::Rect::from_min_size(
                egui::pos2(scene_x + i as f32 * 36.0, bar.min.y + 4.0),
                egui::vec2(32.0, 32.0));
            let active = *id == self.active_scene
                && self.view == View::Dashboard;
            if icon_button(ui, r, scene_icon(label),
                           &format!("scene-{id}"), active, IconStyle::Scene) {
                self.switch_scene(id);
            }
            ui.interact(r, egui::Id::new(format!("scene-tip-{id}")),
                        egui::Sense::hover()).on_hover_text(name);
        }
        let add_r = egui::Rect::from_min_size(
            egui::pos2(scene_x + scene_list.len() as f32 * 36.0, bar.min.y + 4.0),
            egui::vec2(32.0, 32.0));
        if icon_button(ui, add_r, Icon::Plus, "scene-add", false,
                       IconStyle::SceneAdd) {
            self.add_scene();
        }

        // Right info: hud dot, clock, install/package/reload/settings/minimize.
        let mut x = bar.max.x - 16.0;
        let btn = |ui: &mut egui::Ui, x: &mut f32, icon: Icon, id: &str| -> bool {
            *x -= 28.0;
            let r = egui::Rect::from_min_size(
                egui::pos2(*x, bar.min.y + 6.0), egui::vec2(28.0, 28.0));
            let clicked = icon_button(ui, r, icon, id, false, IconStyle::Topbar);
            *x -= 12.0;
            clicked
        };
        if btn(ui, &mut x, Icon::Minus, "btn-min") {}
        if btn(ui, &mut x, Icon::Gear, "btn-settings") { self.view = View::Settings; }
        if btn(ui, &mut x, Icon::Refresh, "btn-reload") {
            self.poll();
            self.last_snapshot = Instant::now() - Duration::from_secs(60);
        }
        if btn(ui, &mut x, Icon::Package, "btn-package") {
            self.view = View::Marketplace;
            if self.marketplace.is_none() { self.request_marketplace(); }
        }
        if btn(ui, &mut x, Icon::Plus, "btn-install") {
            self.view = View::Marketplace;
            if self.marketplace.is_none() { self.request_marketplace(); }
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
        p.circle_stroke(dot, 4.0, egui::Stroke::new(2.0,
                        egui::Color32::from_rgb(0x0d, 0x0d, 0x1a)));
    }

    /// Grid geometry: #main padding 8px 24px, 12 cols, gap 8px, 6 rows.
    fn grid(&self, main: egui::Rect) -> (f32, f32, f32, f32) {
        let gx = main.min.x + 24.0;
        let gy = main.min.y + 8.0;
        let gw = main.width() - 48.0;
        let gh = main.height() - 16.0;
        let col = (gw - 11.0 * 8.0) / 12.0;
        let row = (gh - 5.0 * 8.0) / 6.0;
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
        let widgets: Vec<(String, WidgetPos)> = scene.widgets.iter()
            .filter(|(_, w)| !w.hidden).cloned().collect();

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
            return;
        }

        // Target-cell highlight under the dragged card.
        if let Some(drag) = &self.drag {
            if let Some((col, row)) = self.drag_target(main, &scene, drag) {
                let target = self.cell(main, col, row, drag.from.w, drag.from.h);
                let p = ui.painter();
                p.rect_filled(target, 4.0, alpha(ACCENT_CYAN, 26));
                p.rect_stroke(target, 4.0,
                              egui::Stroke::new(1.5, ACCENT_CYAN),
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

            // Header drag handle (registered before card contents so
            // buttons/inputs inside the card keep priority).
            let header = egui::Rect::from_min_size(
                rect.min, egui::vec2(rect.width(), 26.0));
            let resp = ui.interact(header, egui::Id::new(format!("drag-{ext_id}")),
                                   egui::Sense::drag());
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
            self.card_by_id(ui, ext_id, draw_rect);
            if dragging_this {
                ui.painter().rect_stroke(draw_rect, 4.0,
                    egui::Stroke::new(1.5, alpha(ACCENT_CYAN, 200)),
                    egui::StrokeKind::Inside);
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
        match ext_id {
            "console" => self.card_console(ui, rect),
            "image_gallery" => self.card_gallery(ui, rect),
            "process_manager" => self.card_processes(ui, rect),
            "ideas_canvas" => self.card_ideas(ui, rect),
            "metadata_stripper" => self.card_metadata(ui, rect),
            "notes" => self.card_notes(ui, rect),
            "vault_manager" => self.card_vault(ui, rect),
            "system_monitor" => self.card_system(ui, rect),
            "spotify_downloader" => self.card_spotify(ui, rect),
            "fortune_cookie" => self.card_fortune(ui, rect),
            "network_monitor" => self.card_network(ui, rect),
            other => self.card_generic(ui, other, rect),
        }
    }

    /// Any extension without a native card yet: real name/version/status
    /// from the host instead of invented content.
    fn card_generic(&mut self, ui: &mut egui::Ui, ext_id: &str, rect: egui::Rect) {
        let hovered = self.hover(ui, rect, &format!("card-{ext_id}"));
        let p = ui.painter().clone();
        paint_card(&p, rect, hovered);
        let (name, version, status, color) = match self.ext(ext_id) {
            Some(e) => {
                let (status, color) = if let Some(err) = &e.load_error {
                    (format!("load error: {err}"), ACCENT_RED)
                } else if e.disabled {
                    ("disabled".to_string(), TEXT_SECONDARY)
                } else if e.pending {
                    ("loading\u{2026}".to_string(), ACCENT_YELLOW)
                } else {
                    ("running".to_string(), ACCENT_GREEN)
                };
                (e.name.clone(), e.version.clone(), status, color)
            }
            None => (ext_id.to_string(), String::new(),
                     if self.connected { "not installed".into() }
                     else { "offline".into() }, TEXT_SECONDARY),
        };
        card_header(&p, rect, &name.to_uppercase());
        p.circle_filled(rect.min + egui::vec2(16.0, 44.0), 4.0, color);
        p.text(rect.min + egui::vec2(26.0, 38.0), egui::Align2::LEFT_TOP,
               &status, sans(11.0), TEXT_SECONDARY);
        if !version.is_empty() {
            p.text(rect.min + egui::vec2(12.0, 58.0), egui::Align2::LEFT_TOP,
                   format!("v{version}"), mono(11.0), ACCENT_CYAN);
        }
        p.text(rect.min + egui::vec2(12.0, rect.height() - 26.0),
               egui::Align2::LEFT_TOP,
               "native card not built yet", sans(10.5), TEXT_SECONDARY);
    }

    fn hover(&self, ui: &mut egui::Ui, rect: egui::Rect, id: &str) -> bool {
        ui.interact(rect, egui::Id::new(id), egui::Sense::hover()).hovered()
    }

    fn card_console(&mut self, ui: &mut egui::Ui, rect: egui::Rect) {
        let p = ui.painter().clone();
        // .widget-terminal: rgba(0,0,0,0.6), border rgba(green,0.15)
        p.rect_filled(rect, 4.0, egui::Color32::from_rgb(5, 7, 10));
        p.rect_stroke(rect, 4.0, egui::Stroke::new(1.0, alpha(ACCENT_GREEN, 38)),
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
        text_input(ui, filter_rect, &mut filter, "Filter processes...", false);
        self.filter = filter;
        p.text(egui::pos2(filter_rect.max.x + 8.0, filter_rect.min.y + 5.0),
               egui::Align2::LEFT_TOP, format!("{}", self.proc_count),
               mono(11.0), TEXT_SECONDARY);
        let exp = egui::Rect::from_min_size(
            egui::pos2(rect.max.x - 34.0, rect.min.y + 26.0), egui::vec2(24.0, 24.0));
        icon_button(ui, exp, Icon::Expand, "proc-expand", false, IconStyle::Card);

        // Table head: NAME / CPU% / MEM% / DISK, 9px mono muted, sorted col cyan.
        let cols = [inner.min.x + 22.0, inner.min.x + inner.width() * 0.52,
                    inner.min.x + inner.width() * 0.70, inner.min.x + inner.width() * 0.90];
        let head_y = rect.min.y + 60.0;
        let ram_pct = if self.ram_total_gb > 0.0 {
            100.0 * self.ram_used_gb / self.ram_total_gb } else { 0.0 };
        p.text(egui::pos2(cols[0], head_y), egui::Align2::LEFT_TOP,
               "NAME", mono(9.0), TEXT_SECONDARY);
        p.text(egui::pos2(cols[1], head_y - 12.0), egui::Align2::LEFT_TOP,
               format!("{:.1}%", self.cpu_pct), mono(9.0), ACCENT_CYAN);
        draw_spaced(&p, egui::pos2(cols[1], head_y), "CPU%", mono(9.0),
                    ACCENT_CYAN, 0.5);
        p.text(egui::pos2(cols[2], head_y - 12.0), egui::Align2::LEFT_TOP,
               format!("{ram_pct:.1}% ({:.1}/{:.1} GB)",
                       self.ram_used_gb, self.ram_total_gb),
               mono(8.0), TEXT_SECONDARY);
        draw_spaced(&p, egui::pos2(cols[2], head_y), "MEM%", mono(9.0),
                    TEXT_SECONDARY, 0.5);
        draw_spaced(&p, egui::pos2(cols[3], head_y), "DISK", mono(9.0),
                    TEXT_SECONDARY, 0.5);

        let procs: Vec<(String, f32, f32)> = self.procs.iter()
            .filter(|pr| self.filter.is_empty()
                || pr.name.to_lowercase().contains(&self.filter.to_lowercase()))
            .take(11).map(|pr| (pr.name.clone(), pr.cpu, pr.mem)).collect();
        for (i, (name, cpu, mem)) in procs.iter().enumerate() {
            let y = head_y + 22.0 + i as f32 * 26.0;
            if y > rect.max.y - 16.0 { break; }
            let icon = if name.starts_with("python") { Icon::Gear }
                else if name.starts_with("systemd") { Icon::Bolt }
                else if name.starts_with("bash") { Icon::Monitor }
                else { Icon::Circle };
            let icolor = if icon == Icon::Bolt { ACCENT_YELLOW }
                else if icon == Icon::Gear { TEXT_SECONDARY }
                else { TEXT_MUTED };
            draw_icon(&p, icon, egui::pos2(inner.min.x + 8.0, y + 6.0), 13.0, icolor);
            p.text(egui::pos2(cols[0], y), egui::Align2::LEFT_TOP,
                   name, mono(11.0), TEXT_PRIMARY);
            p.text(egui::pos2(cols[1], y), egui::Align2::LEFT_TOP,
                   format!("{cpu:.1}%"), mono(11.0), ACCENT_CYAN);
            p.text(egui::pos2(cols[2], y), egui::Align2::LEFT_TOP,
                   format!("{mem:.1}%"), mono(11.0), ACCENT_PURPLE);
            p.text(egui::pos2(cols[3], y), egui::Align2::LEFT_TOP,
                   "-", mono(11.0), TEXT_SECONDARY);
            draw_icon(&p, Icon::X, egui::pos2(rect.max.x - 16.0, y + 6.0),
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
        p.rect_stroke(badge, 9.0, egui::Stroke::new(1.0, alpha(ACCENT_ORANGE, 160)),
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
        text_input(ui, pw1, &mut a, "Password", true);
        text_input(ui, pw2, &mut b, "Repeat password", true);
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
            p.rect_stroke(cell, 0.0, egui::Stroke::new(1.0, alpha(BORDER_COLOR, 160)),
                          egui::StrokeKind::Inside);
            // faint chart grid
            for i in 1..4 {
                let x = cell.min.x + cell.width() * i as f32 / 4.0;
                let y = cell.min.y + cell.height() * i as f32 / 4.0;
                p.line_segment([egui::pos2(x, cell.min.y), egui::pos2(x, cell.max.y)],
                               egui::Stroke::new(1.0, alpha(BORDER_COLOR, 70)));
                p.line_segment([egui::pos2(cell.min.x, y), egui::pos2(cell.max.x, y)],
                               egui::Stroke::new(1.0, alpha(BORDER_COLOR, 70)));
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
                p.line_segment([w[0], w[1]], egui::Stroke::new(1.4, color));
            }
        };
        let cpu_cell = egui::Rect::from_min_size(rect.min, egui::vec2(half_w, half_h));
        let ram_cell = egui::Rect::from_min_size(
            egui::pos2(rect.min.x + half_w, rect.min.y), egui::vec2(half_w, half_h));
        chart(&self.cpu_hist, cpu_cell, egui::Color32::from_rgb(0xff, 0x44, 0x22), false);
        chart(&self.ram_hist, ram_cell, ACCENT_PURPLE, true);
        let ram_pct = if self.ram_total_gb > 0.0 {
            100.0 * self.ram_used_gb / self.ram_total_gb } else { 0.0 };
        p.text(cpu_cell.center() + egui::vec2(0.0, 6.0), egui::Align2::CENTER_CENTER,
               format!("{:.1}%", self.cpu_pct), mono(12.0), ACCENT_CYAN);
        p.text(egui::pos2(ram_cell.min.x + 22.0, ram_cell.min.y + 30.0),
               egui::Align2::LEFT_TOP, format!("{ram_pct:.0}%"), mono(11.0), ACCENT_CYAN);
        p.text(egui::pos2(ram_cell.min.x + 22.0, ram_cell.min.y + 46.0),
               egui::Align2::LEFT_TOP,
               format!("{:.1}/{:.1}G", self.ram_used_gb, self.ram_total_gb),
               mono(10.0), ACCENT_CYAN);
        p.text(egui::pos2(rect.min.x + half_w / 2.0, rect.min.y + half_h + 38.0),
               egui::Align2::CENTER_CENTER, "N/A", mono(11.0), ACCENT_CYAN);
        p.text(egui::pos2(rect.min.x + half_w * 1.5, rect.min.y + half_h + 38.0),
               egui::Align2::CENTER_CENTER, format!("{:.1}%", self.disk_pct),
               mono(11.0), ACCENT_CYAN);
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
        text_input(ui, input, &mut url, "Spotify URL...", false);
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

    fn marketplace(&mut self, ui: &mut egui::Ui, main: egui::Rect) {
        let p = ui.painter().clone();
        draw_spaced(&p, main.min + egui::vec2(24.0, 18.0), "MARKETPLACE",
                    mono(16.0), TEXT_PRIMARY, 2.0);
        let subtitle = if self.connected {
            format!("Real registry via host {}:{} \u{00b7} {} installed",
                    self.host_addr, self.host_port, self.extensions.len())
        } else {
            "Host offline: the registry is served by the CoreFrame host."
                .to_string()
        };
        p.text(main.min + egui::vec2(24.0, 44.0), egui::Align2::LEFT_TOP,
               subtitle, sans(12.0), TEXT_SECONDARY);
        let refresh = egui::Rect::from_min_size(
            egui::pos2(main.max.x - 124.0, main.min.y + 16.0),
            egui::vec2(100.0, 26.0));
        if widget_button(ui, refresh, "Refresh", "mkt-refresh") {
            self.request_marketplace();
        }

        if self.marketplace_loading {
            p.text(main.center(), egui::Align2::CENTER_CENTER,
                   "loading registry\u{2026}", sans(13.0), TEXT_SECONDARY);
            return;
        }
        if let Some(err) = &self.marketplace_error {
            p.text(main.min + egui::vec2(24.0, 84.0),
                   egui::Align2::LEFT_TOP, err, sans(12.0), ACCENT_YELLOW);
            return;
        }
        let Some(items) = self.marketplace.clone() else {
            p.text(main.min + egui::vec2(24.0, 84.0),
                   egui::Align2::LEFT_TOP,
                   "Press Refresh to load the registry.",
                   sans(12.0), TEXT_SECONDARY);
            return;
        };

        // Wheel scroll over the grid.
        let scroll = ui.input(|i| i.smooth_scroll_delta.y);
        if ui.rect_contains_pointer(main) {
            self.mkt_scroll = (self.mkt_scroll - scroll).max(0.0);
        }
        let gx = main.min.x + 24.0;
        let gw = main.width() - 48.0;
        let cw = (gw - 24.0) / 3.0;
        let rows = (items.len() + 2) / 3;
        let max_scroll = (rows as f32 * 132.0 - (main.height() - 100.0)).max(0.0);
        self.mkt_scroll = self.mkt_scroll.min(max_scroll);

        for (i, item) in items.iter().enumerate() {
            let rect = egui::Rect::from_min_size(
                egui::pos2(gx + (i % 3) as f32 * (cw + 12.0),
                           main.min.y + 84.0 + (i / 3) as f32 * 132.0
                               - self.mkt_scroll),
                egui::vec2(cw, 120.0));
            if rect.max.y < main.min.y + 76.0 || rect.min.y > main.max.y {
                continue;
            }
            let hovered = self.hover(ui, rect, &format!("mkt-{}", item.id));
            paint_card(&p, rect, hovered);
            p.text(rect.min + egui::vec2(12.0, 12.0), egui::Align2::LEFT_TOP,
                   &item.name, sans(13.0), TEXT_PRIMARY);
            // Description wrapped by hand to the card width.
            let mut line = String::new();
            let mut y = rect.min.y + 34.0;
            for word in item.description.split_whitespace() {
                if line.len() + word.len() > 52 && !line.is_empty() {
                    p.text(egui::pos2(rect.min.x + 12.0, y),
                           egui::Align2::LEFT_TOP, &line,
                           sans(11.0), TEXT_SECONDARY);
                    y += 15.0;
                    line = String::new();
                    if y > rect.min.y + 64.0 { break; }
                }
                if !line.is_empty() { line.push(' '); }
                line.push_str(word);
            }
            if !line.is_empty() && y <= rect.min.y + 64.0 {
                p.text(egui::pos2(rect.min.x + 12.0, y),
                       egui::Align2::LEFT_TOP, &line,
                       sans(11.0), TEXT_SECONDARY);
            }
            p.text(rect.min + egui::vec2(12.0, rect.height() - 30.0),
                   egui::Align2::LEFT_TOP,
                   format!("v{} \u{00b7} {} \u{00b7} {}",
                           item.version, item.author, item.category),
                   mono(11.0), ACCENT_CYAN);
            let installed = self.ext(&item.id);
            let btn = egui::Rect::from_min_size(
                egui::pos2(rect.max.x - 108.0, rect.max.y - 38.0),
                egui::vec2(96.0, 26.0));
            if let Some(ext) = installed {
                p.text(btn.center(), egui::Align2::CENTER_CENTER,
                       format!("installed v{}", ext.version),
                       mono(10.0), ACCENT_GREEN);
            } else if !item.platform_compatible {
                p.text(btn.center(), egui::Align2::CENTER_CENTER,
                       "other platform", mono(10.0), TEXT_SECONDARY);
            } else if widget_button(ui, btn, "Install",
                                    &format!("mkt-install-{}", item.id)) {
                self.confirm_install = Some(item.clone());
            }
        }
    }

    /// Install confirmation: nothing is installed without this click.
    fn confirm_install_window(&mut self, ctx: &egui::Context) {
        let Some(item) = self.confirm_install.clone() else { return };
        let mut close = false;
        let mut install = false;
        egui::Window::new("confirm-install").title_bar(false).resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
            .fixed_size(egui::vec2(460.0, 190.0))
            .frame(egui::Frame::new().fill(BG_SECONDARY)
                .stroke(egui::Stroke::new(1.0, alpha(ACCENT_CYAN, 90)))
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
            let _ = self.cmd_tx.send(Cmd::Install(item.id.clone()));
            self.toast(format!("installing {} via host\u{2026}", item.name));
            close = true;
        }
        if close { self.confirm_install = None; }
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
                            egui::Stroke::new(1.0, alpha(color, 120)),
                            egui::StrokeKind::Inside);
        painter.circle_filled(rect.min + egui::vec2(12.0, 10.0), 3.5, color);
        draw_spaced(&painter, rect.min + egui::vec2(21.0, 4.0), &text,
                    font, TEXT_SECONDARY, 0.5);
    }

    fn settings(&mut self, ui: &mut egui::Ui, main: egui::Rect) {
        let p = ui.painter().clone();
        draw_spaced(&p, main.min + egui::vec2(24.0, 18.0), "SETTINGS",
                    mono(16.0), TEXT_PRIMARY, 2.0);
        let rect = egui::Rect::from_min_size(main.min + egui::vec2(24.0, 60.0),
                                             egui::vec2(560.0, 150.0));
        paint_card(&p, rect, false);
        card_header(&p, rect, "ENGINE");
        let rows = [
            ("Native shell (Rust) — this prototype", ACCENT_GREEN, true),
            ("WebView2 / WebKitGTK — legacy web cards", TEXT_SECONDARY, false),
            ("Servo cfview — experimental, separate asset", TEXT_SECONDARY, false),
        ];
        for (i, (label, color, active)) in rows.iter().enumerate() {
            let y = rect.min.y + 36.0 + i as f32 * 24.0;
            if *active {
                p.circle_filled(egui::pos2(rect.min.x + 18.0, y + 6.0), 4.0,
                                ACCENT_GREEN);
            } else {
                p.circle_stroke(egui::pos2(rect.min.x + 18.0, y + 6.0), 4.0,
                                egui::Stroke::new(1.0, TEXT_SECONDARY));
            }
            p.text(egui::pos2(rect.min.x + 30.0, y), egui::Align2::LEFT_TOP,
                   *label, sans(12.0), *color);
        }
        p.text(rect.min + egui::vec2(12.0, 116.0), egui::Align2::LEFT_TOP,
               "Web cards load only on demand; the dashboard never starts a web engine.",
               sans(11.0), TEXT_SECONDARY);
        let rect2 = egui::Rect::from_min_size(main.min + egui::vec2(24.0, 226.0),
                                              egui::vec2(560.0, 70.0));
        paint_card(&p, rect2, false);
        card_header(&p, rect2, "HOTKEY");
        p.text(rect2.min + egui::vec2(12.0, 34.0), egui::Align2::LEFT_TOP,
               "Command palette (global)", sans(12.0), TEXT_PRIMARY);
        p.text(egui::pos2(rect2.max.x - 12.0, rect2.min.y + 34.0),
               egui::Align2::RIGHT_TOP,
               format!("{} \u{00b7} {}", self.hotkey_combo.label(),
                       self.hotkey_status),
               mono(11.0), ACCENT_CYAN);
        let rect3 = egui::Rect::from_min_size(main.min + egui::vec2(24.0, 312.0),
                                              egui::vec2(560.0, 96.0));
        paint_card(&p, rect3, false);
        card_header(&p, rect3, "HOST");
        let host_line = if self.connected {
            format!("connected {}:{} \u{00b7} CoreFrame v{} \u{00b7} {} extensions",
                    self.host_addr, self.host_port, self.host_version,
                    self.extensions.len())
        } else {
            format!("offline \u{00b7} no host at {}:{} (retrying every 5 s)",
                    self.host_addr, self.host_port)
        };
        p.text(rect3.min + egui::vec2(12.0, 34.0), egui::Align2::LEFT_TOP,
               host_line, sans(12.0),
               if self.connected { ACCENT_GREEN } else { ACCENT_YELLOW });
        p.text(rect3.min + egui::vec2(12.0, 58.0), egui::Align2::LEFT_TOP,
               format!("offline layout file: {}",
                       layout::state_path().display()),
               mono(10.0), TEXT_SECONDARY);
    }

    fn palette_window(&mut self, ctx: &egui::Context) {
        egui::Window::new("palette").title_bar(false).resizable(false)
            .anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, 90.0))
            .fixed_size(egui::vec2(560.0, 320.0))
            .frame(egui::Frame::new().fill(BG_SECONDARY)
                .stroke(egui::Stroke::new(1.0, alpha(ACCENT_CYAN, 90)))
                .corner_radius(4.0).inner_margin(14.0))
            .show(ctx, |ui| {
                let rect = egui::Rect::from_min_size(ui.min_rect().min,
                                                     egui::vec2(532.0, 28.0));
                let mut q = std::mem::take(&mut self.palette_query);
                let resp = text_input(ui, rect, &mut q,
                           "Search actions, workspaces, clipboard, snippets...",
                           false);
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
                            self.view = View::Marketplace;
                            if self.marketplace.is_none() {
                                self.request_marketplace();
                            }
                        } else if a == "Open Settings" {
                            self.view = View::Settings;
                        } else if a == "Reload host data" {
                            self.last_snapshot =
                                Instant::now() - Duration::from_secs(60);
                        }
                    }
                }
            });
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) { self.palette = false; }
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
            \n  --scene <id>      start on this scene (local view; host active\
            \n                    scene is adopted on connect)\
            \n  --screenshot <p>  save a PNG after connecting, then exit\
            \n  --simulate-drag <ext:col,row>  QA: move a card, persist, \
            \n                    (0-based cells, same path as a mouse drag)");
        return Ok(());
    }
    let screenshot = opt("--screenshot");
    let view_arg = opt("--view");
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
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1600.0, 1000.0])
            .with_title("CoreFrame"),
        ..Default::default()
    };
    eframe::run_native("CoreFrame", options, Box::new(move |_cc| {
        let mut app = App::new(screenshot, host_addr, host_port, combo,
                               simulate_drag);
        match view_arg.as_deref() {
            Some("marketplace") => {
                app.view = View::Marketplace;
                app.request_marketplace();
            }
            Some("settings") => app.view = View::Settings,
            Some("palette") => app.palette = true,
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
