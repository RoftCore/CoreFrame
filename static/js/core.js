// CoreFrame Bootstrap. Logic lives in app/ (lifecycle) and widgets/ (construction).

// Self-scheduling health poll: 1 Hz while loading, 5 s once settled (pitfall 54).
let cfHealthTimer = null;
function cfHealthSchedule(ms) {
  if (cfHealthTimer) clearTimeout(cfHealthTimer);
  cfHealthTimer = setTimeout(function () {
    cfHealthTimer = null;
    Promise.resolve()
      .then(function () { return pollExtensionUpdates(); })
      .catch(function () {})
      .then(function () { cfHealthSchedule(pollExtensionUpdates._nextMs || 5000); });
  }, ms);
}

document.addEventListener('DOMContentLoaded', async () => {
  document.body.classList.add('booting');

  clockTick();
  setInterval(clockTick, 1000);

  setTimeout(() => {
    const ae = document.activeElement;
    if (ae && ae !== document.body && typeof ae.blur === 'function') ae.blur();
  }, 50);

  document.getElementById('btn-reload').style.display = '';
  if (typeof _COREFRAME_DEBUG !== 'undefined' && _COREFRAME_DEBUG) {
    document.getElementById('btn-package').style.display = '';
    document.body.classList.add('mode-debug');
  }

  initResultPanel();
  initWebSocket();

  // Initialize permission handlers after WebSocket is ready
  if (window.__permissions) {
    window.__permissions.initPermissionHandlers();
    // Check for pending consents/migrations on startup
    setTimeout(() => window.__permissions.checkPendingOnStartup(), 1500);
  }

  const loadingEl = document.getElementById('main-content');
  loadingEl.innerHTML = '<div class="widget-grid"></div>';

  loadExtensionsAsync();
  cfHealthSchedule(1000);
  applyStartupMode();

// Extension JS runs here, so a throw in its boot script would only show as a missing card.
  try {
    var _errBuf = [];
    var _errTimer = null;
    var _flushErrs = function () {
      if (!_errBuf.length) return;
      var batch = _errBuf.splice(0, _errBuf.length);
      try {
        if (typeof apiFetch !== 'undefined') {
          apiFetch('/api/debug/console', { method: 'POST',
            body: JSON.stringify({ entries: batch }) }).catch(function () {});
        }
      } catch (e) {}
    };
    var _note = function (kind, text) {
      var src = '';
      try {
        var m = (new Error()).stack || '';
        var hits = m.match(/https?:\/\/[^)\s]+\.js[^)\s]*/g);
        src = hits && hits.length ? hits[hits.length - 1] : '';
      } catch (_) {}
      _errBuf.push({ k: kind, m: String(text).slice(0, 400), s: src });
      try { clearTimeout(_errTimer); } catch (_) {}
      _errTimer = setTimeout(_flushErrs, 800);
    };
    var _ce = console.error;
    console.error = function () {
      _note('console.error', Array.prototype.join.call(arguments, ' '));
      return _ce.apply(console, arguments);
    };
    var _cw = console.warn;
    console.warn = function () {
      _note('console.warn', Array.prototype.join.call(arguments, ' '));
      return _cw.apply(console, arguments);
    };
    window.addEventListener('error', function (ev) {
      _note('window.onerror', ev.message + ' @ ' + (ev.filename || '') + ':' + (ev.lineno || ''));
    });
    window.addEventListener('unhandledrejection', function (ev) {
      _note('unhandledrejection', (ev.reason && (ev.reason.message || ev.reason)) || 'rejection');
    });
} catch (e) {}

// Any main-thread block over 200ms is reported with its culprit (pitfall 27).
  try {
    if (typeof PerformanceObserver !== 'undefined') {
      var _ltBuf = [];
      var _ltTimer = null;
      var _ltFlush = function () {
        if (!_ltBuf.length) return;
        var batch = _ltBuf.splice(0, _ltBuf.length);
        try {
          if (typeof apiFetch !== 'undefined') {
            apiFetch('/api/debug/longtask', { method: 'POST',
              body: JSON.stringify({ tasks: batch }) }).catch(function(){});
          }
        } catch (e) {}
      };
      // long-animation-frame names the script and the render cost; longtask only says "self".
      var _ltWorst = function (e) {
        var best = null;
        try {
          var sc = e.scripts || [];
          for (var j = 0; j < sc.length; j++) {
            if (!best || (sc[j].duration || 0) > (best.duration || 0)) best = sc[j];
          }
        } catch (_) {}
        var where = '';
        try {
          if (best && best.sourceURL) {
            var u = String(best.sourceURL);
            where = u.substring(u.lastIndexOf('/') + 1).split('?')[0];
            if (best.sourceFunctionName) where += ':' + best.sourceFunctionName;
            if ((best.forcedStyleAndLayoutDuration || 0) > 4) {
              where += ' forced-style ' + Math.round(best.forcedStyleAndLayoutDuration) + 'ms';
            }
          } else if (best && best.invoker) {
            where = best.invoker;
          }
        } catch (_) {}
        var lay = 0;
        try {
          if (e.styleAndLayoutStart > 0) lay = Math.round(e.styleAndLayoutStart - e.renderStart);
        } catch (_) {}
        if (!where) {
          try {
            var at = e.attribution && e.attribution[0];
            where = (at && (at.containerSrc || at.containerType)) || e.name || '';
          } catch (_) {}
        }
        if (lay > 0) where += (where ? ' +' : '') + 'render ' + lay + 'ms';
        return { d: Math.round(e.duration), src: String(where).slice(-160) };
      };
      new PerformanceObserver(function (list) {
        var es = list.getEntries();
        for (var i = 0; i < es.length; i++) {
          var e = es[i];
          if (e.duration < 200) continue;
          _ltBuf.push(_ltWorst(e));
        }
        if (_ltBuf.length) {
          try { clearTimeout(_ltTimer); } catch (_) {}
          _ltTimer = setTimeout(_ltFlush, 2000);
        }
      }).observe({ entryTypes: [(PerformanceObserver.supportedEntryTypes || []).indexOf('long-animation-frame') > -1
        ? 'long-animation-frame' : 'longtask'] });
    }
  } catch (e) {}
});

// ── Result panel ──────────────────────────────────────────────────

function initResultPanel() {
  document.getElementById('result-panel-close').addEventListener('click', closeResultPanel);
  document.getElementById('overlay').addEventListener('click', closeResultPanel);
}

function closeResultPanel() {
  document.getElementById('result-panel').classList.remove('open');
  document.getElementById('overlay').classList.remove('open');
}

// ── Button listeners ──────────────────────────────────────────────

document.getElementById('btn-install').addEventListener('click', function () {
  showInstallChoice();
});

document.getElementById('btn-package').addEventListener('click', function () {
  showPackageDialog();
});

document.getElementById('btn-reload').addEventListener('click', async () => {
  const btn = document.getElementById('btn-reload');
  btn.textContent = '↻';
  btn.style.animation = 'spin 0.6s linear infinite';
  // The route answers 202 at once; the cap only stops a wedged server from blocking the reload.
  try { await apiFetch('/api/restart', { method: 'POST', timeout: 3000 }); } catch (e) {}
  setTimeout(() => location.reload(), 300);
});

// ── WebSocket ─────────────────────────────────────────────────────

function initWebSocket() {
  const protocol = location.protocol === 'https:' ? 'wss:' : 'ws:';
  const wsUrl = `${protocol}//${location.host}`;
  const socket = io(wsUrl, {
    transports: ['websocket'],
    reconnection: true,
    reconnectionAttempts: 30,
    reconnectionDelay: 1000,
    reconnectionDelayMax: 5000,
  });
  window.__socket = socket;

  function updateDot() {
    var el = document.getElementById('connection-dot');
    if (!el) return;
    var cls = socket.connected ? 'hud-dot ok' : 'hud-dot error';
    if (el.className !== cls) el.className = cls;
  }
  socket.on('connect', updateDot);
  socket.on('disconnect', updateDot);
  // Pushes sent while the socket was down are gone: ask once for everything on screen.
  socket.on('connect', function () {
    if (typeof cfPollRefreshHot === 'function') cfPollRefreshHot();
  });
  updateDot();
  setInterval(updateDot, 3000);

  socket.on('realtime_update', (data) => {
    if (!data.ext || !data.values) return;
    if (!window.extensionsData) return;
    // No DOM writes mid-drag: values queue and flush on coreframe-dragend (pitfall 19).
    if (window.__coreframeDragging) {
      window.__pendingWidgetUpdates = window.__pendingWidgetUpdates || {};
      Object.keys(data.values).forEach(id => {
        window.__pendingWidgetUpdates[data.ext + '|' + id] = { ext: data.ext, id: id, value: data.values[id] };
      });
      return;
    }
    // Host immunity: coalesce chatty pollers (min 250ms per ext, latest wins).
    var nowMs = Date.now();
    window.__rtLast = window.__rtLast || {};
    if (nowMs - (window.__rtLast[data.ext] || 0) < 250) {
      window.__rtPending = window.__rtPending || {};
      window.__rtPending[data.ext] = data;
      if (!window.__rtTimer) {
        window.__rtTimer = setTimeout(function () {
          window.__rtTimer = null;
          var pending = window.__rtPending;
          window.__rtPending = {};
          Object.keys(pending || {}).forEach(function (k) { handleRealtimeUpdate(pending[k]); });
        }, 250);
      }
      return;
    }
    window.__rtLast[data.ext] = nowMs;
    handleRealtimeUpdate(data);
  });

  function handleRealtimeUpdate(data) {
    Object.keys(data.values).forEach(id => {
      const el = typeof cfPollElement === 'function'
        ? cfPollElement(data.ext, id)
        : document.querySelector(`[data-widget-id="${id}"][data-ext-id="${data.ext}"]`);
      if (!el) return;
      // Skip hidden widgets: no backend-independent work for unseen content.
      if (cfHidden(el)) return;
      // Off screen: hold the latest value and paint it when the card comes into view.
      if (typeof cfPollStore === 'function' && cfPollStore(data.ext, id, data.values[id])) return;
      updateWidgetValue(el, { value: data.values[id] });
    });
  }

  // Flush queued values on an 8ms per-frame budget: one big redraw would jolt the drop.
  window.addEventListener('coreframe-dragend', () => {
    const pending = window.__pendingWidgetUpdates;
    window.__pendingWidgetUpdates = {};
    if (!pending) return;
    const entries = Object.keys(pending).map(k => pending[k]);
    if (!entries.length) return;
    let i = 0;
    const applyOne = (p) => {
      try {
        const el = typeof cfPollElement === 'function'
          ? cfPollElement(p.ext, p.id)
          : document.querySelector(`[data-widget-id="${p.id}"][data-ext-id="${p.ext}"]`);
        if (!el) return;
        if (cfHidden(el)) return;
        if (typeof cfPollStore === 'function' && cfPollStore(p.ext, p.id, p.value)) return;
        updateWidgetValue(el, { value: p.value });
      } catch (e) {}
    };
    const step = () => {
      const t0 = (typeof performance !== 'undefined' && performance.now) ? performance.now() : Date.now();
      while (i < entries.length) {
        applyOne(entries[i++]);
        const now = (typeof performance !== 'undefined' && performance.now) ? performance.now() : Date.now();
        if (now - t0 > 8 && i < entries.length) break;
      }
      if (i < entries.length) requestAnimationFrame(step);
    };
    requestAnimationFrame(step);
  });

  socket.on('focus_window', () => {
    if (typeof cfFocusWindow === 'function') cfFocusWindow();
    window.focus();
    document.body.focus();
  });
}
