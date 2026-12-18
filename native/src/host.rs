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
//! Every /api/* call except health/token needs header X-CoreFrame-Token
//! (auth.py check_token), fetched from /api/token like the web shell and
//! the host hotkey do. Plain HTTP/1.1 over TcpStream: the host is local,
//! so no TLS stack and no HTTP crate are needed.

use serde_json::{json, Value};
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
    pub kind: String,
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
    /// Dropdown trigger icon / position (top-right default; the native
    /// card paints the trigger in-flow, position kept for parity data).
    pub icon: String,
    #[allow(dead_code)]
    pub position: String,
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
    pub menu_items: Vec<MenuItem>,
    /// Manifest polling cadence; 0 = fetch once, no polling.
    pub refresh_interval_ms: u64,
    pub realtime: bool,
    pub pending: bool,
    pub disabled: bool,
    pub load_error: Option<String>,
    pub grid_w: usize,
    pub grid_h: usize,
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
}

impl HostClient {
    pub fn new(host: String, port: u16) -> Self {
        HostClient { host, port, token: None }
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
        if auth && self.token.is_none() {
            let (_, v) = self.request("GET", "/api/token", None, false)?;
            self.token = v.get("token").and_then(|t| t.as_str())
                .map(|s| s.to_string());
            if self.token.is_none() {
                return Err("host did not return a token".into());
            }
        }
        let payload = body.map(|b| b.to_string()).unwrap_or_default();
        let mut req = format!(
            "{method} {path} HTTP/1.1\r\nHost: {}:{}\r\nConnection: close\r\n",
            self.host, self.port);
        if auth {
            if let Some(t) = &self.token {
                req += &format!("X-CoreFrame-Token: {t}\r\n");
            }
        }
        if body.is_some() {
            req += "Content-Type: application/json\r\n";
        }
        req += &format!("Content-Length: {}\r\n\r\n{}", payload.len(), payload);

        let addr = format!("{}:{}", self.host, self.port);
        let mut stream = TcpStream::connect(&addr)
            .map_err(|e| format!("connect {addr}: {e}"))?;
        stream.set_read_timeout(Some(Duration::from_secs(15))).ok();
        stream.set_write_timeout(Some(Duration::from_secs(5))).ok();
        stream.write_all(req.as_bytes()).map_err(|e| e.to_string())?;
        let mut raw = Vec::new();
        stream.read_to_end(&mut raw).map_err(|e| e.to_string())?;
        let (status, bytes) = parse_http_bytes(&raw)?;
        if status == 403 && auth {
            // Token rotated (host restarted): refetch once.
            self.token = None;
            return self.request_bytes(method, path, body, auth);
        }
        Ok((status, bytes))
    }

    fn get(&mut self, path: &str) -> Result<Value, String> {
        let (status, v) = self.request("GET", path, None, true)?;
        if status >= 400 {
            return Err(error_of(&v, status));
        }
        Ok(v)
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
        if !path.starts_with("/api/") {
            return Err(format!("refusing non-API image path {path}"));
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
}

fn error_of(v: &Value, status: u16) -> String {
    v.get("error").and_then(|e| e.as_str())
        .map(|s| s.to_string())
        .unwrap_or_else(|| format!("host answered HTTP {status}"))
}

fn url_escape(s: &str) -> String {
    s.bytes().map(|b| match b {
        b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' =>
            (b as char).to_string(),
        _ => format!("%{b:02X}"),
    }).collect()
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
        icon: w.get("icon").and_then(|i| i.as_str())
            .unwrap_or("settings").to_string(),
        position: w.get("position").and_then(|i| i.as_str())
            .unwrap_or("top-right").to_string(),
    }
}

pub fn parse_extensions(v: &Value) -> Vec<Extension> {
    let mut out = Vec::new();
    if let Some(obj) = v.as_object() {
        for (id, e) in obj {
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
                widgets: e.get("widgets").and_then(|w| w.as_array())
                    .map(|list| list.iter().map(parse_widget).collect())
                    .unwrap_or_default(),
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
                grid_w: e.get("grid_size").and_then(|g| g.get("w"))
                    .and_then(|n| n.as_u64()).unwrap_or(2) as usize,
                grid_h: e.get("grid_size").and_then(|g| g.get("h"))
                    .and_then(|n| n.as_u64()).unwrap_or(2) as usize,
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
                "widgets":{"console":{"col":1,"row":1,"w":5,"h":4,"hidden":false}}},
            "scene_2":{"name":"Dev","label":"terminal","cols":12,"rows":6,
                "widgets":{"fortune_cookie":{"col":5,"row":6,"w":2,"h":1}}}}});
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
    fn parses_extensions_and_marketplace() {
        let ext = parse_extensions(&json!({
            "fortune_cookie":{"name":"Fortune Cookie","version":"1.1",
                "author":"RoftCore","category":"fun","pending":true,
                "icon":"circle","description":"Random fortunes",
                "refresh_interval":0,
                "widgets":[{"id":"fortune","type":"text","label":"",
                             "action":"get_fortune"}],
                "menu_items":[{"label":"New fortune",
                                "action":"get_fortune"}]}}));
        assert_eq!(ext.len(), 1);
        assert!(ext[0].pending);
        assert_eq!(ext[0].icon, "circle");
        assert_eq!(ext[0].description, "Random fortunes");
        assert_eq!(ext[0].refresh_interval_ms, 0);
        assert_eq!(ext[0].widgets[0].action, "get_fortune");
        assert_eq!(ext[0].menu_items[0].label, "New fortune");
        let mkt = parse_marketplace(&json!({"extensions":[
            {"id":"console","name":"Console","version":"3.1",
             "description":"PTY","platform_compatible":false},
            {"name":"no id, skipped"}]}));
        assert_eq!(mkt.len(), 1);
        assert!(!mkt[0].platform_compatible);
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
