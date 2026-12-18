//! Toolmenus: the topbar tools (install / package / settings) open
//! dropdown menus and panels over the dashboard, mirroring the web
//! shell (widget-control/01-scenes.js settings dropdown, install.js
//! dialogs, 03-menus-styles.js extensions/scene settings). Nothing
//! here replaces the dashboard view, so the active scene is never
//! lost by opening Settings. Every list panel scrolls (wheel +
//! draggable scrollbar).

use eframe::egui;
use serde_json::Value;

use crate::host::{HostClient, MarketItem};
use crate::*;

#[derive(Clone, PartialEq)]
pub enum ToolMenu {
    Settings,
    Window,
    Engine,
    Autostart,
    Scenes,
    Extensions,
    Install,
    InstallFile,
    Marketplace,
    Providers,
    Provider(String, String), // (name, url)
    Package,
}

/// Host calls a toolmenu needs; run on the host worker thread.
pub enum ToolCmd {
    Restart,
    EngineInfo,
    SetEngine(String),
    AutostartInfo,
    SetAutostart(String),
    WindowMode(String),
    ExtEnable(String),
    ExtDisable(String),
    ExtDelete(String),
    ExtRevoke(String),
    Providers,
    ProviderAdd(String),
    ProviderRemove(usize),
    ProviderExts(String),
    ProviderInstall(String, String),
    InstallFile(String),
    Package(String, String),
}

pub struct ToolMsg {
    pub kind: &'static str,
    pub result: Result<Value, String>,
    /// (file name, bytes) for the package download.
    pub download: Option<(String, Vec<u8>)>,
}

impl ToolCmd {
    pub fn execute(self, client: &mut HostClient) -> ToolMsg {
        let (kind, result, download) = match self {
            ToolCmd::Restart => ("restart", client.restart(), None),
            ToolCmd::EngineInfo => ("engine", client.engine_info(), None),
            ToolCmd::SetEngine(e) => ("engine", client.set_engine(&e), None),
            ToolCmd::AutostartInfo => {
                ("autostart", client.autostart(), None)
            }
            ToolCmd::SetAutostart(m) => {
                ("autostart", client.set_autostart(&m), None)
            }
            ToolCmd::WindowMode(m) => {
                ("window", client.set_window_mode(&m), None)
            }
            ToolCmd::ExtEnable(id) => ("ext", client.ext_enable(&id), None),
            ToolCmd::ExtDisable(id) => {
                ("ext", client.ext_disable(&id), None)
            }
            ToolCmd::ExtDelete(id) => ("ext", client.ext_delete(&id), None),
            ToolCmd::ExtRevoke(id) => ("ext", client.ext_revoke(&id), None),
            ToolCmd::Providers => ("providers", client.providers(), None),
            ToolCmd::ProviderAdd(url) => {
                ("providers", client.provider_add(&url), None)
            }
            ToolCmd::ProviderRemove(i) => {
                ("providers", client.provider_remove(i), None)
            }
            ToolCmd::ProviderExts(url) => {
                ("provider-exts", client.provider_extensions(&url), None)
            }
            ToolCmd::ProviderInstall(url, id) => (
                "provider-install",
                client.provider_install(&url, &id),
                None,
            ),
            ToolCmd::InstallFile(path) => {
                ("install-file", client.install_file(&path), None)
            }
            ToolCmd::Package(id, author) => {
                match client.package_extension(&id, &author) {
                    Ok(bytes) => ("package", Ok(Value::Null),
                                  Some((format!("{id}.zip"), bytes))),
                    Err(e) => ("package", Err(e), None),
                }
            }
        };
        ToolMsg { kind, result, download }
    }
}

/// Wheel + scrollbar for a clipped list area. Returns the y offset to
/// subtract from content coordinates; paints the scrollbar thumb.
pub fn scroll_offset(ui: &mut egui::Ui, area: egui::Rect, content_h: f32,
                     scroll: &mut f32, id: &str) -> f32 {
    let max_scroll = (content_h - area.height()).max(0.0);
    if ui.rect_contains_pointer(area) {
        let delta = ui.input(|i| i.smooth_scroll_delta.y);
        if delta != 0.0 {
            *scroll = (*scroll - delta).clamp(0.0, max_scroll);
        }
    }
    *scroll = scroll.clamp(0.0, max_scroll);
    if max_scroll > 0.0 {
        let track = egui::Rect::from_min_max(
            egui::pos2(area.max.x - 6.0, area.min.y),
            egui::pos2(area.max.x - 1.0, area.max.y));
        let thumb_h = (area.height() * area.height() / content_h).max(28.0);
        let thumb_y = track.min.y
            + (track.height() - thumb_h) * (*scroll / max_scroll);
        let thumb = egui::Rect::from_min_size(
            egui::pos2(track.min.x, thumb_y), egui::vec2(5.0, thumb_h));
        let resp = ui.interact(track, egui::Id::new(format!("scroll-{id}")),
                               egui::Sense::drag());
        if resp.dragged() {
            if let Some(pos) = resp.interact_pointer_pos() {
                let frac = ((pos.y - track.min.y - thumb_h / 2.0)
                    / (track.height() - thumb_h).max(1.0)).clamp(0.0, 1.0);
                *scroll = frac * max_scroll;
            }
        }
        let p = ui.painter();
        p.rect_filled(track, 2.0, alpha(BORDER_COLOR, 120));
        p.rect_filled(thumb, 2.0,
                      alpha(ACCENT_CYAN, if resp.hovered() { 200 } else { 120 }));
    }
    *scroll
}

/// One .ctx-menu-item row: feather icon, label, optional check/badge.
fn menu_row(ui: &mut egui::Ui, rect: egui::Rect, icon: &str, label: &str,
            badge: Option<&str>, checked: bool, danger: bool,
            id: &str) -> bool {
    let resp = ui.interact(rect, egui::Id::new(id), egui::Sense::click());
    let p = ui.painter();
    if resp.hovered() {
        p.rect_filled(rect, 0.0, alpha(ACCENT_CYAN, 20));
    }
    let color = if danger {
        ACCENT_RED
    } else if resp.hovered() || checked {
        ACCENT_CYAN
    } else {
        TEXT_SECONDARY
    };
    let mut x = rect.min.x + 14.0;
    if checked {
        feather::draw(p, "check", egui::pos2(x + 8.0, rect.center().y),
                      16.0, ACCENT_CYAN);
        x += 22.0;
    }
    feather::draw(p, icon, egui::pos2(x + 8.0, rect.center().y), 16.0, color);
    let room = ((rect.max.x - x - 60.0) / 6.6) as usize;
    p.text(egui::pos2(x + 24.0, rect.center().y),
           egui::Align2::LEFT_CENTER, truncate(label, room.max(8)),
           mono(11.0), color);
    if let Some(badge) = badge {
        p.text(egui::pos2(rect.max.x - 14.0, rect.center().y),
               egui::Align2::RIGHT_CENTER, badge, mono(10.0),
               if badge == "OFF" { TEXT_SECONDARY } else { ACCENT_GREEN });
    }
    resp.clicked()
}

fn separator(p: &egui::Painter, rect: egui::Rect, y: f32) {
    p.line_segment(
        [egui::pos2(rect.min.x + 8.0, y), egui::pos2(rect.max.x - 8.0, y)],
        egui::Stroke::new(1.0_f32, BORDER_COLOR));
}

impl App {
    pub fn open_toolmenu(&mut self, menu: ToolMenu, anchor: egui::Pos2) {
        self.ctx_menu = None;
        self.tool_scroll = 0.0;
        self.tool_query.clear();
        match &menu {
            ToolMenu::Settings | ToolMenu::Engine => {
                self.tool_pending = true;
                let _ = self.cmd_tx.send(Cmd::Tool(ToolCmd::EngineInfo));
                let _ = self.cmd_tx.send(Cmd::Tool(ToolCmd::AutostartInfo));
            }
            ToolMenu::Autostart => {
                self.tool_pending = true;
                let _ = self.cmd_tx.send(Cmd::Tool(ToolCmd::AutostartInfo));
            }
            ToolMenu::Marketplace => {
                if self.marketplace.is_none() {
                    self.request_marketplace();
                }
            }
            ToolMenu::Providers => {
                self.tool_pending = true;
                let _ = self.cmd_tx.send(Cmd::Tool(ToolCmd::Providers));
            }
            ToolMenu::Provider(_, url) => {
                self.tool_pending = true;
                self.provider_items = None;
                self.provider_error = None;
                let _ = self.cmd_tx.send(
                    Cmd::Tool(ToolCmd::ProviderExts(url.clone())));
            }
            _ => {}
        }
        self.tool_anchor = anchor;
        self.toolmenu = Some(menu);
    }

    pub fn close_toolmenu(&mut self) {
        self.toolmenu = None;
    }

    /// Restart-server refresh (btn-reload in the web shell): POST
    /// /api/restart, drop every cached card value, reconnect.
    pub fn restart_host(&mut self) {
        if !self.connected {
            self.refresh_all();
            self.toast("host offline: retrying connection\u{2026}".into());
            return;
        }
        self.restarting = true;
        for entry in self.values.values_mut() {
            entry.fetched = Instant::now() - Duration::from_secs(3600);
            entry.inflight = false;
        }
        self.toast("restarting host\u{2026}".into());
        let _ = self.cmd_tx.send(Cmd::Tool(ToolCmd::Restart));
    }

    pub fn handle_tool_msg(&mut self, msg: ToolMsg) {
        self.tool_pending = false;
        if let Some((name, bytes)) = msg.download {
            let dir = downloads_dir();
            let path = dir.join(&name);
            match std::fs::create_dir_all(&dir)
                .and_then(|()| std::fs::write(&path, &bytes)) {
                Ok(()) => self.toast(format!(
                    "packaged {} ({} KB) to {}", name,
                    bytes.len() / 1024, path.display())),
                Err(e) => self.toast(format!("package save failed: {e}")),
            }
            return;
        }
        match (msg.kind, msg.result) {
            ("restart", Ok(_)) => {
                self.restarting = false;
                self.connected = false;
                self.last_snapshot = Instant::now() - Duration::from_secs(60);
                self.toast("host restarting, reconnecting\u{2026}".into());
            }
            ("restart", Err(e)) => {
                self.restarting = false;
                self.toast(format!("restart failed: {e}"));
                self.refresh_all();
            }
            ("engine", Ok(v)) => {
                let restart = v.get("restart_required")
                    .and_then(|r| r.as_bool()).unwrap_or(false);
                self.engine_info = Some(v);
                if restart {
                    self.toast("engine saved: restart CoreFrame to apply"
                        .into());
                }
            }
            ("autostart", Ok(v)) => self.autostart_info = Some(v),
            ("window", Ok(v)) => {
                let applied = v.get("applied").and_then(|a| a.as_bool())
                    .unwrap_or(true);
                if !applied {
                    self.toast("window mode saved: restart to apply".into());
                }
            }
            ("providers", Ok(v)) => {
                self.providers = Some(parse_providers(&v));
            }
            ("provider-exts", Ok(v)) => {
                self.provider_items =
                    Some(crate::host::parse_marketplace(&v));
            }
            ("provider-exts", Err(e)) => self.provider_error = Some(e),
            ("provider-install", Ok(_)) => {
                self.toast("installing via provider\u{2026}".into());
                self.last_snapshot = Instant::now() - Duration::from_secs(60);
            }
            ("install-file", Ok(v)) => {
                let name = v.get("name").and_then(|n| n.as_str())
                    .unwrap_or("extension");
                self.toast(format!("installing {name}\u{2026}"));
                self.last_snapshot = Instant::now() - Duration::from_secs(60);
                self.close_toolmenu();
            }
            ("ext", Ok(_)) => {
                self.toast("extension updated".into());
                self.last_snapshot = Instant::now() - Duration::from_secs(60);
            }
            ("package", Ok(_)) => {}
            (_, Err(e)) => self.toast(format!("{}: {e}", msg.kind)),
            _ => {}
        }
    }

    /// The open toolmenu, painted over the dashboard.
    pub fn toolmenu_window(&mut self, ctx: &egui::Context) {
        let Some(menu) = self.toolmenu.clone() else { return };
        match menu {
            ToolMenu::Settings | ToolMenu::Window | ToolMenu::Engine
            | ToolMenu::Autostart | ToolMenu::Install => {
                self.toolmenu_dropdown(ctx, &menu)
            }
            _ => self.toolmenu_panel(ctx, &menu),
        }
        self.confirm_ext_window(ctx);
        self.label_editor_window(ctx);
    }

    fn dropdown_rows(&self, menu: &ToolMenu)
                     -> Vec<(String, String, Option<String>, bool, bool, String)> {
        // (icon, label, badge, checked, danger, action)
        let row = |icon: &str, label: &str, action: &str| {
            (icon.to_string(), label.to_string(), None, false, false,
             action.to_string())
        };
        match menu {
            ToolMenu::Settings => {
                let mode = self.autostart_info.as_ref()
                    .and_then(|v| v.get("mode"))
                    .and_then(|m| m.as_str()).unwrap_or("off");
                let badge = match mode {
                    "on" => "ON",
                    "minimized" => "MIN",
                    _ => "OFF",
                };
                vec![
                    row("image", "Scene settings", "scenes"),
                    row("package", "Extensions", "extensions"),
                    row("", "", ""),
                    row("square", "Window settings", "window"),
                    row("cpu", "Engine", "engine"),
                    row("", "", ""),
                    ("clock".into(), "Start on boot".into(),
                     Some(badge.to_string()), false, false,
                     "autostart".into()),
                    row("", "", ""),
                    row("refresh-cw", "Restart server", "restart"),
                ]
            }
            ToolMenu::Window => {
                let mut rows = vec![row("arrow-left", "Back", "back"),
                                    row("", "", "")];
                for (mode, label) in [("windowed", "Windowed"),
                                      ("frameless", "Frameless"),
                                      ("fullscreen", "Fullscreen")] {
                    rows.push(("monitor".into(), label.into(), None,
                               self.window_mode == mode, false,
                               format!("window:{mode}")));
                }
                rows
            }
            ToolMenu::Engine => {
                let info = self.engine_info.clone().unwrap_or(Value::Null);
                let cur = info.get("mode").or_else(|| info.get("engine"))
                    .and_then(|m| m.as_str()).unwrap_or("native")
                    .to_string();
                let servo = info.get("servo").cloned().unwrap_or(Value::Null);
                let servo_ok = servo.get("viewer")
                    .map(|v| !v.is_null()).unwrap_or(false)
                    || servo.get("available").and_then(|a| a.as_bool())
                        .unwrap_or(false);
                let native_ok = info.get("native")
                    .and_then(|n| n.get("available"))
                    .and_then(|a| a.as_bool()).unwrap_or(true);
                let mut rows = vec![row("arrow-left", "Back", "back"),
                                    row("", "", "")];
                rows.push(("monitor".into(), "WebView2".into(), None,
                           cur == "webview2", false,
                           "engine:webview2".into()));
                if servo_ok {
                    rows.push(("cpu".into(), "Servo".into(), None,
                               cur == "servo", false, "engine:servo".into()));
                }
                rows.push(("zap".into(),
                           if native_ok {
                               "Native shell (cf-native)".into()
                           } else {
                               "Native shell (cf-native) \u{2014} not installed"
                                   .into()
                           },
                           None, cur == "native", false,
                           "engine:native".into()));
                rows
            }
            ToolMenu::Autostart => {
                let mode = self.autostart_info.as_ref()
                    .and_then(|v| v.get("mode"))
                    .and_then(|m| m.as_str()).unwrap_or("off").to_string();
                let mut rows = vec![row("arrow-left", "Back", "back"),
                                    row("", "", "")];
                for (m, icon, label) in
                    [("off", "square", "Off"), ("on", "monitor", "On"),
                     ("minimized", "minimize-2", "Minimized (background)")] {
                    rows.push((icon.into(), label.into(), None,
                               mode == m, false, format!("autostart:{m}")));
                }
                rows
            }
            ToolMenu::Install => vec![
                row("file", "From file (.zip)", "install-file"),
                row("shopping-bag", "Marketplace", "marketplace"),
                row("globe", "External Providers", "providers"),
            ],
            _ => Vec::new(),
        }
    }

    fn toolmenu_dropdown(&mut self, ctx: &egui::Context, menu: &ToolMenu) {
        let rows = self.dropdown_rows(menu);
        let width = 260.0f32;
        let footer_h = if *menu == ToolMenu::Settings { 26.0 } else { 0.0 };
        let height: f32 = rows.iter()
            .map(|r| if r.5.is_empty() { 9.0 } else { 32.0 }).sum::<f32>()
            + 8.0 + footer_h;
        let screen = ctx.screen_rect();
        let origin = egui::pos2(
            (self.tool_anchor.x - width)
                .clamp(screen.min.x + 4.0, screen.max.x - width - 4.0),
            (self.tool_anchor.y + 4.0)
                .clamp(screen.min.y + 44.0, screen.max.y - height - 4.0));
        let rect = egui::Rect::from_min_size(origin, egui::vec2(width, height));

        let pressed_outside = ctx.input(|i| {
            i.pointer.any_pressed()
                && i.pointer.interact_pos()
                    .map(|p| !rect.contains(p)).unwrap_or(false)
        });
        if pressed_outside
            || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.close_toolmenu();
            return;
        }

        let mut chosen: Option<String> = None;
        egui::Area::new(egui::Id::new("toolmenu-dropdown"))
            .order(egui::Order::Foreground)
            .fixed_pos(origin)
            .show(ctx, |ui| {
                let p = ui.painter().clone();
                for i in 1..=3 {
                    p.rect_filled(rect.expand(i as f32 * 3.0), 4.0,
                                  alpha(egui::Color32::BLACK, 60));
                }
                p.rect_filled(rect, 4.0, BG_TERTIARY);
                p.rect_stroke(rect, 4.0,
                              egui::Stroke::new(1.0_f32, BORDER_COLOR),
                              egui::StrokeKind::Inside);
                let mut y = rect.min.y + 4.0;
                for (icon, label, badge, checked, danger, action) in &rows {
                    if action.is_empty() {
                        separator(&p, rect, y + 4.0);
                        y += 9.0;
                    } else {
                        let row = egui::Rect::from_min_size(
                            egui::pos2(rect.min.x, y),
                            egui::vec2(width, 32.0));
                        if menu_row(ui, row, icon, label, badge.as_deref(),
                                    *checked, *danger,
                                    &format!("tool-{action}")) {
                            chosen = Some(action.clone());
                        }
                        y += 32.0;
                    }
                }
                if footer_h > 0.0 {
                    let version = if self.host_version.is_empty() {
                        "host offline".to_string()
                    } else {
                        format!("CoreFrame v{} \u{00b7} scene {}",
                                self.host_version,
                                self.active().map(|s| s.name.clone())
                                    .unwrap_or_default())
                    };
                    p.text(egui::pos2(rect.min.x + 14.0, y + 5.0),
                           egui::Align2::LEFT_TOP, version,
                           mono(10.0), TEXT_SECONDARY);
                }
                ui.allocate_rect(rect, egui::Sense::hover());
            });

        let Some(action) = chosen else { return };
        self.toolmenu_action(ctx, &action);
    }

    fn toolmenu_action(&mut self, ctx: &egui::Context, action: &str) {
        let anchor = self.tool_anchor;
        match action {
            "back" => self.open_toolmenu(ToolMenu::Settings, anchor),
            "scenes" => self.open_toolmenu(ToolMenu::Scenes, anchor),
            "extensions" => self.open_toolmenu(ToolMenu::Extensions, anchor),
            "window" => self.open_toolmenu(ToolMenu::Window, anchor),
            "engine" => self.open_toolmenu(ToolMenu::Engine, anchor),
            "autostart" => self.open_toolmenu(ToolMenu::Autostart, anchor),
            "install-file" => {
                self.open_toolmenu(ToolMenu::InstallFile, anchor)
            }
            "marketplace" => {
                self.open_toolmenu(ToolMenu::Marketplace, anchor)
            }
            "providers" => self.open_toolmenu(ToolMenu::Providers, anchor),
            "restart" => {
                self.close_toolmenu();
                self.restart_host();
            }
            a if a.starts_with("window:") => {
                let mode = a["window:".len()..].to_string();
                self.window_mode = mode.clone();
                ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(
                    mode == "fullscreen"));
                ctx.send_viewport_cmd(egui::ViewportCommand::Decorations(
                    mode != "frameless"));
                let _ = self.cmd_tx.send(Cmd::Tool(
                    ToolCmd::WindowMode(mode)));
                self.close_toolmenu();
            }
            a if a.starts_with("engine:") => {
                let engine = a["engine:".len()..].to_string();
                self.tool_pending = true;
                let _ = self.cmd_tx.send(Cmd::Tool(
                    ToolCmd::SetEngine(engine)));
            }
            a if a.starts_with("autostart:") => {
                let mode = a["autostart:".len()..].to_string();
                self.tool_pending = true;
                let _ = self.cmd_tx.send(Cmd::Tool(
                    ToolCmd::SetAutostart(mode)));
            }
            _ => {}
        }
    }

    /// Modal list panels (scenes / extensions / marketplace / ...),
    /// all with search where the web shell has it and real scroll.
    fn toolmenu_panel(&mut self, ctx: &egui::Context, menu: &ToolMenu) {
        let screen = ctx.screen_rect();
        let (title, size) = match menu {
            ToolMenu::Scenes => ("Scene Settings", egui::vec2(680.0, 520.0)),
            ToolMenu::Extensions => ("Extensions", egui::vec2(780.0, 580.0)),
            ToolMenu::InstallFile => {
                ("Install Extension", egui::vec2(560.0, 300.0))
            }
            ToolMenu::Marketplace => ("Marketplace", egui::vec2(880.0, 620.0)),
            ToolMenu::Providers => {
                ("External Providers", egui::vec2(640.0, 520.0))
            }
            ToolMenu::Provider(name, _) => {
                (name.as_str(), egui::vec2(880.0, 620.0))
            }
            ToolMenu::Package => {
                ("Package extension", egui::vec2(680.0, 560.0))
            }
            _ => ("", egui::vec2(560.0, 420.0)),
        };
        let title = title.to_string();
        let size = egui::vec2(size.x.min(screen.width() - 32.0),
                              size.y.min(screen.height() - 32.0));
        let rect = egui::Rect::from_center_size(screen.center(), size);

        // Dim overlay; a press outside the panel closes it (pkg-overlay).
        let pressed_outside = ctx.input(|i| {
            i.pointer.any_pressed()
                && i.pointer.interact_pos()
                    .map(|p| !rect.contains(p)).unwrap_or(false)
        });
        if pressed_outside
            || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.close_toolmenu();
            return;
        }

        let mut close = false;
        egui::Area::new(egui::Id::new("toolmenu-panel"))
            .order(egui::Order::Foreground)
            .fixed_pos(screen.min)
            .show(ctx, |ui| {
                let p = ui.painter().clone();
                p.rect_filled(screen, 0.0, alpha(egui::Color32::BLACK, 140));
                for i in 1..=3 {
                    p.rect_filled(rect.expand(i as f32 * 3.0), 4.0,
                                  alpha(egui::Color32::BLACK, 60));
                }
                p.rect_filled(rect, 4.0, BG_SECONDARY);
                p.rect_stroke(rect, 4.0,
                              egui::Stroke::new(1.0_f32, alpha(ACCENT_CYAN, 90)),
                              egui::StrokeKind::Inside);
                draw_spaced(&p, rect.min + egui::vec2(16.0, 14.0),
                            &title.to_uppercase(), mono(12.0),
                            TEXT_PRIMARY, 1.5);
                let close_btn = egui::Rect::from_min_size(
                    egui::pos2(rect.max.x - 44.0, rect.min.y + 8.0),
                    egui::vec2(28.0, 28.0));
                if icon_button(ui, close_btn, Icon::X, "tool-close",
                               false, IconStyle::Card).clicked() {
                    close = true;
                }
                let body = egui::Rect::from_min_max(
                    rect.min + egui::vec2(16.0, 48.0),
                    rect.max - egui::vec2(16.0, 16.0));
                match menu {
                    ToolMenu::Scenes => self.panel_scenes(ui, body),
                    ToolMenu::Extensions => self.panel_extensions(ui, body),
                    ToolMenu::InstallFile => {
                        self.panel_install_file(ui, body)
                    }
                    ToolMenu::Marketplace => {
                        self.panel_marketplace(ui, body, None)
                    }
                    ToolMenu::Providers => self.panel_providers(ui, body),
                    ToolMenu::Provider(_, url) => {
                        let url = url.clone();
                        self.panel_marketplace(ui, body, Some(url))
                    }
                    ToolMenu::Package => self.panel_package(ui, body),
                    _ => {}
                }
                ui.allocate_rect(screen, egui::Sense::hover());
            });
        if close {
            self.close_toolmenu();
        }
    }

    fn search_box(&mut self, ui: &mut egui::Ui, body: egui::Rect,
                  hint: &str, id: &str) -> egui::Rect {
        let search = egui::Rect::from_min_size(
            body.min, egui::vec2(body.width(), 28.0));
        let mut q = std::mem::take(&mut self.tool_query);
        let before = q.clone();
        text_input(ui, search, &mut q, hint, false, id);
        if q != before {
            self.tool_scroll = 0.0;
        }
        self.tool_query = q;
        egui::Rect::from_min_max(
            egui::pos2(body.min.x, body.min.y + 38.0), body.max)
    }

    fn panel_scenes(&mut self, ui: &mut egui::Ui, body: egui::Rect) {
        let scenes = self.scenes.clone();
        let row_h = 44.0;
        let list = egui::Rect::from_min_max(
            body.min, egui::pos2(body.max.x, body.max.y - 44.0));
        let offset = scroll_offset(ui, list, scenes.len() as f32 * row_h,
                                   &mut self.tool_scroll, "scenes");
        let clip = ui.painter().with_clip_rect(list);
        let mut act: Option<(String, String)> = None;
        for (i, sc) in scenes.iter().enumerate() {
            let y = list.min.y + i as f32 * row_h - offset;
            let row = egui::Rect::from_min_size(
                egui::pos2(list.min.x, y),
                egui::vec2(list.width() - 10.0, row_h - 6.0));
            if row.max.y < list.min.y || row.min.y > list.max.y {
                continue;
            }
            paint_card(&clip, row, false);
            feather::draw(&clip, &scene_icon_name(&sc.label),
                          egui::pos2(row.min.x + 22.0, row.center().y),
                          18.0, ACCENT_CYAN);
            clip.text(egui::pos2(row.min.x + 44.0, row.min.y + 6.0),
                      egui::Align2::LEFT_TOP,
                      format!("{}{}", sc.name,
                              if sc.id == self.active_scene {
                                  "  (active)"
                              } else { "" }),
                      sans(12.5), TEXT_PRIMARY);
            clip.text(egui::pos2(row.min.x + 44.0, row.min.y + 22.0),
                      egui::Align2::LEFT_TOP,
                      format!("{} \u{00b7} {}x{} \u{00b7} {} widgets",
                              sc.id, sc.cols, sc.rows, sc.widgets.len()),
                      mono(10.0), TEXT_SECONDARY);
            let mut bx = row.max.x;
            let buttons: Vec<(&str, &str)> = {
                let mut b = vec![("Size", "size"), ("Icon", "icon"),
                                 ("Label", "label"), ("Open", "open")];
                if sc.id != "default" && scenes.len() > 1 {
                    b.insert(0, ("Del", "delete"));
                }
                b
            };
            for (label, action) in buttons {
                let w = 58.0;
                bx -= w + 6.0;
                let btn = egui::Rect::from_min_size(
                    egui::pos2(bx, row.center().y - 13.0),
                    egui::vec2(w, 26.0));
                if list.contains(btn.min) && list.contains(btn.max)
                    && widget_button(ui, btn, label,
                                 &format!("scene-{action}-{}", sc.id)) {
                    act = Some((action.to_string(), sc.id.clone()));
                }
            }
        }
        let new_btn = egui::Rect::from_min_size(
            egui::pos2(body.min.x, body.max.y - 36.0),
            egui::vec2(140.0, 28.0));
        if widget_button(ui, new_btn, "+ New scene", "scenes-new") {
            self.add_scene();
            self.close_toolmenu();
        }
        if let Some((action, id)) = act {
            match action.as_str() {
                "open" => {
                    self.switch_scene(&id);
                    self.close_toolmenu();
                }
                "label" => {
                    let name = self.scenes.iter().find(|s| s.id == id)
                        .map(|s| s.name.clone()).unwrap_or_default();
                    self.label_editor = Some((id, name));
                }
                "icon" => {
                    self.icon_picker = Some(id);
                    self.picker_query.clear();
                    self.picker_scroll = 0.0;
                }
                "size" => {
                    let (cols, rows) = self.scenes.iter()
                        .find(|s| s.id == id)
                        .map(|s| (s.cols, s.rows)).unwrap_or((12, 6));
                    self.size_editor = Some((id, cols, rows));
                }
                "delete" => self.confirm_delete_scene = Some(id),
                _ => {}
            }
        }
    }

    fn panel_extensions(&mut self, ui: &mut egui::Ui, body: egui::Rect) {
        let list_area = self.search_box(ui, body, "Search extensions...",
                                        "ext-search");
        let query = self.tool_query.to_lowercase();
        let exts: Vec<_> = self.extensions.iter()
            .filter(|e| query.is_empty()
                || e.name.to_lowercase().contains(&query)
                || e.id.to_lowercase().contains(&query))
            .cloned().collect();
        let p = ui.painter().clone();
        let off_count = self.extensions.iter().filter(|e| e.disabled).count();
        let err_count = self.extensions.iter()
            .filter(|e| e.load_error.is_some()).count();
        p.text(egui::pos2(list_area.min.x, list_area.min.y),
               egui::Align2::LEFT_TOP,
               format!("{} installed \u{00b7} {} active{}{}",
                       self.extensions.len(),
                       self.extensions.len() - off_count,
                       if off_count > 0 {
                           format!(" \u{00b7} {off_count} disabled")
                       } else { String::new() },
                       if err_count > 0 {
                           format!(" \u{00b7} {err_count} with errors")
                       } else { String::new() }),
               mono(10.5), TEXT_SECONDARY);
        let list = egui::Rect::from_min_max(
            egui::pos2(list_area.min.x, list_area.min.y + 22.0),
            list_area.max);
        let row_h = 52.0;
        let offset = scroll_offset(ui, list, exts.len() as f32 * row_h,
                                   &mut self.tool_scroll, "extensions");
        let clip = ui.painter().with_clip_rect(list);
        let mut act: Option<(String, String)> = None;
        if exts.is_empty() {
            clip.text(list.center(), egui::Align2::CENTER_CENTER,
                      "No extensions found.", sans(12.0), TEXT_SECONDARY);
        }
        for (i, e) in exts.iter().enumerate() {
            let y = list.min.y + i as f32 * row_h - offset;
            let row = egui::Rect::from_min_size(
                egui::pos2(list.min.x, y),
                egui::vec2(list.width() - 10.0, row_h - 6.0));
            if row.max.y < list.min.y || row.min.y > list.max.y {
                continue;
            }
            paint_card(&clip, row, false);
            feather::draw(&clip, &ext_icon_name(e),
                          egui::pos2(row.min.x + 22.0, row.center().y),
                          18.0,
                          if e.disabled { TEXT_SECONDARY } else { ACCENT_CYAN });
            clip.text(egui::pos2(row.min.x + 44.0, row.min.y + 5.0),
                      egui::Align2::LEFT_TOP, &e.name,
                      sans(12.5), TEXT_PRIMARY);
            let meta = if let Some(err) = &e.load_error {
                err.clone()
            } else {
                format!("v{}{}{}{}", e.version,
                        if e.author.is_empty() {
                            String::new()
                        } else {
                            format!(" \u{00b7} {}", e.author)
                        },
                        if e.permission_name.is_empty() {
                            String::new()
                        } else {
                            format!(" \u{00b7} {}", e.permission_name)
                        },
                        if e.disabled { " \u{00b7} disabled" } else { "" })
            };
            clip.text(egui::pos2(row.min.x + 44.0, row.min.y + 23.0),
                      egui::Align2::LEFT_TOP,
                      truncate(&meta, 64), mono(10.0),
                      if e.load_error.is_some() {
                          ACCENT_RED
                      } else {
                          TEXT_SECONDARY
                      });
            let mut bx = row.max.x;
            let mut buttons: Vec<(&str, &str)> =
                vec![("Delete", "delete"),
                     (if e.disabled { "Enable" } else { "Disable" },
                      if e.disabled { "enable" } else { "disable" })];
            if e.consent_granted {
                buttons.push(("Revoke", "revoke"));
            }
            for (label, action) in buttons {
                let w = 72.0;
                bx -= w + 6.0;
                let btn = egui::Rect::from_min_size(
                    egui::pos2(bx, row.center().y - 13.0),
                    egui::vec2(w, 26.0));
                if list.contains(btn.min) && list.contains(btn.max)
                    && widget_button(ui, btn, label,
                                 &format!("ext-{action}-{}", e.id)) {
                    act = Some((action.to_string(), e.id.clone()));
                }
            }
        }
        if let Some((action, id)) = act {
            match action.as_str() {
                "enable" => {
                    let _ = self.cmd_tx.send(Cmd::Tool(ToolCmd::ExtEnable(id)));
                }
                "disable" => {
                    let _ = self.cmd_tx.send(
                        Cmd::Tool(ToolCmd::ExtDisable(id)));
                }
                "delete" | "revoke" => {
                    self.confirm_ext = Some((action, id));
                }
                _ => {}
            }
        }
    }

    fn panel_install_file(&mut self, ui: &mut egui::Ui, body: egui::Rect) {
        let p = ui.painter().clone();
        p.text(body.min, egui::Align2::LEFT_TOP,
               "Path to an extension .zip on this machine:",
               sans(12.0), TEXT_SECONDARY);
        let input = egui::Rect::from_min_size(
            egui::pos2(body.min.x, body.min.y + 26.0),
            egui::vec2(body.width(), 30.0));
        let mut path = std::mem::take(&mut self.tool_input);
        text_input(ui, input, &mut path,
                   "C:\\path\\to\\extension.zip", false, "install-path");
        self.tool_input = path;
        p.text(egui::pos2(body.min.x, body.min.y + 68.0),
               egui::Align2::LEFT_TOP,
               "The host validates the archive, then installs it as an\nisolated process. It may ask for permissions on first load.",
               sans(11.5), TEXT_SECONDARY);
        let go = egui::Rect::from_min_size(
            egui::pos2(body.max.x - 120.0, body.max.y - 36.0),
            egui::vec2(120.0, 30.0));
        if widget_button(ui, go, "Install", "install-file-go") {
            let path = self.tool_input.trim().trim_matches('"').to_string();
            if path.is_empty() {
                self.toast("paste the .zip path first".into());
            } else {
                self.tool_pending = true;
                self.toast("installing from file\u{2026}".into());
                let _ = self.cmd_tx.send(
                    Cmd::Tool(ToolCmd::InstallFile(path)));
            }
        }
    }

    /// Marketplace list (official registry or one external provider).
    fn panel_marketplace(&mut self, ui: &mut egui::Ui, body: egui::Rect,
                         provider_url: Option<String>) {
        let list_area = self.search_box(ui, body, "Search marketplace...",
                                        "mkt-search");
        let p = ui.painter().clone();
        if provider_url.is_none() {
            let refresh = egui::Rect::from_min_size(
                egui::pos2(list_area.max.x - 100.0, list_area.min.y),
                egui::vec2(100.0, 26.0));
            if widget_button(ui, refresh, "Refresh", "mkt-refresh") {
                self.marketplace = None;
                self.request_marketplace();
            }
        }
        let items: Option<Vec<MarketItem>> = if provider_url.is_some() {
            self.provider_items.clone()
        } else {
            self.marketplace.clone()
        };
        let loading = if provider_url.is_some() {
            self.provider_items.is_none() && self.provider_error.is_none()
        } else {
            self.marketplace_loading
        };
        if loading {
            p.text(list_area.center(), egui::Align2::CENTER_CENTER,
                   "loading registry\u{2026}", sans(13.0), TEXT_SECONDARY);
            return;
        }
        let error = if provider_url.is_some() {
            self.provider_error.clone()
        } else {
            self.marketplace_error.clone()
        };
        if let Some(err) = error {
            for (i, line) in wrap_text(&err, 80).iter().take(4).enumerate() {
                p.text(egui::pos2(list_area.min.x,
                                  list_area.min.y + 36.0 + i as f32 * 16.0),
                       egui::Align2::LEFT_TOP, line,
                       sans(12.0), ACCENT_YELLOW);
            }
            return;
        }
        let Some(items) = items else {
            p.text(egui::pos2(list_area.min.x, list_area.min.y + 36.0),
                   egui::Align2::LEFT_TOP,
                   "Press Refresh to load the registry.",
                   sans(12.0), TEXT_SECONDARY);
            return;
        };
        let query = self.tool_query.to_lowercase();
        let items: Vec<MarketItem> = items.into_iter()
            .filter(|it| query.is_empty()
                || it.name.to_lowercase().contains(&query)
                || it.id.to_lowercase().contains(&query)
                || it.description.to_lowercase().contains(&query))
            .collect();
        let list = egui::Rect::from_min_max(
            egui::pos2(list_area.min.x, list_area.min.y + 36.0),
            list_area.max);
        let cols = 3usize;
        let cw = (list.width() - 10.0 - (cols - 1) as f32 * 12.0)
            / cols as f32;
        let row_h = 132.0;
        let rows = items.len().div_ceil(cols);
        let offset = scroll_offset(ui, list, rows as f32 * row_h,
                                   &mut self.tool_scroll, "marketplace");
        let clip = ui.painter().with_clip_rect(list);
        let mut install: Option<MarketItem> = None;
        if items.is_empty() {
            clip.text(list.center(), egui::Align2::CENTER_CENTER,
                      "No matches.", sans(12.0), TEXT_SECONDARY);
        }
        for (i, item) in items.iter().enumerate() {
            let rect = egui::Rect::from_min_size(
                egui::pos2(list.min.x + (i % cols) as f32 * (cw + 12.0),
                           list.min.y + (i / cols) as f32 * row_h - offset),
                egui::vec2(cw, row_h - 12.0));
            if rect.max.y < list.min.y || rect.min.y > list.max.y {
                continue;
            }
            let hovered = self.hover(ui, rect, &format!("mkt-{}", item.id));
            paint_card(&clip, rect, hovered);
            clip.text(rect.min + egui::vec2(12.0, 10.0),
                      egui::Align2::LEFT_TOP, truncate(&item.name, 30),
                      sans(13.0), TEXT_PRIMARY);
            let mut y = rect.min.y + 32.0;
            for line in wrap_text(&item.description, 40).iter().take(3) {
                clip.text(egui::pos2(rect.min.x + 12.0, y),
                          egui::Align2::LEFT_TOP, line,
                          sans(11.0), TEXT_SECONDARY);
                y += 15.0;
            }
            clip.text(rect.min + egui::vec2(12.0, rect.height() - 30.0),
                      egui::Align2::LEFT_TOP,
                      truncate(&format!("v{} \u{00b7} {} \u{00b7} {}",
                                         item.version, item.author,
                                         item.category), 24),
                      mono(10.5), ACCENT_CYAN);
            let btn = egui::Rect::from_min_size(
                egui::pos2(rect.max.x - 108.0, rect.max.y - 38.0),
                egui::vec2(96.0, 26.0));
            if let Some(ext) = self.ext(&item.id) {
                clip.text(btn.center(), egui::Align2::CENTER_CENTER,
                          format!("installed v{}", ext.version),
                          mono(10.0), ACCENT_GREEN);
            } else if !item.platform_compatible {
                clip.text(btn.center(), egui::Align2::CENTER_CENTER,
                          "other platform", mono(10.0), TEXT_SECONDARY);
            } else if list.contains(btn.min) && list.contains(btn.max)
                && widget_button(ui, btn, "Install",
                                    &format!("mkt-install-{}", item.id)) {
                install = Some(item.clone());
            }
        }
        if let Some(item) = install {
            match provider_url {
                Some(url) => self.confirm_provider_install =
                    Some((url, item)),
                None => self.confirm_install = Some(item),
            }
        }
    }

    fn panel_providers(&mut self, ui: &mut egui::Ui, body: egui::Rect) {
        let p = ui.painter().clone();
        for (i, line) in wrap_text(
            "External providers are not supervised or verified by \
             CoreFrame. Install only from providers you trust.", 78)
            .iter().enumerate() {
            p.text(egui::pos2(body.min.x, body.min.y + i as f32 * 15.0),
                   egui::Align2::LEFT_TOP, line,
                   sans(11.5), ACCENT_YELLOW);
        }
        let input = egui::Rect::from_min_size(
            egui::pos2(body.min.x, body.min.y + 40.0),
            egui::vec2(body.width() - 92.0, 30.0));
        let mut url = std::mem::take(&mut self.tool_input);
        text_input(ui, input, &mut url, "https://example.com/registry.json",
                   false, "provider-url");
        self.tool_input = url;
        let add = egui::Rect::from_min_size(
            egui::pos2(body.max.x - 84.0, body.min.y + 40.0),
            egui::vec2(84.0, 30.0));
        if widget_button(ui, add, "Add", "provider-add") {
            let mut url = self.tool_input.trim().to_string();
            if !url.is_empty() {
                if !url.starts_with("http://")
                    && !url.starts_with("https://") {
                    url = format!("https://{url}");
                }
                self.tool_input.clear();
                self.tool_pending = true;
                let _ = self.cmd_tx.send(Cmd::Tool(ToolCmd::ProviderAdd(url)));
            }
        }
        let list = egui::Rect::from_min_max(
            egui::pos2(body.min.x, body.min.y + 84.0), body.max);
        let providers = self.providers.clone().unwrap_or_default();
        if self.providers.is_none() {
            p.text(list.center(), egui::Align2::CENTER_CENTER,
                   "loading providers\u{2026}", sans(12.0), TEXT_SECONDARY);
            return;
        }
        if providers.is_empty() {
            p.text(list.center(), egui::Align2::CENTER_CENTER,
                   "No external providers configured.",
                   sans(12.0), TEXT_SECONDARY);
            return;
        }
        let row_h = 52.0;
        let offset = scroll_offset(ui, list, providers.len() as f32 * row_h,
                                   &mut self.tool_scroll, "providers");
        let clip = ui.painter().with_clip_rect(list);
        let mut act: Option<(String, usize)> = None;
        for (i, (name, url)) in providers.iter().enumerate() {
            let y = list.min.y + i as f32 * row_h - offset;
            let row = egui::Rect::from_min_size(
                egui::pos2(list.min.x, y),
                egui::vec2(list.width() - 10.0, row_h - 6.0));
            if row.max.y < list.min.y || row.min.y > list.max.y {
                continue;
            }
            paint_card(&clip, row, false);
            feather::draw(&clip, "globe",
                          egui::pos2(row.min.x + 22.0, row.center().y),
                          18.0, ACCENT_CYAN);
            clip.text(egui::pos2(row.min.x + 44.0, row.min.y + 5.0),
                      egui::Align2::LEFT_TOP, name,
                      sans(12.5), TEXT_PRIMARY);
            clip.text(egui::pos2(row.min.x + 44.0, row.min.y + 23.0),
                      egui::Align2::LEFT_TOP, truncate(url, 62),
                      mono(10.0), TEXT_SECONDARY);
            let open = egui::Rect::from_min_size(
                egui::pos2(row.max.x - 196.0, row.center().y - 13.0),
                egui::vec2(88.0, 26.0));
            if list.contains(open.min) && list.contains(open.max)
                && widget_button(ui, open, "Open", &format!("provider-open-{i}")) {
                act = Some(("open".into(), i));
            }
            let remove = egui::Rect::from_min_size(
                egui::pos2(row.max.x - 100.0, row.center().y - 13.0),
                egui::vec2(92.0, 26.0));
            if list.contains(remove.min) && list.contains(remove.max)
                && widget_button(ui, remove, "Remove",
                             &format!("provider-remove-{i}")) {
                act = Some(("remove".into(), i));
            }
        }
        if let Some((action, i)) = act {
            if action == "remove" {
                self.tool_pending = true;
                let _ = self.cmd_tx.send(
                    Cmd::Tool(ToolCmd::ProviderRemove(i)));
            } else if let Some((name, url)) = providers.get(i) {
                let anchor = self.tool_anchor;
                self.open_toolmenu(
                    ToolMenu::Provider(name.clone(), url.clone()), anchor);
            }
        }
    }

    fn panel_package(&mut self, ui: &mut egui::Ui, body: egui::Rect) {
        let p = ui.painter().clone();
        p.text(body.min, egui::Align2::LEFT_TOP,
               "Author stamped into the zip (blank = manifest author):",
               sans(11.5), TEXT_SECONDARY);
        let input = egui::Rect::from_min_size(
            egui::pos2(body.min.x, body.min.y + 22.0),
            egui::vec2(body.width(), 30.0));
        let mut author = std::mem::take(&mut self.tool_input);
        text_input(ui, input, &mut author, "RoftCore", false,
                   "package-author");
        self.tool_input = author;
        let list = egui::Rect::from_min_max(
            egui::pos2(body.min.x, body.min.y + 64.0), body.max);
        let exts = self.extensions.clone();
        if exts.is_empty() {
            p.text(list.center(), egui::Align2::CENTER_CENTER,
                   "No extensions installed.", sans(12.0), TEXT_SECONDARY);
            return;
        }
        let row_h = 48.0;
        let offset = scroll_offset(ui, list, exts.len() as f32 * row_h,
                                   &mut self.tool_scroll, "package");
        let clip = ui.painter().with_clip_rect(list);
        let mut pack: Option<String> = None;
        for (i, e) in exts.iter().enumerate() {
            let y = list.min.y + i as f32 * row_h - offset;
            let row = egui::Rect::from_min_size(
                egui::pos2(list.min.x, y),
                egui::vec2(list.width() - 10.0, row_h - 6.0));
            if row.max.y < list.min.y || row.min.y > list.max.y {
                continue;
            }
            paint_card(&clip, row, false);
            feather::draw(&clip, &ext_icon_name(e),
                          egui::pos2(row.min.x + 22.0, row.center().y),
                          18.0, ACCENT_CYAN);
            clip.text(egui::pos2(row.min.x + 44.0, row.min.y + 4.0),
                      egui::Align2::LEFT_TOP,
                      format!("{}  v{}", e.name, e.version),
                      sans(12.5), TEXT_PRIMARY);
            clip.text(egui::pos2(row.min.x + 44.0, row.min.y + 21.0),
                      egui::Align2::LEFT_TOP,
                      format!("{}{}", e.id,
                              if e.author.is_empty() {
                                  String::new()
                              } else {
                                  format!(" \u{00b7} author: {}", e.author)
                              }),
                      mono(10.0), TEXT_SECONDARY);
            let btn = egui::Rect::from_min_size(
                egui::pos2(row.max.x - 108.0, row.center().y - 13.0),
                egui::vec2(100.0, 26.0));
            if list.contains(btn.min) && list.contains(btn.max)
                && widget_button(ui, btn, "Package",
                             &format!("package-{}", e.id)) {
                pack = Some(e.id.clone());
            }
        }
        if let Some(id) = pack {
            let author = {
                let typed = self.tool_input.trim().to_string();
                if typed.is_empty() {
                    self.ext(&id).map(|e| e.author.clone())
                        .unwrap_or_default()
                } else {
                    typed
                }
            };
            self.tool_pending = true;
            self.toast(format!("packaging {id}\u{2026}"));
            let _ = self.cmd_tx.send(Cmd::Tool(ToolCmd::Package(id, author)));
        }
    }

    fn confirm_ext_window(&mut self, ctx: &egui::Context) {
        let Some((action, id)) = self.confirm_ext.clone() else { return };
        let name = self.ext(&id).map(|e| e.name.clone())
            .unwrap_or_else(|| id.clone());
        let (title, body, verb) = if action == "delete" {
            ("DELETE EXTENSION",
             format!("Are you sure you want to delete {name}?"),
             "Delete")
        } else {
            ("REVOKE PERMISSIONS",
             format!("Revoke permissions for {name}? It will no longer \
                      load until you grant consent again."),
             "Revoke")
        };
        let mut close = false;
        let mut go = false;
        egui::Window::new("confirm-ext").title_bar(false).resizable(false).order(egui::Order::Foreground)
            .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
            .fixed_size(egui::vec2(460.0, 190.0))
            .frame(egui::Frame::new().fill(BG_SECONDARY)
                .stroke(egui::Stroke::new(1.0_f32, alpha(ACCENT_RED, 120)))
                .corner_radius(4.0).inner_margin(16.0))
            .show(ctx, |ui| {
                ui.allocate_exact_size(egui::vec2(428.0, 158.0),
                                       egui::Sense::hover());
                let origin = ui.min_rect().min;
                let p = ui.painter().clone();
                draw_spaced(&p, origin, title, mono(12.0),
                            TEXT_PRIMARY, 1.5);
                for (i, line) in wrap_text(&body, 58).iter().enumerate() {
                    p.text(origin + egui::vec2(0.0, 30.0 + i as f32 * 16.0),
                           egui::Align2::LEFT_TOP, line,
                           sans(12.5), TEXT_SECONDARY);
                }
                let cancel = egui::Rect::from_min_size(
                    origin + egui::vec2(428.0 - 208.0, 122.0),
                    egui::vec2(96.0, 28.0));
                let go_btn = egui::Rect::from_min_size(
                    origin + egui::vec2(428.0 - 100.0, 122.0),
                    egui::vec2(100.0, 28.0));
                if widget_button(ui, cancel, "Cancel", "ext-confirm-cancel") {
                    close = true;
                }
                if widget_button(ui, go_btn, verb, "ext-confirm-go") {
                    go = true;
                }
            });
        if go {
            let cmd = if action == "delete" {
                ToolCmd::ExtDelete(id)
            } else {
                ToolCmd::ExtRevoke(id)
            };
            let _ = self.cmd_tx.send(Cmd::Tool(cmd));
            close = true;
        }
        if close || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.confirm_ext = None;
        }
    }

    fn label_editor_window(&mut self, ctx: &egui::Context) {
        let Some((scene_id, mut name)) = self.label_editor.clone()
            else { return };
        let mut close = false;
        let mut save = false;
        egui::Window::new("label-editor").title_bar(false).resizable(false).order(egui::Order::Foreground)
            .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
            .fixed_size(egui::vec2(420.0, 210.0))
            .frame(egui::Frame::new().fill(BG_SECONDARY)
                .stroke(egui::Stroke::new(1.0_f32, alpha(ACCENT_CYAN, 90)))
                .corner_radius(4.0).inner_margin(16.0))
            .show(ctx, |ui| {
                ui.allocate_exact_size(egui::vec2(388.0, 178.0),
                                       egui::Sense::hover());
                let origin = ui.min_rect().min;
                let p = ui.painter().clone();
                draw_spaced(&p, origin,
                            &format!("EDIT LABEL - {}",
                                     scene_id.to_uppercase()),
                            mono(12.0), TEXT_PRIMARY, 1.5);
                p.text(origin + egui::vec2(0.0, 30.0),
                       egui::Align2::LEFT_TOP, "Scene name",
                       mono(10.0), TEXT_MUTED);
                let input = egui::Rect::from_min_size(
                    origin + egui::vec2(0.0, 48.0), egui::vec2(388.0, 30.0));
                text_input(ui, input, &mut name, "Scene name", false,
                           "label-input");
                let cancel = egui::Rect::from_min_size(
                    origin + egui::vec2(388.0 - 208.0, 142.0),
                    egui::vec2(96.0, 28.0));
                let go = egui::Rect::from_min_size(
                    origin + egui::vec2(388.0 - 100.0, 142.0),
                    egui::vec2(100.0, 28.0));
                if widget_button(ui, cancel, "Cancel", "label-cancel") {
                    close = true;
                }
                if widget_button(ui, go, "Save", "label-save") {
                    save = true;
                }
            });
        self.label_editor = Some((scene_id.clone(), name.clone()));
        if save {
            let name = name.trim().to_string();
            if !name.is_empty() {
                if let Some(sc) = self.scenes.iter_mut()
                    .find(|s| s.id == scene_id) {
                    sc.name = name.clone();
                }
                if self.connected {
                    let _ = self.cmd_tx.send(Cmd::UpdateScene(
                        scene_id.clone(),
                        serde_json::json!({ "name": name }),
                        "scene renamed".into()));
                } else {
                    let _ = layout::save_local(&self.scenes,
                                               &self.active_scene);
                    self.toast("scene renamed (offline)".into());
                }
            }
            close = true;
        }
        if close || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.label_editor = None;
        }
    }
}

fn parse_providers(v: &Value) -> Vec<(String, String)> {
    v.get("providers").and_then(|p| p.as_array())
        .map(|list| list.iter().map(|p| (
            p.get("name").and_then(|n| n.as_str()).unwrap_or("")
                .to_string(),
            p.get("url").and_then(|n| n.as_str()).unwrap_or("")
                .to_string(),
        )).collect()).unwrap_or_default()
}

fn truncate(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        format!("{}\u{2026}", s.chars().take(max).collect::<String>())
    }
}

fn downloads_dir() -> std::path::PathBuf {
    let home = std::env::var("USERPROFILE")
        .or_else(|_| std::env::var("HOME"))
        .unwrap_or_default();
    std::path::PathBuf::from(home).join("Downloads")
}
