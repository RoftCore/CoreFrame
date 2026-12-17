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
//!   GET  /api/extension/<id>/<action>                 coreframe/routes/api/actions.py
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

#[derive(Clone, Debug)]
pub struct Extension {
    pub id: String,
    pub name: String,
    pub version: String,
    pub author: String,
    pub category: String,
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
        let (status, text) = parse_http(&raw)?;
        if status == 403 && auth {
            // Token rotated (host restarted): refetch once.
            self.token = None;
            return self.request(method, path, body, auth);
        }
        let value = serde_json::from_str(&text)
            .unwrap_or_else(|_| json!({ "raw": text }));
        Ok((status, value))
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
        let path = format!("/api/extension/{}/{}",
                           url_escape(ext_id), url_escape(action));
        let v = self.get(&path)?;
        Ok(v.get("value").cloned().unwrap_or(v))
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
pub fn parse_http(raw: &[u8]) -> Result<(u16, String), String> {
    let text = String::from_utf8_lossy(raw);
    let split = text.find("\r\n\r\n").ok_or("malformed HTTP response")?;
    let (head, body) = text.split_at(split);
    let body = &body[4..];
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
        Ok((status, body.to_string()))
    }
}

fn decode_chunked(body: &str) -> String {
    let mut out = String::new();
    let mut rest = body;
    loop {
        let Some(nl) = rest.find("\r\n") else { break };
        let size = usize::from_str_radix(rest[..nl].trim(), 16).unwrap_or(0);
        if size == 0 { break; }
        let start = nl + 2;
        let end = (start + size).min(rest.len());
        out.push_str(&rest[start..end]);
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

pub fn parse_extensions(v: &Value) -> Vec<Extension> {
    let mut out = Vec::new();
    if let Some(obj) = v.as_object() {
        for (id, e) in obj {
            out.push(Extension {
                id: id.clone(),
                name: e.get("name").and_then(|n| n.as_str())
                    .unwrap_or(id).to_string(),
                version: e.get("version").and_then(|n| n.as_str())
                    .unwrap_or("").to_string(),
                author: e.get("author").and_then(|n| n.as_str())
                    .unwrap_or("").to_string(),
                category: e.get("category").and_then(|n| n.as_str())
                    .unwrap_or("general").to_string(),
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
                "author":"RoftCore","category":"fun","pending":true}}));
        assert_eq!(ext.len(), 1);
        assert!(ext[0].pending);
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
    }
}
