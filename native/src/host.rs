//! Client for the real CoreFrame host (Flask, 127.0.0.1:8420 by default).
//!
//! Endpoints verified against the `development` clone (e4b00f5), not invented:
//!   GET  /api/health                     (no token)   coreframe/routes/api/status.py
//!   GET  /api/token                      (no token)   coreframe/auth.py
//!   GET  /api/scenes                                  coreframe/routes/scenes.py
//!   POST /api/scenes/activate  {id}                   coreframe/routes/scenes.py
//!   POST /api/scenes                                  coreframe/routes/scenes.py
//!   PUT  /api/scenes/<id>/widgets {widgets}           coreframe/routes/scenes.py
//!   GET  /api/extensions                              coreframe/routes/api/status.py
//!   GET  /api/marketplace/list                        coreframe/routes/marketplace.py
//!   POST /api/marketplace/install/<id>                coreframe/routes/marketplace.py
//!   GET  /api/settings/hotkey                         coreframe/routes/api/status.py
//!   GET|POST /api/extension/<id>/<action>             coreframe/routes/api/actions.py
//!   PUT  /api/scenes/<id> {label|name|image|cols|rows}  (icon picker, size)
//!   DELETE /api/scenes/<id>                           (not default / last one)
//!   GET  /api/scenes/image/<file>                     (scene button image)
//!   POST /api/extensions/<id>/wake                    (menu actions, menu.js)
//!   POST /api/extensions/<id>/unload                  (hide in every scene)
//!   POST /api/restart {}                              coreframe/app.py
//!   GET|POST /api/engine, POST /api/window/mode       routes/api/window.py
//!   GET|POST /api/autostart                           coreframe/auth.py
//!   POST /api/extensions/<id>/enable|disable          routes/api/permissions.py
//!   POST /api/extensions/<id>/permissions/revoke      routes/api/permissions.py
//!   DELETE /api/extensions/<id>                       routes/install.py
//!   GET|POST /api/providers, DELETE /api/providers/<i>  routes/marketplace.py
//!   GET /api/providers/extensions?url=, POST /api/providers/install
//!   POST /api/install_extension (multipart "extension") routes/install.py
//!   GET /api/package_extension/<id>?author=           routes/install.py
//! Every /api/* call except health/token needs header X-CoreFrame-Token
//! (auth.py check_token), fetched from /api/token like the web shell and
//! the host hotkey do. Plain HTTP/1.1 over TcpStream: the host is local,
//! so no TLS stack and no HTTP crate are needed.

use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::Duration;

use crate::layout::{Scene, WidgetPos};

pub const DEFAULT_PORT: u16 = 8420;

/// One declarative sub-widget from extension.json `widgets[]`
/// (docs/EXTENSIONS.md "Widgets - Types"): the native shell renders these
/// itself instead of running the extension's JS card.
#[derive(Clone, Debug, Default)]
pub struct WidgetDef {
    pub id: String,
    /// text|badge|list|chart|terminal|button|input|progress|form|dropdown
    /// plus generic layout containers: column|row|grid|section|card|tabs
    pub kind: String,
    /// Declarative children for layout containers (extension-owned tree;
    /// the native engine knows no extension ids).
    pub children: Vec<WidgetDef>,
    /// Optional CSS-like style/layout props (gap, padding, width, height,
    /// grow, columns, rows, bg, border, color, font_size, bold, align...).
    pub style: Value,
    pub label: String,
    pub action: String,
    pub click_action: Option<String>,
    pub placeholder: String,
    pub button_label: String,
    pub input_name: String,
    pub input_type: String,
    pub poll_interval_ms: Option<u64>,
    pub items: Vec<DropdownItem>,
    pub fields: Vec<FormField>,
    pub config_action: String,
    pub save_action: String,
    /// For data-bound widgets like `tiles`: field of an object value
    /// holding the array (e.g. `radios`).
    pub data_key: String,
    /// Options for `select` (label/value like forms).
    pub options: Vec<(String, Value)>,
    /// Optional data source for dynamic select options (separate from
    /// the on-change `action`).
    pub options_action: String,
    /// Item-type schema for `array_editor`: `[{value, label, fields: [
    /// {id, kind, label, placeholder, default, options, options_from}]}]`.
    pub types: Value,
    /// Dropdown trigger icon / position (top-right default; the native
    /// card paints the trigger in-flow, position kept for parity data).
    pub icon: String,
    #[allow(dead_code)]
    pub position: String,
    /// Optional action method override (`POST`) and static payload.
    pub method: String,
    pub data: Value,
    pub show_result: bool,
    /// Nested field path inside an action value (e.g. `snapshot.dpi.x`),
    /// `$count` for array length.
    pub value_path: String,
    /// Text template: `{}` holds the value (`"{}%"`, `"{} DPI"`).
    pub format: String,
    /// Action polled for visibility/state when the widget's own action is a
    /// command (e.g. start_download watching get_status).
    pub watch_action: String,
    /// Icon drawn inside an input/button when present.
    pub button_icon: String,
    /// Read the payload field from another field/input widget id.
    pub from_input: String,
    /// Payload map for multi-field forms: `{field: widget_id}`.
    pub input_map: Vec<(String, String)>,
    /// Tiles/cards per-item click action.
    pub item_action: String,
    pub item_field: String,
    pub delete_action: String,
    pub delete_field: String,
    /// Button click flips a local UI state key (for inline forms).
    pub toggle_state: String,
    pub default_value: String,
    /// Web `autofocus` attribute: request keyboard focus when the
    /// control first appears (process filter paints its :focus ring).
    pub autofocus: bool,
    /// Opens a manifest top-level dialog (`dialogs.<id>`); `close_dialog`
    /// closes the active extension dialog.
    pub open_dialog: String,
    pub close_dialog: bool,
    /// After an action returns a string, fills the sibling field widget id.
    pub fill_input: String,
    /// Optional path into the action result used for `fill_input`
    /// (e.g. `content`); without it the whole value is written.
    pub fill_value_path: String,
    /// Native generic window action: `toggle` opens/closes the card in a
    /// large floating window.
    pub window_action: String,
    /// Native media commands: `toggle_pause`, `next`, `prev`, `mute`, `seek`.
    pub audio_action: String,
    /// Action called with a track object when a media_list row is clicked.
    pub play_action: String,
    /// Media_list secondary per-row action (e.g. `download_now`), sent the
    /// whole track object; `row_action_icon` is its feather icon and
    /// `row_action_hide_field` hides it when that track field is truthy
    /// (e.g. `downloaded`).
    pub row_action: String,
    pub row_action_icon: String,
    pub row_action_hide_field: String,
    /// Shared result slot for tiles/fields (write) and media_list (read).
    pub slot: String,
    /// Append action results to the slot array instead of replacing it.
    pub slot_append: bool,
    /// Tiles: remove the clicked row from the source slot locally instead of
    /// calling `delete_action` (queues of pending items).
    pub delete_local: bool,
    /// Tiles: an aggregate (`group_by`) row deletes the whole group, one
    /// action call per member with `delete_payload` templates.
    pub delete_batch: bool,
    /// Tiles: store this item field (e.g. `tracks`) in `slot` on click
    /// without calling a backend action (local playlists).
    pub slot_from_item: String,
    /// Tiles/data_table/repeat: live-filter items by a sibling field id.
    pub filter_input: String,
    /// Button `data` templates (`{downloads.folder}`) resolve against
    /// this action's current value when no repeat item is in scope.
    pub data_from_action: String,
    /// Button: run the action again (debounced) whenever one of its
    /// `input_map` inputs changes, for autosaving editors.
    pub auto_run: bool,
    /// Tiles: clicking toggles the item into this named selection set
    /// (instead of running item_action).
    pub select_key: String,
    /// Button: send the named selection set as `input_name` (default
    /// "items") in the action body.
    pub from_selection: String,
    /// image_grid: dropping one cell on another runs this action with
    /// `item_payload` templates over `{from, to}`.
    pub drag_action: String,
    /// Local UI state assignment on click (`state_key` = `state_value`).
    pub state_key: String,
    pub state_value: String,
    /// Cycle through these values on click instead of a fixed assignment
    /// (e.g. a sortable header: `["cpu", "-cpu"]`).
    pub state_cycle: Vec<String>,
    /// Tiles: per-item action body built from templates (`{"id": "{id}",
    /// "enable": "{enabled:not}"}`); scalar templates preserve JSON types.
    pub item_payload: Value,
    /// Tiles: delete-action body templates (overrides `delete_field`).
    pub delete_payload: Value,
    /// Tiles/list/other data widgets whose value is produced by POSTing the
    /// `action` whenever any input in this map changes (`{body_key: widget_id}`).
    pub query_inputs: Vec<(String, String)>,
    /// Read a shared result slot (`ext/from_slot`) instead of an action value.
    pub from_slot: String,
    /// Resolve `slot_payload` paths from a widget action's current value.
    pub from_action: String,
    /// Files dropped on this widget run `file_action` with
    /// `{name, data_url, path}`; `file_field` receives the dropped path.
    pub file_action: String,
    pub file_field: String,
    /// `file_list`: field holding the browsed directory.
    pub path_input: String,
    /// `image_grid`: action whose value maps cell key -> background colour,
    /// with `cell_color_path` as a `{key}`/`{index}` template into it.
    pub cell_color_action: String,
    pub cell_color_path: String,
    /// `image_grid`: same source as colour, text shown when a cell has no image.
    pub cell_label_action: String,
    pub cell_label_path: String,
    /// Field prefill from a shared slot on first use (`value_path`/`format`).
    pub default_from_slot: String,
    /// Body keys whose input text is parsed as JSON before sending.
    pub json_inputs: Vec<String>,
    /// Terminal widgets: action that receives `{data: typed text}`.
    pub write_action: String,
    /// Image editor: action that receives the annotated image
    /// (`{input_name: data_url}`), optionally storing it in `slot`.
    pub export_action: String,
    /// Ask before running an item/delete action: confirmation prompt text
    /// (empty = run immediately).
    pub confirm_text: String,
    /// Run the button action and open its string result as an http(s) URL.
    pub open_url_result: bool,
    /// Run the button action and copy its result to the OS clipboard.
    pub copy_result: bool,
    /// Optional field path inside the action result for `copy_result`.
    pub copy_path: String,
    /// Action body keys filled from the `from_slot` value (`{body_key: path}`).
    pub slot_payload: Vec<(String, String)>,
    /// Local-only action (`reset` clears slots/inputs, no backend call).
    pub local_action: String,
    /// Web `disabled` attribute: dimmed, clicks do not fire.
    pub disabled: bool,
    /// Press-and-hold button (web pointerdown/pointerup): `press_action`
    /// runs when the pointer goes down on the button, `release_action`
    /// when it comes back up or leaves the button while held. The
    /// converter emits these instead of `action` for hold-to-talk style
    /// controls, e.g. {"press_action": "start_recording",
    /// "release_action": "stop_recording", "method": "POST",
    /// "inputs": {"lang": "dg-lang"}}. `press_data`/`release_data`
    /// override the shared `data` payload per phase when present.
    pub press_action: String,
    pub release_action: String,
    pub press_data: Value,
    pub release_data: Value,
    /// Chained second action (web `api(first).then(r =>
    /// api(second, {id: r.value.id}))`): runs on first success with
    /// `then_data` templates resolved against the first result
    /// value; `then_toast` renders the second result (present but
    /// empty = the web toasts nothing, absent = default result
    /// toast). Either error toasts verbatim, like the web
    /// `showToast(r.error)`.
    pub then_action: String,
    pub then_data: Value,
    pub then_toast: Option<String>,
    /// Inline painted runs inside a button label (`Open palette
    /// <kbd>Alt+Space</kbd>`): (text, style) per run, chip boxes
    /// painted from the run style. Empty = plain `label`.
    pub label_segments: Vec<(String, Value)>,
}

#[derive(Clone, Debug, Default)]
pub struct DialogDef {
    pub title: String,
    pub width: f32,
    pub height: f32,
    /// Panel height as % of screen height (web `height:70vh`); when set,
    /// width/height describe the modal outer box like the web shell.
    pub height_vh: f32,
    /// Generic frameless chrome: no host title bar; the dialog fills the
    /// whole box with a custom bg/border/radius and optional round close X.
    pub frameless: bool,
    pub close_x: bool,
    pub backdrop_close: bool,
    pub bg: String,
    pub border: String,
    pub radius: f32,
    pub backdrop_alpha: Option<f32>,
    pub widgets: Vec<WidgetDef>,
}

#[derive(Clone, Debug, Default)]
pub struct DropdownItem {
    pub label: String,
    pub action: String,
    pub method: String,
    pub data: Value,
    pub separator: bool,
}

#[derive(Clone, Debug, Default)]
pub struct FormField {
    pub id: String,
    pub label: String,
    /// text|select|checkbox
    pub kind: String,
    pub default: Value,
    pub options: Vec<(String, Value)>,
}

/// extension.json `menu_items[]`: label + backend action (menu.js runs a
/// JS hook when one is registered, else GETs the action and shows the
/// result; natively there are no hooks, so the action always runs).
#[derive(Clone, Debug)]
pub struct MenuItem {
    pub label: String,
    pub action: String,
}

#[derive(Clone, Debug)]
pub struct Extension {
    pub id: String,
    pub name: String,
    pub version: String,
    pub author: String,
    pub category: String,
    /// Feather name (kebab or camelCase), image path, or empty.
    pub icon: String,
    pub description: String,
    pub widgets: Vec<WidgetDef>,
    /// Manifest top-level `dialogs`: extension toolmenus/settings panels
    /// rendered with the same declarative layout engine.
    pub dialogs: HashMap<String, DialogDef>,
    pub menu_items: Vec<MenuItem>,
    /// Manifest polling cadence; 0 = fetch once, no polling.
    pub refresh_interval_ms: u64,
    pub realtime: bool,
    pub pending: bool,
    pub disabled: bool,
    pub load_error: Option<String>,
    /// Manifest declares `js_modules`: the extension ships its own JS
    /// card, which the native shell cannot run (declarative only).
    pub has_custom_ui: bool,
    /// User granted the permission consent (levels 3+ need it).
    pub consent_granted: bool,
    /// Declared permission level 0-5; -1 when the host reports none.
    pub permission_level: i64,
    /// Level name (`basic`..`admin`, `unknown`); empty when absent.
    pub permission_name: String,
    pub grid_w: usize,
    pub grid_h: usize,
    /// Manifest `hide_header`: custom full-card layouts (web hides the
    /// header via extension CSS) start at the body box instead of below it.
    pub hide_header: bool,
    /// `__native_meta.full_bleed`: the extension strips the host card
    /// chrome in CSS (`.widget-extension.ext-<id> { padding: 0 }`), so
    /// its surface starts at the card edge with no card paint under it.
    pub full_bleed: bool,
    /// Manifest `overlayable`: z-index 5 under normal cards (11),
    /// 50 in edit mode (widget-control.css).
    pub overlayable: bool,
    /// Widgets the web JS appends to `.widget-header` (e.g. reset).
    pub header_widgets: Vec<WidgetDef>,
}

#[derive(Clone, Debug)]
pub struct MarketItem {
    pub id: String,
    pub name: String,
    pub description: String,
    pub version: String,
    pub author: String,
    pub category: String,
    pub platform_compatible: bool,
}

#[derive(Clone, Debug)]
pub struct Snapshot {
    pub version: String,
    pub scenes: Vec<Scene>,
    pub active: String,
    pub extensions: Vec<Extension>,
    pub hotkey_combo: Option<String>,
}

#[derive(Clone)]
pub struct HostClient {
    pub host: String,
    pub port: u16,
    token: Option<String>,
    timeout_secs: u64,
}

impl HostClient {
    pub fn new(host: String, port: u16) -> Self {
        HostClient { host, port, token: None, timeout_secs: 15 }
    }

    pub fn set_timeout(&mut self, secs: u64) {
        self.timeout_secs = secs.max(1);
    }

    /// One HTTP request. Returns (status, parsed JSON body).
    fn request(&mut self, method: &str, path: &str, body: Option<&Value>,
               auth: bool) -> Result<(u16, Value), String> {
        let (status, raw) = self.request_bytes(method, path, body, auth)?;
        let text = String::from_utf8_lossy(&raw);
        let value = serde_json::from_str(&text)
            .unwrap_or_else(|_| json!({ "raw": text.into_owned() }));
        Ok((status, value))
    }

    /// One HTTP request returning the raw body (scene button images).
    fn request_bytes(&mut self, method: &str, path: &str,
                     body: Option<&Value>, auth: bool)
                     -> Result<(u16, Vec<u8>), String> {
        let payload = body.map(|b| b.to_string().into_bytes());
        self.request_raw(method, path,
            payload.as_deref().map(|p| (p, "application/json")), auth)
    }

    /// One HTTP request with a binary body and its own Content-Type
    /// (multipart zip upload); JSON callers go through `request_bytes`.
    fn request_raw(&mut self, method: &str, path: &str,
                   body: Option<(&[u8], &str)>, auth: bool)
                   -> Result<(u16, Vec<u8>), String> {
        if auth && self.token.is_none() {
            let (_, v) = self.request("GET", "/api/token", None, false)?;
            self.token = v.get("token").and_then(|t| t.as_str())
                .map(|s| s.to_string());
            if self.token.is_none() {
                return Err("host did not return a token".into());
            }
        }
        let payload: &[u8] = body.map(|(p, _)| p).unwrap_or(&[]);
        let mut req = format!(
            "{method} {path} HTTP/1.1\r\nHost: {}:{}\r\nConnection: close\r\n",
            self.host, self.port);
        if auth {
            if let Some(t) = &self.token {
                req += &format!("X-CoreFrame-Token: {t}\r\n");
            }
        }
        if let Some((_, content_type)) = body {
            req += &format!("Content-Type: {content_type}\r\n");
        }
        req += &format!("Content-Length: {}\r\n\r\n", payload.len());

        let addr = format!("{}:{}", self.host, self.port);
        let debug = std::env::var("CF_DEBUG_SHOT").is_ok();
        if debug { eprintln!("http {method} {path} connect -> {addr}"); }
        let mut stream = TcpStream::connect(&addr)
            .map_err(|e| format!("connect {addr}: {e}"))?;
        stream.set_read_timeout(Some(Duration::from_secs(self.timeout_secs))).ok();
        stream.set_write_timeout(Some(Duration::from_secs(5))).ok();
        if debug { eprintln!("http {method} {path} connected"); }
        stream.write_all(req.as_bytes()).map_err(|e| e.to_string())?;
        stream.write_all(payload).map_err(|e| e.to_string())?;
        if debug { eprintln!("http {method} {path} wrote {}, reading", payload.len()); }
        let mut raw = Vec::new();
        stream.read_to_end(&mut raw).map_err(|e| e.to_string())?;
        if debug { eprintln!("http {method} {path} read {} bytes", raw.len()); }
        let (status, bytes) = parse_http_bytes(&raw)?;
        if status == 403 && auth {
            // Token rotated (host restarted): refetch once.
            self.token = None;
            return self.request_raw(method, path, body, auth);
        }
        Ok((status, bytes))
    }

    fn get(&mut self, path: &str) -> Result<Value, String> {
        let (status, v) = self.request("GET", path, None, true)?;
        checked(status, v)
    }

    /// JSON call whose HTTP >= 400 and `{"error": ...}` payloads (even
    /// on 200) are Err, same rule as `action()`.
    fn call(&mut self, method: &str, path: &str, body: Option<&Value>)
            -> Result<Value, String> {
        let (status, v) = self.request(method, path, body, true)?;
        checked(status, v)
    }

    fn post(&mut self, path: &str, body: &Value) -> Result<Value, String> {
        self.call("POST", path, Some(body))
    }

    /// Health + scenes + extensions + hotkey setting, in one snapshot.
    pub fn snapshot(&mut self) -> Result<Snapshot, String> {
        let (_, health) = self.request("GET", "/api/health", None, false)?;
        let version = health.get("version").and_then(|v| v.as_str())
            .unwrap_or("?").to_string();
        let scenes_v = self.get("/api/scenes")?;
        let (scenes, active) = parse_scenes(&scenes_v);
        let ext_v = self.get("/api/extensions")?;
        let extensions = parse_extensions(&ext_v);
        let hotkey_combo = self.get("/api/settings/hotkey").ok()
            .and_then(|v| v.get("combo").and_then(|c| c.as_str())
                .map(|s| s.to_string()));
        Ok(Snapshot { version, scenes, active, extensions, hotkey_combo })
    }

    pub fn activate_scene(&mut self, id: &str) -> Result<(), String> {
        let (status, v) = self.request(
            "POST", "/api/scenes/activate", Some(&json!({ "id": id })), true)?;
        if status >= 400 { return Err(error_of(&v, status)); }
        Ok(())
    }

    pub fn create_scene(&mut self) -> Result<String, String> {
        let (status, v) = self.request("POST", "/api/scenes", Some(&json!({})), true)?;
        if status >= 400 { return Err(error_of(&v, status)); }
        Ok(v.get("id").and_then(|i| i.as_str()).unwrap_or_default().to_string())
    }

    /// PUT /api/scenes/<id> with a partial update ({label,image} from the
    /// icon picker, {cols,rows} from the size editor, {name}).
    pub fn update_scene(&mut self, id: &str, fields: &Value)
                        -> Result<(), String> {
        let path = format!("/api/scenes/{}", url_escape(id));
        let (status, v) = self.request("PUT", &path, Some(fields), true)?;
        if status >= 400 { return Err(error_of(&v, status)); }
        Ok(())
    }

    /// DELETE /api/scenes/<id>. The host refuses the default scene and
    /// the last remaining one (400), which the UI also hides.
    pub fn delete_scene(&mut self, id: &str) -> Result<(), String> {
        let path = format!("/api/scenes/{}", url_escape(id));
        let (status, v) = self.request("DELETE", &path, None, true)?;
        if status >= 400 { return Err(error_of(&v, status)); }
        Ok(())
    }

    /// Scene button image bytes (GET /api/scenes/image/<file>, token
    /// required like every /api route; the web shell's <img> rides the
    /// same-origin session instead).
    pub fn fetch_bytes(&mut self, path: &str) -> Result<Vec<u8>, String> {
        if !(path.starts_with("/api/") || path.starts_with("/ext-static/")
            || path.starts_with("/ext-data/")) {
            return Err(format!("refusing non-host image path {path}"));
        }
        let (status, bytes) = self.request_bytes("GET", path, None, true)?;
        if status >= 400 {
            return Err(format!("image {path}: HTTP {status}"));
        }
        Ok(bytes)
    }

    /// POST /api/extensions/<id>/wake: thaw a scene-frozen extension
    /// before running one of its menu actions (menu.js does the same).
    pub fn wake(&mut self, ext_id: &str) {
        let path = format!("/api/extensions/{}/wake", url_escape(ext_id));
        let _ = self.request("POST", &path, Some(&json!({})), true);
    }

    /// POST /api/extensions/<id>/unload: hideWidget kills the process
    /// when the card is hidden in every scene (02-layout.js).
    pub fn unload(&mut self, ext_id: &str) {
        let path = format!("/api/extensions/{}/unload", url_escape(ext_id));
        let _ = self.request("POST", &path, Some(&json!({})), true);
    }

    /// GET /api/extensions/<id>/active: scene-freeze keep-alive state.
    pub fn extension_active(&mut self, ext_id: &str)
                            -> Result<Value, String> {
        let path = format!("/api/extensions/{}/active", url_escape(ext_id));
        self.get(&path)
    }

    /// POST /api/extensions/<id>/permissions/escalation: grant or deny an
    /// escalation for one method (once or always).
    pub fn grant_escalation(&mut self, ext_id: &str, method: &str, once: bool)
                            -> Result<Value, String> {
        let path = format!("/api/extensions/{}/permissions/escalation",
                           url_escape(ext_id));
        self.post(&path, &json!({ "method": method, "grant": true, "once": once }))
    }

    /// POST /api/extensions/<id>/active: pin or unpin "Keep active".
    pub fn set_extension_active(&mut self, ext_id: &str, pinned: bool)
                                -> Result<Value, String> {
        let path = format!("/api/extensions/{}/active", url_escape(ext_id));
        self.post(&path, &json!({ "pinned": pinned, "reason": "keep active" }))
    }

    /// Persist one scene's widget layout (PUT /api/scenes/<id>/widgets).
    pub fn save_widgets(&mut self, scene_id: &str,
                        widgets: &[(String, WidgetPos)]) -> Result<(), String> {
        let mut map = serde_json::Map::new();
        for (id, w) in widgets {
            map.insert(id.clone(), json!({
                "col": w.col + 1, "row": w.row + 1, "w": w.w, "h": w.h,
                "hidden": w.hidden,
            }));
        }
        let path = format!("/api/scenes/{}/widgets", url_escape(scene_id));
        let (status, v) = self.request(
            "PUT", &path, Some(&json!({ "widgets": Value::Object(map) })), true)?;
        if status >= 400 { return Err(error_of(&v, status)); }
        Ok(())
    }

    pub fn marketplace(&mut self) -> Result<Vec<MarketItem>, String> {
        let v = self.get("/api/marketplace/list")?;
        Ok(parse_marketplace(&v))
    }

    /// POST /api/marketplace/install/<id>. The host verifies the registry
    /// sha256 before touching disk and installs in the background.
    pub fn install(&mut self, ext_id: &str) -> Result<String, String> {
        let path = format!("/api/marketplace/install/{}", url_escape(ext_id));
        let (status, v) = self.request("POST", &path, Some(&json!({})), true)?;
        if status >= 400 { return Err(error_of(&v, status)); }
        if v.get("exists").and_then(|e| e.as_bool()) == Some(true) {
            return Ok(v.get("message").and_then(|m| m.as_str())
                .unwrap_or("already installed").to_string());
        }
        Ok(format!("installing {} {}",
            v.get("name").and_then(|n| n.as_str()).unwrap_or(ext_id),
            v.get("version").and_then(|n| n.as_str()).unwrap_or("")))
    }

    /// GET /api/extension/<id>/<action> -> the action's `value` if present.
    pub fn action_value(&mut self, ext_id: &str, action: &str)
                        -> Result<Value, String> {
        let v = self.action(ext_id, action, None)?;
        Ok(v.get("value").cloned().unwrap_or(v))
    }

    /// Run one extension action: GET with no body, POST with a JSON body
    /// (actions.py calls method() vs method(data)). An {"error": ...}
    /// payload is an Err even on HTTP 200 (suspended/consent answers).
    pub fn action(&mut self, ext_id: &str, action: &str,
                  body: Option<&Value>) -> Result<Value, String> {
        let path = format!("/api/extension/{}/{}",
                           url_escape(ext_id), url_escape(action));
        let (status, v) = match body {
            Some(b) => self.request("POST", &path, Some(b), true)?,
            None => self.request("GET", &path, None, true)?,
        };
        checked(status, v)
    }

    /// POST /api/restart {}: fire-and-forget on the host (202 at once,
    /// extensions reload on a daemon thread; pitfall 14 in AGENTS.md).
    pub fn restart(&mut self) -> Result<Value, String> {
        self.post("/api/restart", &json!({}))
    }

    /// GET /api/engine: {mode, active_mode, shell_saved, native, ...}.
    pub fn engine_info(&mut self) -> Result<Value, String> {
        self.get("/api/engine")
    }

    /// POST /api/engine {engine}: webview2|servo|native.
    pub fn set_engine(&mut self, engine: &str) -> Result<Value, String> {
        self.post("/api/engine", &json!({ "engine": engine }))
    }

    /// GET /api/autostart: current start-with-Windows mode.
    pub fn autostart(&mut self) -> Result<Value, String> {
        self.get("/api/autostart")
    }

    /// POST /api/autostart {mode}.
    pub fn set_autostart(&mut self, mode: &str) -> Result<Value, String> {
        self.post("/api/autostart", &json!({ "mode": mode }))
    }

    /// POST /api/window/mode {mode}: windowed|frameless|fullscreen.
    pub fn set_window_mode(&mut self, mode: &str) -> Result<Value, String> {
        self.post("/api/window/mode", &json!({ "mode": mode }))
    }

    /// POST /api/extensions/<id>/enable {}.
    pub fn ext_enable(&mut self, id: &str) -> Result<Value, String> {
        let path = format!("/api/extensions/{}/enable", url_escape(id));
        self.post(&path, &json!({}))
    }

    /// POST /api/extensions/<id>/disable {}.
    pub fn ext_disable(&mut self, id: &str) -> Result<Value, String> {
        let path = format!("/api/extensions/{}/disable", url_escape(id));
        self.post(&path, &json!({}))
    }

    /// POST /api/extensions/<id>/permissions/revoke {}: drop the stored
    /// consent so the extension asks again on next start.
    pub fn ext_revoke(&mut self, id: &str) -> Result<Value, String> {
        let path = format!("/api/extensions/{}/permissions/revoke",
                           url_escape(id));
        self.post(&path, &json!({}))
    }

    /// DELETE /api/extensions/<id>: uninstall from disk.
    pub fn ext_delete(&mut self, id: &str) -> Result<Value, String> {
        let path = format!("/api/extensions/{}", url_escape(id));
        self.call("DELETE", &path, None)
    }

    /// GET /api/providers: configured marketplace provider URLs.
    pub fn providers(&mut self) -> Result<Value, String> {
        self.get("/api/providers")
    }

    /// POST /api/providers {url}.
    pub fn provider_add(&mut self, url: &str) -> Result<Value, String> {
        self.post("/api/providers", &json!({ "url": url }))
    }

    /// DELETE /api/providers/<idx> (index into the providers list).
    pub fn provider_remove(&mut self, idx: usize) -> Result<Value, String> {
        self.call("DELETE", &format!("/api/providers/{idx}"), None)
    }

    /// GET /api/providers/extensions?url=<escaped>: one provider's catalog.
    pub fn provider_extensions(&mut self, url: &str)
                               -> Result<Value, String> {
        let path = format!("/api/providers/extensions?url={}",
                           query_escape(url));
        self.get(&path)
    }

    /// POST /api/providers/install {provider_url, ext_id}.
    pub fn provider_install(&mut self, provider_url: &str, ext_id: &str)
                            -> Result<Value, String> {
        self.post("/api/providers/install",
                  &json!({ "provider_url": provider_url, "ext_id": ext_id }))
    }

    /// POST /api/install_extension: upload a local extension .zip as
    /// multipart/form-data, field "extension", filename = basename.
    pub fn install_file(&mut self, path: &str) -> Result<Value, String> {
        let data = std::fs::read(path)
            .map_err(|e| format!("read {path}: {e}"))?;
        let filename = std::path::Path::new(path).file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| "extension.zip".to_string());
        let boundary = multipart_boundary();
        let body = multipart_body(&boundary, &filename, &data);
        let content_type =
            format!("multipart/form-data; boundary={boundary}");
        let (status, raw) = self.request_raw(
            "POST", "/api/install_extension",
            Some((&body, &content_type)), true)?;
        let text = String::from_utf8_lossy(&raw);
        let v = serde_json::from_str(&text)
            .unwrap_or_else(|_| json!({ "raw": text.into_owned() }));
        checked(status, v)
    }

    /// GET /api/package_extension/<id>?author=<escaped>: the packaged
    /// extension .zip bytes for sharing/publishing.
    pub fn package_extension(&mut self, id: &str, author: &str)
                             -> Result<Vec<u8>, String> {
        let path = format!("/api/package_extension/{}?author={}",
                           url_escape(id), query_escape(author));
        let (status, bytes) = self.request_bytes("GET", &path, None, true)?;
        if status >= 400 {
            return Err(error_from_bytes(&bytes, status));
        }
        // A 200 carrying {"error": ...} instead of a zip is still an Err.
        if bytes.first() == Some(&b'{') {
            if let Ok(v) = serde_json::from_slice::<Value>(&bytes) {
                if let Some(err) = v.get("error").and_then(|e| e.as_str()) {
                    if !err.is_empty() {
                        return Err(err.to_string());
                    }
                }
            }
        }
        Ok(bytes)
    }
}

fn error_of(v: &Value, status: u16) -> String {
    v.get("error").and_then(|e| e.as_str())
        .map(|s| s.to_string())
        .unwrap_or_else(|| format!("host answered HTTP {status}"))
}

/// HTTP >= 400 or a non-empty `{"error": ...}` payload is an Err.
fn checked(status: u16, v: Value) -> Result<Value, String> {
    if status >= 400 {
        return Err(error_of(&v, status));
    }
    if let Some(err) = v.get("error").and_then(|e| e.as_str()) {
        if !err.is_empty() {
            return Err(err.to_string());
        }
    }
    Ok(v)
}

/// Error message from a raw (non-JSON-expecting) response body.
fn error_from_bytes(bytes: &[u8], status: u16) -> String {
    serde_json::from_slice::<Value>(bytes)
        .map(|v| error_of(&v, status))
        .unwrap_or_else(|_| format!("host answered HTTP {status}"))
}

/// Unique-enough multipart boundary (pid + clock); never appears in a zip
/// header, and the payload is length-prefixed by Content-Length anyway.
fn multipart_boundary() -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos()).unwrap_or(0);
    format!("----CoreFrameNative{}-{nanos}", std::process::id())
}

/// multipart/form-data body with one file field "extension"; the
/// filename is stripped of quotes/CR/LF so it cannot break the header.
fn multipart_body(boundary: &str, filename: &str, data: &[u8]) -> Vec<u8> {
    let safe: String = filename.chars()
        .map(|c| if matches!(c, '"' | '\\' | '\r' | '\n') { '_' } else { c })
        .collect();
    let mut body = format!(
        "--{boundary}\r\nContent-Disposition: form-data; \
         name=\"extension\"; filename=\"{safe}\"\r\n\
         Content-Type: application/zip\r\n\r\n").into_bytes();
    body.extend_from_slice(data);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    body
}

fn url_escape(s: &str) -> String {
    s.bytes().map(|b| match b {
        b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' =>
            (b as char).to_string(),
        _ => format!("%{b:02X}"),
    }).collect()
}

/// Escape one query-string value: `url_escape` already percent-encodes
/// every non-unreserved byte, so `/ ? & = +` and spaces in a provider
/// URL or author name cannot split or corrupt the query.
fn query_escape(s: &str) -> String {
    url_escape(s)
}

/// Split an HTTP/1.1 response into (status, body), decoding chunked bodies
/// (Werkzeug answers Content-Length here, but proxies/versions may chunk).
#[cfg(test)]
pub fn parse_http(raw: &[u8]) -> Result<(u16, String), String> {
    let (status, bytes) = parse_http_bytes(raw)?;
    Ok((status, String::from_utf8_lossy(&bytes).into_owned()))
}

pub fn parse_http_bytes(raw: &[u8]) -> Result<(u16, Vec<u8>), String> {
    let split = raw.windows(4).position(|w| w == b"\r\n\r\n")
        .ok_or("malformed HTTP response")?;
    let head = String::from_utf8_lossy(&raw[..split]).into_owned();
    let body = &raw[split + 4..];
    let status: u16 = head.lines().next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|s| s.parse().ok())
        .ok_or("malformed HTTP status line")?;
    let chunked = head.lines().any(|l| {
        let l = l.to_ascii_lowercase();
        l.starts_with("transfer-encoding:") && l.contains("chunked")
    });
    if chunked {
        Ok((status, decode_chunked(body)))
    } else {
        Ok((status, body.to_vec()))
    }
}

fn decode_chunked(body: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut rest = body;
    loop {
        let Some(nl) = rest.windows(2).position(|w| w == b"\r\n") else { break };
        let size = std::str::from_utf8(&rest[..nl]).ok()
            .and_then(|t| usize::from_str_radix(t.trim(), 16).ok())
            .unwrap_or(0);
        if size == 0 { break; }
        let start = nl + 2;
        let end = (start + size).min(rest.len());
        out.extend_from_slice(&rest[start..end]);
        rest = &rest[(end + 2).min(rest.len())..];
    }
    out
}

/// /api/scenes -> scenes sorted default-first then by id, active id.
/// Widget col/row are 1-based on the wire, 0-based in the shell.
pub fn parse_scenes(v: &Value) -> (Vec<Scene>, String) {
    let mut scenes = Vec::new();
    if let Some(obj) = v.get("scenes").and_then(|s| s.as_object()) {
        let mut ids: Vec<&String> = obj.keys().collect();
        ids.sort_by(|a, b| {
            let rank = |s: &String| if s == "default" { 0 } else { 1 };
            rank(a).cmp(&rank(b)).then(a.cmp(b))
        });
        for id in ids {
            let sc = &obj[id];
            let mut widgets = Vec::new();
            if let Some(ws) = sc.get("widgets").and_then(|w| w.as_object()) {
                for (ext_id, pos) in ws {
                    widgets.push((ext_id.clone(), WidgetPos {
                        col: pos.get("col").and_then(|c| c.as_u64())
                            .unwrap_or(1).saturating_sub(1) as usize,
                        row: pos.get("row").and_then(|c| c.as_u64())
                            .unwrap_or(1).saturating_sub(1) as usize,
                        w: pos.get("w").and_then(|c| c.as_u64()).unwrap_or(2) as usize,
                        h: pos.get("h").and_then(|c| c.as_u64()).unwrap_or(2) as usize,
                        hidden: pos.get("hidden").and_then(|c| c.as_bool())
                            .unwrap_or(false),
                    }));
                }
            }
            widgets.sort_by(|a, b| (a.1.row, a.1.col).cmp(&(b.1.row, b.1.col)));
            scenes.push(Scene {
                id: id.clone(),
                name: sc.get("name").and_then(|n| n.as_str())
                    .unwrap_or(id).to_string(),
                label: sc.get("label").and_then(|n| n.as_str())
                    .unwrap_or("home").to_string(),
                image: sc.get("image").and_then(|n| n.as_str())
                    .filter(|p| !p.is_empty()).map(|p| p.to_string()),
                cols: sc.get("cols").and_then(|c| c.as_u64()).unwrap_or(12) as usize,
                rows: sc.get("rows").and_then(|c| c.as_u64()).unwrap_or(6) as usize,
                widgets,
            });
        }
    }
    let active = v.get("active").and_then(|a| a.as_str())
        .map(|s| s.to_string())
        .filter(|a| scenes.iter().any(|s| &s.id == a))
        .or_else(|| scenes.first().map(|s| s.id.clone()))
        .unwrap_or_default();
    (scenes, active)
}

fn str_of(v: &Value, key: &str) -> String {
    v.get(key).and_then(|n| n.as_str()).unwrap_or("").to_string()
}

fn parse_widget(w: &Value) -> WidgetDef {
    let items = w.get("items").and_then(|i| i.as_array())
        .map(|list| list.iter().map(|it| DropdownItem {
            label: str_of(it, "label"),
            action: str_of(it, "action"),
            method: it.get("method").and_then(|m| m.as_str())
                .unwrap_or("GET").to_string(),
            data: it.get("data").cloned().unwrap_or(Value::Null),
            separator: str_of(it, "type") == "separator",
        }).collect()).unwrap_or_default();
    let fields = w.get("fields").and_then(|f| f.as_array())
        .map(|list| list.iter().map(|f| FormField {
            // Web reads f.id; tolerate f.name from hand-written manifests
            // (empty ids would also collide as egui widget ids).
            id: {
                let id = str_of(f, "id");
                if id.is_empty() { str_of(f, "name") } else { id }
            },
            label: f.get("label").and_then(|l| l.as_str())
                .map(|l| l.to_string())
                .unwrap_or_else(|| {
                    let id = str_of(f, "id");
                    if id.is_empty() { str_of(f, "name") } else { id }
                }),
            kind: f.get("type").and_then(|t| t.as_str())
                .unwrap_or("text").to_string(),
            default: f.get("default").cloned().unwrap_or(Value::Null),
            options: f.get("options").and_then(|o| o.as_array())
                .map(|opts| opts.iter().map(|o| (
                    o.get("label").and_then(|l| l.as_str())
                        .map(|l| l.to_string())
                        .unwrap_or_else(|| o.get("value")
                            .map(|v| v.to_string()).unwrap_or_default()),
                    // Options are {label, value} in the web shell;
                    // tolerate bare strings too.
                    o.get("value").cloned().unwrap_or_else(|| o.clone()),
                )).collect()).unwrap_or_default(),
        }).collect()).unwrap_or_default();
    WidgetDef {
        id: str_of(w, "id"),
        kind: w.get("type").and_then(|t| t.as_str())
            .unwrap_or("text").to_string(),
        children: w.get("children").and_then(|c| c.as_array())
            .map(|list| list.iter().map(parse_widget).collect())
            .unwrap_or_default(),
        style: w.get("style").or_else(|| w.get("props"))
            .cloned().unwrap_or(Value::Null),
        label: str_of(w, "label"),
        action: str_of(w, "action"),
        click_action: w.get("click_action").and_then(|c| c.as_str())
            .filter(|c| !c.is_empty()).map(|c| c.to_string()),
        placeholder: str_of(w, "placeholder"),
        button_label: w.get("button_label").and_then(|b| b.as_str())
            .unwrap_or("Submit").to_string(),
        input_name: w.get("input_name").and_then(|b| b.as_str())
            .unwrap_or("value").to_string(),
        input_type: w.get("input_type").and_then(|b| b.as_str())
            .unwrap_or("text").to_string(),
        poll_interval_ms: w.get("poll_interval").and_then(|p| p.as_u64()),
        items,
        fields,
        config_action: str_of(w, "config_action"),
        save_action: str_of(w, "save_action"),
        data_key: {
            let k = str_of(w, "data_key");
            if k.is_empty() { str_of(w, "items_key") } else { k }
        },
        options: w.get("options").and_then(|o| o.as_array())
            .map(|opts| opts.iter().map(|o| {
                if let Some(s) = o.as_str() {
                    (s.to_string(), Value::String(s.to_string()))
                } else {
                    let label = o.get("label").and_then(|l| l.as_str())
                        .map(|l| l.to_string())
                        .unwrap_or_else(|| str_of(o, "value"));
                    (label, o.get("value").cloned().unwrap_or_else(|| o.clone()))
                }
            }).collect()).unwrap_or_default(),
        types: w.get("types").cloned().unwrap_or(Value::Null),
        options_action: str_of(w, "options_action"),
        icon: w.get("icon").and_then(|i| i.as_str())
            .unwrap_or("settings").to_string(),
        position: w.get("position").and_then(|i| i.as_str())
            .unwrap_or("top-right").to_string(),
        method: str_of(w, "method").to_ascii_uppercase(),
        data: w.get("data").cloned().unwrap_or(Value::Null),
        show_result: w.get("show_result").and_then(|v| v.as_bool())
            .unwrap_or(false),
        value_path: str_of(w, "value_path"),
        format: str_of(w, "format"),
        watch_action: str_of(w, "watch_action"),
        button_icon: str_of(w, "button_icon"),
        from_input: str_of(w, "from_input"),
        input_map: w.get("inputs").and_then(|m| m.as_object())
            .map(|obj| obj.iter().filter_map(|(k, v)| {
                v.as_str().map(|s| (k.clone(), s.to_string()))
            }).collect()).unwrap_or_default(),
        item_action: str_of(w, "item_action"),
        item_field: str_of(w, "item_field"),
        delete_action: str_of(w, "delete_action"),
        delete_field: str_of(w, "delete_field"),
        toggle_state: str_of(w, "toggle_state"),
        default_value: w.get("default").or_else(|| w.get("value"))
            .map(|v| match v {
                Value::String(s) => s.clone(),
                other => other.to_string(),
            }).unwrap_or_default(),
        autofocus: w.get("autofocus").and_then(|v| v.as_bool())
            .unwrap_or(false),
        open_dialog: str_of(w, "open_dialog"),
        close_dialog: w.get("close_dialog").and_then(|v| v.as_bool())
            .unwrap_or(false),
        fill_input: str_of(w, "fill_input"),
        fill_value_path: str_of(w, "fill_value_path"),
        window_action: str_of(w, "window_action"),
        local_action: str_of(w, "local_action"),
        disabled: w.get("disabled").and_then(|v| v.as_bool())
            .unwrap_or(false),
        audio_action: str_of(w, "audio_action"),
        play_action: str_of(w, "play_action"),
        row_action: str_of(w, "row_action"),
        row_action_icon: str_of(w, "row_action_icon"),
        row_action_hide_field: str_of(w, "row_action_hide_field"),
        slot: {
            let s = str_of(w, "slot");
            if s.is_empty() { str_of(w, "result_slot") } else { s }
        },
        slot_from_item: str_of(w, "slot_from_item"),
        slot_append: w.get("slot_append").and_then(|v| v.as_bool())
            .unwrap_or(false),
        delete_local: w.get("delete_local").and_then(|v| v.as_bool())
            .unwrap_or(false),
        delete_batch: w.get("delete_batch").and_then(|v| v.as_bool())
            .unwrap_or(false),
        filter_input: str_of(w, "filter_input"),
        data_from_action: str_of(w, "data_from_action"),
        auto_run: w.get("auto_run").and_then(|v| v.as_bool())
            .unwrap_or(false),
        select_key: str_of(w, "select_key"),
        from_selection: str_of(w, "from_selection"),
        drag_action: str_of(w, "drag_action"),
        state_key: str_of(w, "state_key"),
        state_value: str_of(w, "state_value"),
        state_cycle: w.get("state_cycle").and_then(|v| v.as_array())
            .map(|a| a.iter().filter_map(|x| x.as_str().map(|s| s.to_string()))
                 .collect()).unwrap_or_default(),
        item_payload: w.get("item_payload").cloned().unwrap_or(Value::Null),
        delete_payload: w.get("delete_payload").cloned().unwrap_or(Value::Null),
        query_inputs: w.get("query_inputs").and_then(|m| m.as_object())
            .map(|obj| obj.iter().filter_map(|(k, v)| {
                v.as_str().map(|s| (k.clone(), s.to_string()))
            }).collect()).unwrap_or_default(),
        from_slot: str_of(w, "from_slot"),
        from_action: str_of(w, "from_action"),
        file_action: str_of(w, "file_action"),
        file_field: str_of(w, "file_field"),
        path_input: str_of(w, "path_input"),
        cell_color_action: str_of(w, "cell_color_action"),
        cell_color_path: str_of(w, "cell_color_path"),
        cell_label_action: str_of(w, "cell_label_action"),
        cell_label_path: str_of(w, "cell_label_path"),
        default_from_slot: str_of(w, "default_from_slot"),
        json_inputs: w.get("json_inputs").and_then(|x| x.as_array())
            .map(|a| a.iter().filter_map(|v| v.as_str().map(|s| s.to_string()))
                .collect()).unwrap_or_default(),
        write_action: str_of(w, "write_action"),
        export_action: str_of(w, "export_action"),
        confirm_text: str_of(w, "confirm_text"),
        open_url_result: w.get("open_url_result")
            .and_then(|x| x.as_bool()).unwrap_or(false),
        copy_result: w.get("copy_result")
            .and_then(|x| x.as_bool()).unwrap_or(false),
        copy_path: str_of(w, "copy_path"),
        slot_payload: w.get("slot_payload").and_then(|m| m.as_object())
            .map(|obj| obj.iter().map(|(k, v)| (
                k.clone(), v.as_str().unwrap_or("").to_string()
            )).collect()).unwrap_or_default(),
        press_action: {
            let a = str_of(w, "press_action");
            if a.is_empty() { str_of(w, "on_press") } else { a }
        },
        release_action: {
            let a = str_of(w, "release_action");
            if a.is_empty() { str_of(w, "on_release") } else { a }
        },
        press_data: w.get("press_data").cloned().unwrap_or(Value::Null),
        release_data: w.get("release_data").cloned().unwrap_or(Value::Null),
        then_action: str_of(w, "then_action"),
        then_data: w.get("then_data").cloned().unwrap_or(Value::Null),
        then_toast: w.get("then_toast").and_then(|t| t.as_str())
            .map(|t| t.to_string()),
        label_segments: w.get("label_segments")
            .and_then(|s| s.as_array())
            .map(|list| list.iter().filter_map(|seg| {
                let text = seg.get("text")?.as_str()?.to_string();
                Some((text, seg.get("style").cloned()
                    .unwrap_or(Value::Null)))
            }).collect()).unwrap_or_default(),
    }
}

fn parse_dialogs(v: Option<&Value>) -> HashMap<String, DialogDef> {
    v.and_then(|d| d.as_object())
        .map(|obj| obj.iter().map(|(id, d)| {
            let def = DialogDef {
                title: d.get("title").and_then(|t| t.as_str())
                    .unwrap_or(id).to_string(),
                width: d.get("width").and_then(|w| w.as_f64())
                    .unwrap_or(360.0) as f32,
                height: d.get("height").and_then(|h| h.as_f64())
                    .unwrap_or(300.0) as f32,
                height_vh: d.get("height_vh").and_then(|h| h.as_f64())
                    .unwrap_or(0.0) as f32,
                frameless: d.get("frameless").and_then(|x| x.as_bool())
                    .unwrap_or(false),
                close_x: d.get("close_x").and_then(|x| x.as_bool())
                    .unwrap_or(false),
                backdrop_close: d.get("backdrop_close").and_then(|x| x.as_bool())
                    .unwrap_or(true),
                bg: d.get("bg").and_then(|x| x.as_str())
                    .unwrap_or("").to_string(),
                border: d.get("border").and_then(|x| x.as_str())
                    .unwrap_or("").to_string(),
                radius: d.get("radius").and_then(|x| x.as_f64())
                    .unwrap_or(0.0) as f32,
                backdrop_alpha: d.get("backdrop_alpha").and_then(|x| x.as_f64())
                    .map(|v| v as f32),
                widgets: d.get("widgets").and_then(|w| w.as_array())
                    .map(|list| list.iter().map(parse_widget).collect())
                    .unwrap_or_default(),
            };
            (id.clone(), def)
        }).collect())
        .unwrap_or_default()
}

/// Insert `extra` right after the widget with `id`, searching the tree.
fn insert_after(list: &mut Vec<WidgetDef>, anchor: &str,
                extra: &[WidgetDef]) -> bool {
    let mut i = 0;
    while i < list.len() {
        if list[i].id == anchor {
            for (k, w) in extra.iter().enumerate() {
                list.insert(i + 1 + k, w.clone());
            }
            return true;
        }
        if insert_after(&mut list[i].children, anchor, extra) { return true; }
        i += 1;
    }
    false
}

pub fn parse_extensions(v: &Value) -> Vec<Extension> {
    let mut out = Vec::new();
    if let Some(obj) = v.as_object() {
        for (id, e) in obj {
            let raw_widgets = e.get("widgets").and_then(|w| w.as_array())
                .cloned().unwrap_or_default();
            // Native-only metadata (hide_header + dialogs) can travel as a
            // `__native_meta` item in widgets, so hosts that filter unknown
            // manifest keys still deliver it; top-level fields win too.
            let meta = raw_widgets.iter().find(|w| {
                w.get("type").and_then(|t| t.as_str()) == Some("__native_meta")
            }).cloned();
            // A `__native_meta.native_widgets` array is the native-only layout
            // tree: the shared `widgets` list stays web-compatible while native
            // renders its own declarative tree. An empty array is a packaging
            // stub, not a layout: fall back to the shared tree.
            let native_list = meta.as_ref()
                .and_then(|m| m.get("native_widgets"))
                .and_then(|x| x.as_array())
                .filter(|a| !a.is_empty()).cloned();
            let mut widgets: Vec<WidgetDef> = match native_list {
                Some(ref list) => list.iter().map(parse_widget).collect(),
                None => raw_widgets.iter()
                    .filter(|w| {
                        w.get("type").and_then(|t| t.as_str()) != Some("__native_meta")
                    })
                    .map(parse_widget).collect(),
            };
            // `__native_meta.native_insert_after`: native-only widgets placed
            // right after a named widget of the shared tree, so a small native
            // extra does not force duplicating the whole layout (which is
            // what `native_widgets` does: it replaces the shared list).
            if native_list.is_none() {
                if let Some(ins) = meta.as_ref()
                    .and_then(|m| m.get("native_insert_after"))
                    .and_then(|x| x.as_object()) {
                    for (anchor, list) in ins {
                        if let Some(arr) = list.as_array() {
                            let extra: Vec<WidgetDef> = arr.iter()
                                .map(parse_widget).collect();
                            insert_after(&mut widgets, anchor, &extra);
                        }
                    }
                }
            }
            let mut dialogs = parse_dialogs(e.get("dialogs"));
            if let Some(m) = &meta {
                for (k, v) in parse_dialogs(m.get("dialogs")) {
                    dialogs.entry(k).or_insert(v);
                }
            }
            let header_widgets: Vec<WidgetDef> = e.get("header_widgets")
                .and_then(|x| x.as_array())
                .or_else(|| meta.as_ref()
                    .and_then(|m| m.get("header_widgets"))
                    .and_then(|x| x.as_array()))
                .map(|list| list.iter().map(parse_widget).collect())
                .unwrap_or_default();
            let hide_header = e.get("hide_header").and_then(|v| v.as_bool())
                .or_else(|| meta.as_ref().and_then(|m| m.get("hide_header"))
                    .and_then(|v| v.as_bool()))
                .unwrap_or(false);
            let full_bleed = e.get("full_bleed").and_then(|v| v.as_bool())
                .or_else(|| meta.as_ref().and_then(|m| m.get("full_bleed"))
                    .and_then(|v| v.as_bool()))
                .unwrap_or(false);
            out.push(Extension {
                id: id.clone(),
                name: e.get("name").and_then(|n| n.as_str())
                    .unwrap_or(id).to_string(),
                version: str_of(e, "version"),
                author: str_of(e, "author"),
                category: e.get("category").and_then(|n| n.as_str())
                    .unwrap_or("general").to_string(),
                icon: str_of(e, "icon"),
                description: str_of(e, "description"),
                widgets,
                dialogs,
                menu_items: e.get("menu_items").and_then(|m| m.as_array())
                    .map(|list| list.iter()
                        .filter(|m| !str_of(m, "action").is_empty())
                        .map(|m| MenuItem {
                            label: m.get("label").and_then(|l| l.as_str())
                                .map(|l| l.to_string())
                                .unwrap_or_else(|| str_of(m, "action")),
                            action: str_of(m, "action"),
                        }).collect()).unwrap_or_default(),
                refresh_interval_ms: e.get("refresh_interval")
                    .and_then(|n| n.as_u64()).unwrap_or(5000),
                realtime: e.get("realtime").and_then(|n| n.as_bool())
                    .unwrap_or(false),
                pending: e.get("pending").and_then(|n| n.as_bool()).unwrap_or(false),
                disabled: e.get("disabled").and_then(|n| n.as_bool()).unwrap_or(false),
                load_error: e.get("loadError").and_then(|n| n.as_str())
                    .map(|s| s.to_string()),
                has_custom_ui: match e.get("js_modules") {
                    Some(Value::Array(modules)) => !modules.is_empty(),
                    Some(Value::String(module)) => !module.is_empty(),
                    _ => false,
                },
                consent_granted: e.get("consent_granted")
                    .and_then(|n| n.as_bool()).unwrap_or(false),
                permission_level: e.get("permissions")
                    .and_then(|p| p.get("level"))
                    .and_then(|n| n.as_i64()).unwrap_or(-1),
                permission_name: e.get("permissions")
                    .and_then(|p| p.get("level_name"))
                    .and_then(|n| n.as_str()).unwrap_or("").to_string(),
                grid_w: e.get("grid_size").and_then(|g| g.get("w"))
                    .and_then(|n| n.as_u64()).unwrap_or(2) as usize,
                grid_h: e.get("grid_size").and_then(|g| g.get("h"))
                    .and_then(|n| n.as_u64()).unwrap_or(2) as usize,
                hide_header,
                full_bleed,
                header_widgets,
                overlayable: e.get("overlayable")
                    .and_then(|n| n.as_bool()).unwrap_or(false),
            });
        }
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

pub fn parse_marketplace(v: &Value) -> Vec<MarketItem> {
    let mut out = Vec::new();
    if let Some(list) = v.get("extensions").and_then(|e| e.as_array()) {
        for e in list {
            let Some(id) = e.get("id").and_then(|i| i.as_str()) else { continue };
            out.push(MarketItem {
                id: id.to_string(),
                name: e.get("name").and_then(|n| n.as_str())
                    .unwrap_or(id).to_string(),
                description: e.get("description").and_then(|n| n.as_str())
                    .unwrap_or("").to_string(),
                version: e.get("version").and_then(|n| n.as_str())
                    .unwrap_or("").to_string(),
                author: e.get("author").and_then(|n| n.as_str())
                    .unwrap_or("").to_string(),
                category: e.get("category").and_then(|n| n.as_str())
                    .unwrap_or("general").to_string(),
                platform_compatible: e.get("platform_compatible")
                    .and_then(|n| n.as_bool()).unwrap_or(true),
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_scenes_one_based_to_zero_based() {
        let v = json!({"active":"scene_2","scenes":{
            "default":{"name":"Main","label":"home","cols":12,"rows":6,
                "widgets":{"alpha":{"col":1,"row":1,"w":5,"h":4,"hidden":false}}},
            "scene_2":{"name":"Dev","label":"terminal","cols":12,"rows":6,
                "widgets":{"sample_ext":{"col":5,"row":6,"w":2,"h":1}}}}});
        let (scenes, active) = parse_scenes(&v);
        assert_eq!(active, "scene_2");
        assert_eq!(scenes[0].id, "default");
        assert_eq!(scenes[0].widgets[0].1.col, 0);
        assert_eq!(scenes[1].widgets[0].1, WidgetPos {
            col: 4, row: 5, w: 2, h: 1, hidden: false });
    }

    #[test]
    fn active_falls_back_when_missing() {
        let v = json!({"active":"nope","scenes":{
            "default":{"name":"Main","widgets":{}}}});
        let (_, active) = parse_scenes(&v);
        assert_eq!(active, "default");
    }

    #[test]
    fn parses_nested_layout_children_and_style() {
        let ext = parse_extensions(&json!({
            "demo_layout":{"name":"Demo Layout","widgets":[
                {"id":"root","type":"column","style":{"gap":8,"padding":"10px"},
                 "children":[
                    {"id":"head","type":"row","style":{"height":32,"justify":"space-between"},
                     "children":[
                        {"id":"title","type":"heading","label":"Demo"},
                        {"id":"go","type":"button","label":"Go","action":"run"}
                     ]},
                    {"id":"body","type":"grid","style":{"columns":2,"gap":6,"grow":1},
                     "children":[
                        {"id":"a","type":"text","label":"A","action":"get_a"},
                        {"id":"b","type":"badge","label":"B","action":"get_b"}
                     ]}
                 ]}
            ]}}));
        assert_eq!(ext.len(), 1);
        let root = &ext[0].widgets[0];
        assert_eq!(root.kind, "column");
        assert_eq!(root.children.len(), 2);
        assert_eq!(root.style["gap"], 8);
        let head = &root.children[0];
        assert_eq!(head.children.len(), 2);
        assert_eq!(head.children[0].kind, "heading");
        assert_eq!(head.children[1].action, "run");
        assert_eq!(root.children[1].style["columns"], 2);
    }

    #[test]
    fn parses_extensions_and_marketplace() {
        let ext = parse_extensions(&json!({
            "sample_ext":{"name":"Sample Ext","version":"1.1",
                "author":"RoftCore","category":"fun","pending":true,
                "icon":"circle","description":"Sample data",
                "refresh_interval":0,
                "widgets":[{"id":"fortune","type":"text","label":"",
                             "action":"get_value"}],
                "menu_items":[{"label":"New value",
                                "action":"get_value"}]}}));
        assert_eq!(ext.len(), 1);
        assert!(ext[0].pending);
        assert_eq!(ext[0].icon, "circle");
        assert_eq!(ext[0].description, "Sample data");
        assert_eq!(ext[0].refresh_interval_ms, 0);
        assert_eq!(ext[0].widgets[0].action, "get_value");
        assert_eq!(ext[0].menu_items[0].label, "New value");
        let mkt = parse_marketplace(&json!({"extensions":[
            {"id":"alpha","name":"Sample App","version":"3.1",
             "description":"Tool","platform_compatible":false},
            {"name":"no id, skipped"}]}));
        assert_eq!(mkt.len(), 1);
        assert!(!mkt[0].platform_compatible);
    }

    #[test]
    fn parses_native_meta_dialogs_and_hide_header() {
        let v = json!({"ext_x": {
            "name": "Ext X", "widgets": [
                {"id": "__native_meta", "type": "__native_meta",
                 "hide_header": true,
                 "dialogs": {"settings": {"title": "Settings",
                    "width": 340, "height": 220,
                    "widgets": [{"id": "root", "type": "column",
                                 "children": [{"id": "c", "type": "choice",
                                    "options": ["a", "b"], "default": "b"}]}]}}},
                {"id": "root", "type": "column", "children": []}
            ]}});
        let ex = parse_extensions(&v);
        assert_eq!(ex[0].widgets.len(), 1);
        assert_eq!(ex[0].widgets[0].kind, "column");
        assert!(ex[0].hide_header);
        let d = ex[0].dialogs.get("settings").unwrap();
        assert_eq!(d.title, "Settings");
        assert_eq!(d.widgets.len(), 1);
        assert_eq!(d.widgets[0].children[0].options.len(), 2);
        assert_eq!(d.widgets[0].children[0].default_value, "b");
    }

    #[test]
    fn native_insert_after_appends_to_shared_tree() {
        let v = json!({
            "ext_y": {"name": "Ext Y", "widgets": [
                {"id": "__native_meta", "type": "__native_meta",
                 "native_insert_after": {"bar": [
                    {"id": "queue", "type": "row", "children": [
                        {"id": "q_dot", "type": "dot"}]}]}},
                {"id": "root", "type": "column", "children": [
                    {"id": "top", "type": "row"},
                    {"id": "bar", "type": "row"},
                    {"id": "tail", "type": "row"}]}
            ]},
            "ext_z": {"name": "Ext Z", "widgets": [
                {"id": "__native_meta", "type": "__native_meta",
                 "native_insert_after": {"missing": [
                    {"id": "nope", "type": "row"}]}},
                {"id": "root", "type": "column", "children": [
                    {"id": "only", "type": "row"}]}
            ]}});
        let ex = parse_extensions(&v);
        let by_id = |id: &str| ex.iter().find(|e| e.id == id).unwrap();
        let y = by_id("ext_y");
        let ids: Vec<&str> = y.widgets[0].children.iter()
            .map(|w| w.id.as_str()).collect();
        assert_eq!(ids, ["top", "bar", "queue", "tail"]);
        assert_eq!(y.widgets[0].children[2].children[0].kind, "dot");
        // Unknown anchor: nothing inserted, no panic.
        let z = by_id("ext_z");
        assert_eq!(z.widgets[0].children.len(), 1);
        assert_eq!(z.widgets[0].children[0].id, "only");
    }

    #[test]
    fn empty_native_widgets_falls_back_to_shared_tree() {
        let v = json!({
            "ext_s": {"name": "Ext S", "widgets": [
                {"id": "__native_meta", "type": "__native_meta",
                 "native_widgets": []},
                {"id": "root", "type": "column", "children": [
                    {"id": "only", "type": "row"}]}
            ]}});
        let ex = parse_extensions(&v);
        assert_eq!(ex[0].widgets.len(), 1);
        assert_eq!(ex[0].widgets[0].kind, "column");
        assert_eq!(ex[0].widgets[0].children[0].id, "only");
    }

    #[test]
    fn parses_custom_ui_consent_and_permissions() {
        let ext = parse_extensions(&json!({
            "with_ui":{"name":"With UI",
                "js_modules":["static/main.js"],
                "consent_granted":true,
                "permissions":{"level":4,"level_name":"system"}},
            "plain":{"name":"Plain","js_modules":[],
                "permissions":{"level":-1,"level_name":"unknown"}},
            "bare":{"name":"Bare"}}));
        let by_id = |id: &str| ext.iter().find(|e| e.id == id).unwrap();
        let with_ui = by_id("with_ui");
        assert!(with_ui.has_custom_ui);
        assert!(with_ui.consent_granted);
        assert_eq!(with_ui.permission_level, 4);
        assert_eq!(with_ui.permission_name, "system");
        let plain = by_id("plain");
        assert!(!plain.has_custom_ui);
        assert!(!plain.consent_granted);
        assert_eq!(plain.permission_level, -1);
        assert_eq!(plain.permission_name, "unknown");
        // Fields absent entirely: safe defaults, level -1.
        let bare = by_id("bare");
        assert!(!bare.has_custom_ui);
        assert!(!bare.consent_granted);
        assert_eq!(bare.permission_level, -1);
        assert_eq!(bare.permission_name, "");
    }

    #[test]
    fn query_escape_encodes_reserved_chars() {
        assert_eq!(
            query_escape("https://example.com/list.json?a=1&b=two words+x"),
            "https%3A%2F%2Fexample.com%2Flist.json%3Fa%3D1%26b%3Dtwo%20words%2Bx");
        // Unreserved characters pass through untouched (path ids too).
        assert_eq!(query_escape("RoftCore-1.0_x~y"), "RoftCore-1.0_x~y");
        assert_eq!(url_escape("a/b?c"), "a%2Fb%3Fc");
    }

    #[test]
    fn multipart_body_carries_zip_and_boundary() {
        let zip: &[u8] = b"PK\x03\x04\x00\xffbinary\r\n--not-a-boundary";
        let body = multipart_body("BOUNDARY", "my ext.zip", zip);
        let text = String::from_utf8_lossy(&body);
        assert!(text.starts_with(
            "--BOUNDARY\r\nContent-Disposition: form-data; \
             name=\"extension\"; filename=\"my ext.zip\"\r\n\
             Content-Type: application/zip\r\n\r\n"));
        assert!(text.ends_with("\r\n--BOUNDARY--\r\n"));
        // Binary payload survives byte-for-byte between the headers.
        let start = body.windows(4).position(|w| w == b"PK\x03\x04").unwrap();
        assert_eq!(&body[start..start + zip.len()], zip);
        // A hostile filename cannot break out of the header.
        let body = multipart_body("B", "a\"\r\nInjected: x.zip", b"");
        let text = String::from_utf8_lossy(&body);
        assert!(text.contains("filename=\"a___Injected: x.zip\""));
        assert!(!text.contains("\r\nInjected:"));
        assert!(!multipart_boundary().is_empty());
    }

    #[test]
    fn checked_rejects_error_payloads() {
        assert!(checked(200, json!({"ok": true})).is_ok());
        assert_eq!(checked(200, json!({"error": "nope"})).unwrap_err(),
                   "nope");
        assert_eq!(checked(500, json!({"error": "boom"})).unwrap_err(),
                   "boom");
        assert_eq!(checked(404, json!({})).unwrap_err(),
                   "host answered HTTP 404");
        assert_eq!(error_from_bytes(br#"{"error":"bad zip"}"#, 400),
                   "bad zip");
        assert_eq!(error_from_bytes(b"PK\x03\x04", 500),
                   "host answered HTTP 500");
    }

    #[test]
    fn parses_button_label_segments() {
        let ext = parse_extensions(&json!({
            "demo":{"name":"Demo","widgets":[
                {"id":"open","type":"button",
                 "label":"Open palette Alt+Space Ctrl+K",
                 "label_segments":[
                    {"text":"Open palette"},
                    {"text":"Alt+Space","style":{"bg":"rgba(0,0,0,.4)",
                        "border":"1px solid rgba(255,255,255,.2)",
                        "radius":3,"padding":"1px 5px","font_size":10}},
                    {"text":"Ctrl+K","style":{"bg":"rgba(0,0,0,.4)"}}]}
            ]}}));
        let btn = &ext[0].widgets[0];
        assert_eq!(btn.label_segments.len(), 3);
        assert_eq!(btn.label_segments[1].0, "Alt+Space");
        assert_eq!(btn.label_segments[1].1["font_size"], 10);
    }

    #[test]
    fn parses_chained_then_action() {
        let ext = parse_extensions(&json!({
            "demo":{"name":"Demo","widgets":[
                {"id":"ocr","type":"button","action":"save_capture",
                 "then_action":"ocr_capture",
                 "then_data":{"id":"{id}","copy":true},
                 "then_toast":""},
                {"id":"save","type":"button","action":"save_capture"}
            ]}}));
        let ocr = &ext[0].widgets[0];
        assert_eq!(ocr.then_action, "ocr_capture");
        assert_eq!(ocr.then_data["copy"], json!(true));
        // Present-but-empty toast (web toasts nothing) stays
        // distinct from an absent one (default result toast).
        assert_eq!(ocr.then_toast.as_deref(), Some(""));
        assert_eq!(ext[0].widgets[1].then_toast, None);
    }

    #[test]
    fn parses_http_and_chunked() {
        let (s, b) = parse_http(
            b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{}").unwrap();
        assert_eq!((s, b.as_str()), (200, "{}"));
        let (s, b) = parse_http(
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n\
              5\r\nhello\r\n6\r\n world\r\n0\r\n\r\n").unwrap();
        assert_eq!((s, b.as_str()), (200, "hello world"));
        // Binary bodies (scene images) survive chunked decoding intact.
        let (s, b) = parse_http_bytes(
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n\
              4\r\n\x89PNG\r\n0\r\n\r\n").unwrap();
        assert_eq!((s, b.as_slice()), (200, b"\x89PNG".as_slice()));
    }
}
