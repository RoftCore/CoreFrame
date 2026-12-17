let _COREFRAME_TOKEN = null;
async function ensureToken() {
  if (!_COREFRAME_TOKEN) {
    try {
      const res = await fetch('/api/token');
      const data = await res.json();
      _COREFRAME_TOKEN = data.token;
    } catch {}
  }
}

async function apiFetch(url, options = {}) {
  await ensureToken();
  try {
    var headers = {};
    if (options.headers && typeof options.headers === 'object') {
      for (var key in options.headers) headers[key] = options.headers[key];
    }
    if (_COREFRAME_TOKEN) headers['X-CoreFrame-Token'] = _COREFRAME_TOKEN;
    if (typeof options.body === 'string' && !headers['Content-Type']) {
      headers['Content-Type'] = 'application/json';
    }
    delete options.headers;
    var timeout = (options && options.timeout) || 90000;
    const controller = new AbortController();
    var timeoutId = setTimeout(function () { controller.abort(); }, timeout);
    var res;
    try {
      res = await fetch(url, { ...options, headers, signal: controller.signal });
    } finally {
      clearTimeout(timeoutId);
    }
    if (!res) return { error: 'Request timed out' };
    if (!res.ok) {
      const errBody = await res.json().catch(function () { return {}; });
      throw new Error(errBody.error || `HTTP ${res.status}`);
    }
    return await res.json();
  } catch (err) {
    var msg = err.name === 'AbortError' ? 'Request timed out' : err.message;
    console.error(`[API] ${url}: ${msg}`);
    return { error: msg };
  }
}

// Renderer leases: a suspended renderer runs no JS and stops its audio (pitfall 50).
// An extension that is genuinely working - playing, streaming, converting - holds a
// lease, and the host parks the window only when no lease and no audio remain.
const CF_LEASE_TTL_MS = 600000;   // host backstop if the page never releases
const CF_LEASE_RENEW_MS = 60000;
const CF_LEASE_TOUCH_MS = 30000;  // re-claiming this soon is local bookkeeping, no request
const _cfLeases = {};
let _cfLeaseTimer = null;

function _cfLeasePost(leaseId, ttlMs, reason) {
  return apiFetch('/api/window/keepalive', {
    method: 'POST',
    body: JSON.stringify({ id: leaseId, ttl: Math.round(ttlMs / 1000), reason: reason || '' })
  });
}

function cfKeepAlive(leaseId, ttlMs, reason) {
  if (!leaseId) return;
  const ttl = ttlMs || CF_LEASE_TTL_MS;
  const prev = _cfLeases[leaseId];
  if (prev) {
    prev.reason = reason || prev.reason;
    prev.at = Date.now();
    if (ttl === prev.ttl) return;   // same lease, still covered by the host's deadline
    prev.ttl = ttl;
  } else {
    _cfLeases[leaseId] = { ttl: ttl, reason: reason || '', at: Date.now() };
  }
  _cfLeasePost(leaseId, ttl, reason);
  if (!_cfLeaseTimer) _cfLeaseTimer = setInterval(_cfLeaseRenew, CF_LEASE_RENEW_MS);
}

function cfReleaseKeepAlive(leaseId) {
  if (!leaseId || !_cfLeases[leaseId]) return;
  delete _cfLeases[leaseId];
  _cfLeasePost(leaseId, 0);
  if (!Object.keys(_cfLeases).length && _cfLeaseTimer) {
    clearInterval(_cfLeaseTimer);
    _cfLeaseTimer = null;
  }
}

function _cfLeaseRenew() {
  for (const id in _cfLeases) _cfLeasePost(id, _cfLeases[id].ttl, _cfLeases[id].reason);
}

function cfLeases() {
  return Object.keys(_cfLeases);
}

// Scene-freeze leases: the same idea as the renderer, but for a process tree.
function cfKeepActive(extId, ttlMs, reason) {
  var body = { reason: reason || '' };
  if (ttlMs) body.ttl = Math.round(ttlMs / 1000);
  else body.pinned = true;
  return apiFetch('/api/extensions/' + encodeURIComponent(extId) + '/active', {
    method: 'POST', body: JSON.stringify(body)
  });
}

function cfReleaseActive(extId) {
  return apiFetch('/api/extensions/' + encodeURIComponent(extId) + '/active', {
    method: 'POST', body: JSON.stringify({ pinned: false })
  });
}

// Convenience for extensions: hold a scene lease while any of their work keys is
// active and release it when the last one ends. extId: the extension id; key: a
// name for the work source (audio, download, sync...). Safe to call from a poll
// loop: the lease is renewed at a third of the TTL, and an extension that dies
// without releasing simply lets the TTL expire.
const _cfWorkLeases = {};
function cfSceneLease(extId, key, working, ttlMs, reason) {
  if (typeof cfKeepActive !== "function" || !extId) return;
  const st = _cfWorkLeases[extId] || (_cfWorkLeases[extId] = { keys: {}, at: 0 });
  const k = key || 'default';
  if (working) st.keys[k] = true;
  else delete st.keys[k];
  const any = Object.keys(st.keys).length > 0;
  const ttl = ttlMs || 120000;
  const now = Date.now();
  if (any) {
    if (st.at && now - st.at < ttl / 3) return;
    st.at = now;
    return cfKeepActive(extId, ttl, reason || 'working');
  }
  if (st.at) {
    st.at = 0;
    return cfReleaseActive(extId);
  }
}

function formatBytes(bytes) {
  if (!bytes || bytes === 0) return '0 B';
  const units = ['B', 'KB', 'MB', 'GB', 'TB'];
  const i = Math.floor(Math.log(bytes) / Math.log(1024));
  return (bytes / Math.pow(1024, i)).toFixed(1) + ' ' + units[i];
}

function formatPercent(value) {
  if (value === undefined || value === null) return '--';
  return value.toFixed(1) + '%';
}

function formatTemp(value) {
  if (value === undefined || value === null) return '--';
  return value.toFixed(0) + '°C';
}

function escapeHtml(text) {
  if (text === undefined || text === null) return '';
  const div = document.createElement('div');
  div.textContent = String(text);
  return div.innerHTML;
}

function cfCompareVersions(a, b) {
  const pa = String(a || '0').split(/[.\-+]/).map(function (x) { return parseInt(x, 10) || 0; });
  const pb = String(b || '0').split(/[.\-+]/).map(function (x) { return parseInt(x, 10) || 0; });
  const len = Math.max(pa.length, pb.length);
  for (let i = 0; i < len; i++) {
    const na = pa[i] || 0;
    const nb = pb[i] || 0;
    if (na !== nb) return na > nb ? 1 : -1;
  }
  return 0;
}

function getProcessIcon(name) {
  const n = (name || '').toLowerCase();
  if (/chrome|edge|firefox|opera|safari|brave|vivaldi|msedge|iexplore|navigator/.test(n)) return '🌐';
  if (/code|cursor|windsurf|sublime|atom|notepad\+\+|notepad|textedit|gedit|vim|nvim|nano/.test(n)) return '📝';
  if (/terminal|cmd|powershell|gitbash|wsl|bash|zsh|sh\.exe|conhost|windowsterminal/.test(n)) return '💻';
  if (/spotify|music|wmplayer|itunes|audacity/.test(n)) return '🎵';
  if (/discord|slack|telegram|whatsapp|signal|messenger|wechat|teams|thunderbird|outlook/.test(n)) return '💬';
  if (/vlc|mpv|mplayer|wmplayer|potplayer|plex/.test(n)) return '🎬';
  if (/steam|epic|battlenet|origin|uplay|gog|game|unity|ue4|unreal/.test(n)) return '🎮';
  if (/winword|excel|powerpoint|word|excel|ppt|onenote|office|libreoffice|acrobat|pdf|acrord/.test(n)) return '📄';
  if (/explorer|finder|nautilus|thunar|dolphin|totalcmd|filezilla/.test(n)) return '📁';
  if (/python|node|java|javaw|dotnet|go|rustc|gcc|clang|make|cmake|gradle|mvn|rake/.test(n)) return '⚙️';
  if (/mysqld|postgres|mongod|redis|sqlservr|oracle|mariadb/.test(n)) return '🗄️';
  if (/nginx|apache|httpd|iis|tomcat|jenkins|docker|containerd/.test(n)) return '🌍';
  if (/sshd|ssh|putty|kitty|winscp|bitvise/.test(n)) return '🔐';
  if (/photoshop|illustrator|figma|gimp|blender|paint|mspaint|coreldraw|affinity|sketchup/.test(n)) return '🎨';
  if (/system|kernel|svchost|services|lsass|wininit|systemd|init|kthreadd|kworker|kern/.test(n)) return '⚡';
  if (/sleep|idle|suspended|stopped|parked/.test(n)) return '💤';
  return '⚪';
}

// One feather.replace() per task: calling it per card made the boot O(n²) (pitfall 54).
let _cfFeatherQueued = false;
function cfFeatherReplace() {
  if (_cfFeatherQueued) return;
  _cfFeatherQueued = true;
  setTimeout(function () {
    _cfFeatherQueued = false;
    if (typeof feather === 'undefined') return;
    try { feather.replace(); } catch (e) {}
  }, 0);
}

// Decode extension images async; never lazy, or a canvas that draws one stays blank (pitfall 54).
function cfAsyncImages(root) {
  if (!root || !root.querySelectorAll) return;
  const imgs = root.querySelectorAll('img:not([decoding])');
  for (let i = 0; i < imgs.length; i++) imgs[i].decoding = 'async';
}

function clockTick() {
  const now = new Date();
  const h = String(now.getHours()).padStart(2, '0');
  const m = String(now.getMinutes()).padStart(2, '0');
  const s = String(now.getSeconds()).padStart(2, '0');
  var el = document.getElementById('header-clock');
  var txt = `${h}:${m}:${s}`;
  if (el && el.textContent !== txt) el.textContent = txt;
}

// ── Renderer bridge for engines without pywebview (Servo) ─────────────
// CoreFrame never calls an engine's JS bridge for window operations: focus,
// minimize and windowed/frameless/fullscreen always go to the host over HTTP.
// The host maps them to the native window whatever renders the UI (pywebview on
// WebView2/Linux, cfview or the servoshell shell for Servo).
function cfFocusWindow() {
  return apiFetch('/api/window/focus', { method: 'POST' }).catch(function () { return null; });
}
function cfMinimizeWindow() {
  return apiFetch('/api/window/minimize', { method: 'POST' }).catch(function () { return null; });
}
function cfSetWindowMode(mode) {
  return apiFetch('/api/window/mode', {
    method: 'POST', body: JSON.stringify({ mode: mode })
  }).then(function (res) {
    return !!(res && res.ok && res.applied !== false);
  }).catch(function () { return null; });
}
// Extensions may still probe a pywebview-shaped bridge; keep one backed by the
// HTTP API so the same three calls work on every engine.
if (!window.pywebview && typeof apiFetch === 'function') {
  window.pywebview = {
    api: {
      focus_window: cfFocusWindow,
      minimize_window: cfMinimizeWindow,
      set_window_mode: function (mode) {
        return cfSetWindowMode(mode).then(function (applied) { return applied === true; });
      }
    }
  };
}

// Servo: the engine is known once /api/engine answers. The page reports its
// viewport (and an inert focus point) so the legacy servoshell shell can
// measure and clip its chrome; with cfview the report is harmless. The frontend
// never asks for document fullscreen.
if (window.__cfEngine === undefined) {
  apiFetch('/api/engine').then(function (info) {
    if (!info || info.active !== 'servo') return;
    window.__cfEngine = 'servo';
    function reportMetrics() {
      function focusPoint() {
        try {
          var el = document.querySelector('.topbar-brand');
          if (el) {
            var r = el.getBoundingClientRect();
            return { x: Math.round(r.left + r.width / 2), y: Math.round(r.top + r.height / 2) };
          }
        } catch (e) {}
        return { x: 8, y: 8 };
      }
      apiFetch('/api/window/metrics', {
        method: 'POST',
        body: JSON.stringify({
          innerHeight: window.innerHeight,
          innerWidth: window.innerWidth,
          dpr: window.devicePixelRatio || 1,
          focusPoint: focusPoint()
        })
      }).catch(function () {});
    }
    reportMetrics();
    window.addEventListener('resize', function () { setTimeout(reportMetrics, 60); });
  }).catch(function () {});
}

// ── Inline SVG paint for Servo ────────────────────────────────────────────
// Servo 0.9 rasterizes inline SVG separately and does not apply CSS-only
// paint (class rules such as .feather stroke, .ic-conn-line stroke, .rz-outline
// fill, or stroke="currentColor" resolved through the CSS color) to the
// shapes, so icons and connector arrows fall back to black or disappear. Read
// the computed style of every shape and stamp fill / stroke / stroke-width /
// stroke-dasharray as presentation attributes on the element; CSS still wins
// in the computed style, so hover/selection changes are re-stamped on the
// next pass. Stamping the shapes alone is not enough: Servo rasterizes the
// SVG once and changing presentation attributes on child shapes does not
// invalidate that raster (verified 2026-12-16: static icons stayed black
// with correct attributes), while touching an attribute on the root <svg>
// does. So every SVG whose shapes changed gets its root touched once. Runs
// after every feather.replace(), on DOM mutations (debounced) and a couple
// of delayed passes for late renders.
(function () {
  var CF_PAINT_PROPS = ['fill', 'stroke', 'stroke-width', 'stroke-dasharray',
                        'stroke-linecap', 'stroke-linejoin', 'fill-opacity',
                        'stroke-opacity', 'opacity'];
  function paintElement(el) {
    var cs;
    try { cs = window.getComputedStyle(el); } catch (e) { return false; }
    if (!cs) return false;
    var changed = false;
    for (var p = 0; p < CF_PAINT_PROPS.length; p++) {
      var name = CF_PAINT_PROPS[p];
      var val = cs.getPropertyValue(name);
      if (!val) continue;
      val = String(val).replace(/"/g, '');
      if (name === 'stroke' && val === 'none') { continue; }
      if (el.getAttribute(name) !== val) { el.setAttribute(name, val); changed = true; }
    }
    return changed;
  }
  function cfPaintSvgs(root) {
    try {
      var scope = root && root.querySelectorAll ? root : document;
      var shapes = scope.querySelectorAll(
        'svg path, svg line, svg circle, svg rect, svg ellipse, svg polyline, svg polygon, svg use');
      var touched = [];
      for (var i = 0; i < shapes.length; i++) {
        if (!paintElement(shapes[i])) continue;
        var svg = shapes[i].closest ? shapes[i].closest('svg') : null;
        if (svg && touched.indexOf(svg) === -1) touched.push(svg);
      }
      for (var j = 0; j < touched.length; j++) {
        touched[j].setAttribute('data-cf-paint', '1');
      }
    } catch (e) {}
  }
  window.cfPaintSvgs = cfPaintSvgs;

  function cfHookFeather() {
    if (!window.feather || typeof window.feather.replace !== 'function' ||
        window.feather.replace.__cfPaint) return false;
    var orig = window.feather.replace;
    window.feather.replace = function () {
      var out = orig.apply(this, arguments);
      cfPaintSvgs(document);
      return out;
    };
    window.feather.replace.__cfPaint = true;
    return true;
  }
  if (!cfHookFeather()) {
    var tries = 0;
    var timer = setInterval(function () {
      if (cfHookFeather() || ++tries > 60) clearInterval(timer);
    }, 50);
  }

  var repaintTimer = null;
  function scheduleRepaint() {
    if (repaintTimer) return;
    repaintTimer = setTimeout(function () {
      repaintTimer = null;
      cfPaintSvgs(document);
    }, 180);
  }
  function startObservers() {
    try {
      var mo = new MutationObserver(scheduleRepaint);
      mo.observe(document.body, { childList: true, subtree: true, attributes: true,
                                  attributeFilter: ['class', 'style', 'hidden'] });
    } catch (e) {}
    cfPaintSvgs(document);
    setTimeout(function () { cfPaintSvgs(document); }, 400);
    setTimeout(function () { cfPaintSvgs(document); }, 1500);
  }
  if (document.readyState === 'loading') {
    document.addEventListener('DOMContentLoaded', startObservers);
  } else {
    startObservers();
  }
})();