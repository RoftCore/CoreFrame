(function () {
  'use strict';

  var s = window.__wc;

  // The dashboard can be parked mid-boot (autostart starts hidden and the host
  // suspends the renderer), so a single dropped request used to freeze the
  // cache's scene in place for the whole session: the first scene came back
  // instead of the last one. One shot, then retries, and the two calls no longer
  // kill each other: /api/scenes must run even if /api/widget-state failed.
  var CF_STATE_TRIES = 5;

  s.loadState = function () {
    var backupScenes = JSON.parse(JSON.stringify(s._scenes));
    var backupActive = s._activeScene;
    var backupOrder = s._sceneOrder ? s._sceneOrder.slice() : [];
    var attempt = 0;
    function once() {
      return apiFetch('/api/widget-state').catch(function () { return null; })
        .then(function (ws) {
          var savedOrder = ws && ws.sceneOrder;
          return apiFetch('/api/scenes').catch(function () { return null; })
            .then(function (data) {
              if (data && !data.error && data.scenes && Object.keys(data.scenes).length) {
                s._scenes = data.scenes;
                var keys = Object.keys(s._scenes);
                s._sceneOrder = (savedOrder && savedOrder.length === keys.length)
                  ? savedOrder.filter(function (k) { return s._scenes[k]; })
                  : keys;
                s._activeScene = data.active || s._sceneOrder[0] || null;
                s.renderSceneBar();
                s.applyHiddenState();
                return true;
              }
              // If API returned empty/wrong scenes and we have a backup, keep backup
              if (Object.keys(backupScenes).length) {
                s._scenes = backupScenes;
                s._activeScene = backupActive;
                s._sceneOrder = backupOrder;
                s.renderSceneBar();
                s.applyHiddenState();
              }
              return false;
            });
        });
    }
    function tryLoad() {
      attempt++;
      return once().then(function (ok) {
        if (ok || attempt >= CF_STATE_TRIES) return;
        return new Promise(function (res) { setTimeout(res, 400 * attempt); }).then(tryLoad);
      });
    }
    return tryLoad().then(function () {
      if (!s._stateLoaded) s._stateLoaded = true;
    }, function () {
      if (!s._stateLoaded) s._stateLoaded = true;
      // Network error — restore from backup if we have one
      if (Object.keys(backupScenes).length && (!s._scenes || !Object.keys(s._scenes).length)) {
        s._scenes = backupScenes;
        s._activeScene = backupActive;
        s._sceneOrder = backupOrder;
        s.renderSceneBar();
      }
    });
  };

  //  scene bar 

  s.renderSceneBar = function () {
    var bar = document.getElementById('scene-bar');
    if (!bar) return;
    bar.innerHTML = '';
    var ids = s._sceneOrder.length ? s._sceneOrder : Object.keys(s._scenes);
    ids.forEach(function (sid) {
      var btn = document.createElement('button');
      btn.className = 'scene-btn' + (sid === s._activeScene ? ' active' : '');
      btn.dataset.sceneId = sid;
      if (s._scenes[sid].image) {
        var img = document.createElement('img');
        img.className = 'scene-btn-img';
        img.src = s._scenes[sid].image;
        img.alt = '';
        btn.appendChild(img);
      } else if (typeof feather !== 'undefined' && feather.icons[s._scenes[sid].label]) {
        var i = document.createElement('i');
        i.setAttribute('data-feather', s._scenes[sid].label);
        i.setAttribute('width', '18');
        i.setAttribute('height', '18');
        btn.appendChild(i);
      } else {
        btn.innerHTML = '<i data-feather="file" width="18" height="18"></i>';
      }
      btn.title = s._scenes[sid].name || sid;
      btn.draggable = true;
      btn.addEventListener('dragstart', function (e) { e.dataTransfer.setData('text/plain', sid); });
      btn.addEventListener('dragover', function (e) { e.preventDefault(); });
      btn.addEventListener('drop', function (e) {
        e.preventDefault();
        var from = e.dataTransfer.getData('text/plain');
        if (!from || from === sid) return;
        var idxFrom = s._sceneOrder.indexOf(from);
        var idxTo = s._sceneOrder.indexOf(sid);
        if (idxFrom < 0 || idxTo < 0) return;
        s._sceneOrder.splice(idxFrom, 1);
        s._sceneOrder.splice(idxTo, 0, from);
        var reordered = {};
        s._sceneOrder.forEach(function (k) { reordered[k] = s._scenes[k]; });
        s._scenes = reordered;
        s.renderSceneBar();
        s.persistScenes();
      });
      btn.addEventListener('click', function () { s.switchScene(sid); });
      btn.addEventListener('contextmenu', function (e) { s.openSceneCtxMenu(e, sid); });
      bar.appendChild(btn);
    });
    var addBtn = document.createElement('button');
    addBtn.className = 'scene-btn scene-btn-add';
    addBtn.textContent = '+';
    addBtn.title = 'Create scene';
    addBtn.addEventListener('click', s.createScene);
    bar.appendChild(addBtn);
    if (typeof feather !== 'undefined') feather.replace();
  };

// Switching scenes commits synchronously with zero network or extension calls.
  s._switchGen = 0;

  // The state file used to learn the active scene only from a later layout save,
  // so a session that never saved booted back into whatever was stored days ago.
  // One debounced write per switch keeps "the last scene you opened" true.
  var _activeScenePost = null;
  function persistActiveScene(sid) {
    try { clearTimeout(_activeScenePost); } catch (e) {}
    _activeScenePost = setTimeout(function () {
      _activeScenePost = null;
      apiFetch('/api/scenes/activate', {
        method: 'POST', body: JSON.stringify({ id: sid })
      }).catch(function () {});
    }, 800);
  }
  // Widgets revealed per animation frame during staged reveal.
  s._revealPerFrame = 4;
  s.switchScene = function (sid) {
    if (sid === s._activeScene || !s._scenes[sid]) return;
    // Save outgoing layout in memory (no POST here; the coalesced frame persists).
    try { s.saveAllLayouts(true); } catch(_){}
    s._activeScene = sid;
    persistActiveScene(sid);
    s.renderSceneBar();
    var gen = ++s._switchGen;
    // Defer heavy layout/style to next frame for instant switch
    requestAnimationFrame(function(){
      if (gen !== s._switchGen) return; // superseded by a newer switch
      var now = (typeof performance !== 'undefined') ? performance.now.bind(performance) : Date.now;
      var phases = {};
      function mark(name, t) { phases[name] = Math.round((now() - t) * 10) / 10; }
      var t0 = now();
      // 1. Hide everything outside this scene first (cheap: no content cost).
      var sw = s.sceneWidgets();
      var ids = Object.keys(sw).filter(function (id) { return sw[id] && !sw[id].hidden; });
      document.querySelectorAll('.widget-extension').forEach(function (w) {
        var pos = sw[w.dataset.extId];
        if (!pos || pos.hidden) cfHide(w);
      });
      mark('hide', t0);
      s.applySavedLayouts();
      // A scrolled scene must not leave the next one showing its bottom rows.
      var mainEl = document.getElementById('main');
      if (mainEl) mainEl.scrollTop = 0;
      mark('layouts', t0);
      s.applyWidgetStyles();
      mark('styles', t0);
      // The incoming scene is about to be visible: fetch its assets now, not on the next frame.
      if (typeof cfPrefetchAssets === 'function') cfPrefetchAssets(ids);
      // State-only registration of newcomers (no DOM writes here).
      if (window.__widgetControl && window.__widgetControl.autoAddExtensions) {
        try { window.__widgetControl.autoAddExtensions(); } catch(_){}
      }
      mark('autoadd', t0);
      var mainContent = document.getElementById('main-content');
      if (mainContent) mainContent.style.visibility = '';
      // Single persist for the winning switch (covers all scenes incl. skipped ones)
      s.persistScenes();
      var commitMs = Math.round((now() - t0) * 10) / 10;
      if (t0 && commitMs > 50) console.warn('[CoreFrame] slow scene-switch commit: ' + commitMs + 'ms (budget 50ms)');
// Reveal in small batches: one heavy widget must not block the frame or starve input.
      var i = 0;
      (function revealBatch(){
        if (gen !== s._switchGen) return; // a newer switch took over
        var n = 0;
        while (i < ids.length && n < s._revealPerFrame) {
          var w = document.querySelector('.widget-extension.ext-' + ids[i++]);
          if (w) { cfShow(w); n++; }
        }
        if (i < ids.length) { requestAnimationFrame(revealBatch); return; }
// Reveal complete: everything in this scene is stale, but only what is on screen fires.
        try {
          if (typeof cfPollInvalidateScene === 'function') {
            cfPollInvalidateScene(ids);
          } else {
            ids.forEach(function (eid) {
              var ext = window.extensionsData && window.extensionsData[eid];
              if (!ext || (ext.js_modules && ext.js_modules.length)) return;
              if (typeof refreshWidget !== 'function') return;
              (ext.widgets || []).forEach(function (wDef) { refreshWidget(eid, wDef); });
            });
          }
        } catch (_e) {}
        // The reveal just changed what is on screen: an empty scene may need its panel.
        try { if (typeof s.updateEmptyState === 'function') s.updateEmptyState(); } catch (_e) {}
        // All revealed: measure first paint and report telemetry (fire-and-forget).
        try {
          requestAnimationFrame(function(){
            requestAnimationFrame(function(){
              var paintMs = Math.round((now() - t0) * 10) / 10;
              // A suspended renderer stops the frame clock: 24 s of "paint" is a sleep, not a slow switch.
              var suspended = paintMs > 3000;
              if (typeof apiFetch !== 'undefined') {
                apiFetch('/api/debug/switch', { method: 'POST',
                  body: JSON.stringify({ scene: sid, commit_ms: commitMs, paint_ms: paintMs,
                                         suspended: suspended, phases: phases }) }
                ).catch(function(){});
              }
            });
          });
        } catch(_){}
      })();
    });
  };

  s.createScene = function () {
    if (Object.keys(s._scenes).length >= 18) {
      s.showToast('Maximum 18 scenes');
      return;
    }
    // Generate ID matching server logic
    var n = Object.keys(s._scenes).length + 1;
    var sid = 'scene_' + n;
    while (s._scenes[sid]) { n++; sid = 'scene_' + n; }
    // Build scene locally — persistScenes saves the complete state atomically
    s._scenes[sid] = { label: 'home', name: sid.replace(/_/g, ' ').replace(/\b\w/g, function(c){return c.toUpperCase();}), image: null, cols: 12, rows: 6, widgets: {} };
    if (s._sceneOrder.indexOf(sid) < 0) s._sceneOrder.push(sid);
    s._activeScene = sid;
    s.renderSceneBar();
    s.applyHiddenState();
    s.applySavedLayouts();
    s.persistScenes();
  };

  s.deleteScene = function (sid) {
    if (!sid || Object.keys(s._scenes).length <= 1 || sid === 'default') return;
    delete s._scenes[sid];
    var idx = s._sceneOrder.indexOf(sid);
    if (idx >= 0) s._sceneOrder.splice(idx, 1);
    if (s._activeScene === sid) s._activeScene = s._sceneOrder[0] || null;
    s.renderSceneBar();
    s.applyHiddenState();
    s.applySavedLayouts();
    s.persistScenes();
  };

  s.openSceneSettings = function () {
    var panel = document.getElementById('result-panel');
    var overlay = document.getElementById('overlay');
    var title = document.getElementById('result-panel-title');
    var body = document.getElementById('result-panel-body');
    title.textContent = 'Scene Settings';

    var html = '<div style="font-family:var(--font-mono);padding:2px 0;">';
    (s._sceneOrder.length ? s._sceneOrder : Object.keys(s._scenes)).forEach(function (sid) {
      var sc = s._scenes[sid];
      var isDefault = sid === 'default';
      var label = sc.label || 'file';
      var name = sc.name || sid;
      html += '<div class="ctx-hidden-item" data-scene="' + sid + '" style="margin-bottom:6px;">';
      var iconHtml = '';
      if (sc.image) {
        iconHtml = '<img src="' + sc.image + '" loading="lazy" decoding="async" style="width:22px;height:22px;object-fit:cover;border-radius:3px;vertical-align:middle;">';
      } else if (typeof feather !== 'undefined' && feather.icons[label]) {
        iconHtml = '<i data-feather="' + label + '" width="18" height="18"></i>';
      } else {
        iconHtml = '<span style="font-size:18px">' + label + '</span>';
      }
      html += '<span>' + iconHtml + ' <span style="color:var(--text-primary);font-size:12px;margin-left:4px;">' + escapeHtml(name) + '</span> <span style="color:var(--text-muted);font-size:9px;">(' + sid + ')</span></span>';
      html += '<span style="display:flex;gap:4px;">';
      html += '<button class="pkg-btn scene-settings-label" data-sid="' + sid + '" style="font-size:10px;padding:2px 6px;">Label</button>';
      html += '<button class="pkg-btn scene-settings-icon" data-sid="' + sid + '" style="font-size:10px;padding:2px 6px;">Icon</button>';
      html += '<button class="pkg-btn scene-settings-size" data-sid="' + sid + '" style="font-size:10px;padding:2px 6px;">Size</button>';
      if (!isDefault) {
        html += '<button class="pkg-btn scene-settings-del" data-sid="' + sid + '" style="font-size:10px;padding:2px 6px;border-color:var(--accent-red);color:var(--accent-red)">Del</button>';
      }
      html += '</span></div>';
    });
    html += '</div>';
    body.innerHTML = html;
    if (typeof feather !== 'undefined') feather.replace();

    body.querySelectorAll('.scene-settings-label').forEach(function (btn) {
      btn.addEventListener('click', function () {
        var sid = btn.dataset.sid;
        var sc = s._scenes[sid];
        var current = sc.name || sid;
        s.showLabelEditor(sid, current);
      });
    });

    body.querySelectorAll('.scene-settings-icon').forEach(function (btn) {
      btn.addEventListener('click', function () {
        var sid = btn.dataset.sid;
        s.showIconPicker(sid);
      });
    });

    body.querySelectorAll('.scene-settings-del').forEach(function (btn) {
      btn.addEventListener('click', function () {
        if (Object.keys(s._scenes).length <= 1) return;
        s.closeResultPanel();
        s.showDeleteConfirmation(btn.dataset.sid);
      });
    });

    body.querySelectorAll('.scene-settings-size').forEach(function (btn) {
      btn.addEventListener('click', function () {
        s.showSizeEditor(btn.dataset.sid);
      });
    });

    panel.classList.add('open');
    overlay.classList.add('open');
  };

  s.showDeleteConfirmation = function (sid) {
    if (sid === 'default') return;
    var panel = document.getElementById('result-panel');
    var overlay = document.getElementById('overlay');
    var title = document.getElementById('result-panel-title');
    var body = document.getElementById('result-panel-body');
    title.textContent = 'Delete scene';
    body.innerHTML =
      '<div style="font-family:var(--font-mono);padding:16px 0;text-align:center;font-size:13px;color:var(--text-primary)">' +
      'Are you sure you want to delete this scene?' +
      '<div style="margin-top:16px;display:flex;gap:8px;justify-content:center">' +
      '<button id="confirm-delete-yes" class="pkg-btn" style="background:var(--accent-red,#e74c3c);color:#fff">Delete</button>' +
      '<button id="confirm-delete-no" class="pkg-btn">Cancel</button>' +
      '</div></div>';
    panel.classList.add('open');
    overlay.classList.add('open');
    document.getElementById('confirm-delete-yes').onclick = function () {
      s.closeResultPanel();
      s.deleteScene(sid);
    };
    document.getElementById('confirm-delete-no').onclick = function () {
      s.closeResultPanel();
    };
  };

  s.openSceneCtxMenu = function (e, sid) {
    e.preventDefault();
    e.stopPropagation();
    s.closeCtxMenu();
    var menu = document.getElementById('scene-ctx-menu');
    if (!menu) {
      menu = document.createElement('div');
      menu.id = 'scene-ctx-menu';
      menu.className = 'ctx-menu';
      menu.innerHTML =
        '<div class="ctx-menu-item" data-action="icon"><i data-feather="camera" width="16" height="16"></i>  Change icon</div>' +
        '<div class="ctx-menu-item" data-action="size"><i data-feather="maximize-2" width="16" height="16"></i>  Size</div>' +
        '<div class="ctx-menu-separator"></div>' +
        '<div class="ctx-menu-item" data-action="delete" style="color:var(--accent-red)"><i data-feather="trash-2" width="16" height="16"></i>  Delete scene</div>';
      document.body.appendChild(menu);
      menu.addEventListener('click', function (e) {
        var item = e.target.closest('.ctx-menu-item');
        if (!item) return;
        var action = item.dataset.action;
        var sceneId = menu.dataset.sceneId;
        if (action === 'delete') {
          s.showDeleteConfirmation(sceneId);
        } else if (action === 'icon') {
          s.showIconPicker(sceneId);
        } else if (action === 'size') {
          s.showSizeEditor(sceneId, true);
        }
        s.closeSceneCtxMenu();
      });
    }
    menu.dataset.sceneId = sid;
    var delItem = menu.querySelector('[data-action="delete"]');
    if (delItem) delItem.style.display = (Object.keys(s._scenes).length > 1 && sid !== 'default') ? '' : 'none';
    menu.style.left = Math.min(e.clientX, window.innerWidth - 200) + 'px';
    menu.style.top = Math.min(e.clientY, window.innerHeight - 100) + 'px';
    menu.classList.add('visible');
    if (typeof feather !== 'undefined') feather.replace();
  };

  s.closeSceneCtxMenu = function () {
    var menu = document.getElementById('scene-ctx-menu');
    if (menu) menu.classList.remove('visible');
  };

  s.showLabelEditor = function (sid, current) {
    var panel = document.getElementById('result-panel');
    var overlay = document.getElementById('overlay');
    var title = document.getElementById('result-panel-title');
    var body = document.getElementById('result-panel-body');
    title.textContent = 'Edit label - ' + sid;

    body.innerHTML =
      '<div style="font-family:var(--font-mono);padding:12px 0;text-align:center;">' +
      '<div style="font-size:11px;color:var(--text-muted);margin-bottom:8px;">Scene name</div>' +
      '<input type="text" id="label-editor-input" value="' + escapeHtml(current) + '" style="width:80%;background:var(--bg-primary);border:1px solid var(--border-color);border-radius:var(--radius-sm);padding:8px;color:var(--text-primary);font-family:var(--font-mono);font-size:14px;text-align:center;">' +
      '<div style="margin-top:14px;display:flex;gap:8px;justify-content:center">' +
      '<button id="label-editor-save" class="pkg-btn" style="background:var(--accent-cyan);color:#000">Save</button>' +
      '<button id="label-editor-cancel" class="pkg-btn">Cancel</button>' +
      '</div></div>';

    document.getElementById('label-editor-save').onclick = function () {
      var val = document.getElementById('label-editor-input').value.trim();
      if (val) {
        apiFetch('/api/scenes/' + encodeURIComponent(sid), {
          method: 'PUT', headers: { 'Content-Type': 'application/json' },
          body: JSON.stringify({ name: val })
        }).then(function () { return apiFetch('/api/scenes'); }).then(function (data) {
          if (data && !data.error) { s._scenes = data.scenes; s.renderSceneBar(); s.openSceneSettings(); }
        });
      }
    };
    document.getElementById('label-editor-cancel').onclick = function () {
      s.openSceneSettings();
    };
  };

  s.showSizeEditor = function (sid, fromToolmenu) {
    var panel = document.getElementById('result-panel');
    var overlay = document.getElementById('overlay');
    var title = document.getElementById('result-panel-title');
    var body = document.getElementById('result-panel-body');
    var sc = s._scenes[sid];
    title.textContent = 'Grid size - ' + sid;
    var cols = sc.cols || 12;
    var rows = sc.rows || 6;
    body.innerHTML =
      '<div style="font-family:var(--font-mono);padding:8px 0;">' +
      '<div style="margin-bottom:10px;">' +
      '<label style="display:block;font-size:10px;color:var(--text-muted);margin-bottom:3px;">Columns</label>' +
      '<input type="number" id="size-editor-cols" value="' + cols + '" min="4" max="24" style="width:100%;background:var(--bg-primary);border:1px solid var(--border-color);border-radius:var(--radius-sm);padding:5px 8px;color:var(--text-primary);font-family:var(--font-mono);font-size:13px;">' +
      '</div>' +
      '<div style="margin-bottom:12px;">' +
      '<label style="display:block;font-size:10px;color:var(--text-muted);margin-bottom:3px;">Rows</label>' +
      '<input type="number" id="size-editor-rows" value="' + rows + '" min="1" max="24" style="width:100%;background:var(--bg-primary);border:1px solid var(--border-color);border-radius:var(--radius-sm);padding:5px 8px;color:var(--text-primary);font-family:var(--font-mono);font-size:13px;">' +
      '</div>' +
      '<div id="size-editor-warning" style="display:none;margin-bottom:10px;padding:6px 10px;background:rgba(255,170,0,0.15);border:1px solid rgba(255,170,0,0.3);border-radius:4px;color:var(--text-primary);font-size:11px;line-height:1.4;"><i data-feather="alert-triangle" width="14" height="14"></i>  Values above 16 may look cramped or overflow. Consider reducing if elements are cut off.</div>' +
      '<div style="text-align:center;display:flex;gap:8px;justify-content:center;">' +
      '<button id="size-editor-save" class="pkg-btn" style="font-size:11px;padding:4px 14px;border-color:var(--accent-cyan);">Save</button>' +
      '<button id="size-editor-cancel" class="pkg-btn" style="font-size:11px;padding:4px 14px;">Cancel</button>' +
      '</div></div>';
    panel.classList.add('open');
    overlay.classList.add('open');
    if (typeof feather !== 'undefined') feather.replace();

    function updateWarning() {
      var c = parseInt(document.getElementById('size-editor-cols').value, 10);
      var r = parseInt(document.getElementById('size-editor-rows').value, 10);
      document.getElementById('size-editor-warning').style.display = (c > 16 || r > 16) ? 'block' : 'none';
    }
    document.getElementById('size-editor-cols').addEventListener('input', updateWarning);
    document.getElementById('size-editor-rows').addEventListener('input', updateWarning);
    updateWarning();

    document.getElementById('size-editor-save').onclick = function () {
      var c = parseInt(document.getElementById('size-editor-cols').value, 10);
      var r = parseInt(document.getElementById('size-editor-rows').value, 10);
      if (isNaN(c) || c < 4) c = 12;
      if (c > 24) c = 24;
      if (isNaN(r) || r < 1) r = 6;
      if (r > 24) r = 24;
      apiFetch('/api/scenes/' + encodeURIComponent(sid), {
        method: 'PUT', headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ cols: c, rows: r })
      }).then(function () { return apiFetch('/api/scenes'); }).then(function (data) {
        if (data && !data.error) {
          s._scenes = data.scenes;
          s.renderSceneBar();
          if (sid === s._activeScene) {
            s.applySavedLayouts();
          }
          s.openSceneSettings();
        }
      });
    };
    document.getElementById('size-editor-cancel').onclick = function () {
      if (fromToolmenu) {
        s.closeResultPanel();
      } else {
        s.openSceneSettings();
      }
    };
  };

  s.closeResultPanel = function () {
    if (typeof closeResultPanel === 'function') closeResultPanel();
  };

  //  settings dropdown 

  s._settingsMainHTML =
    '<div class="ctx-menu-item" data-action="scenes"><i data-feather="image" width="16" height="16"></i>  Scene settings</div>' +
    '<div class="ctx-menu-item" data-action="extensions"><i data-feather="package" width="16" height="16"></i>  Extensions</div>' +
    '<div class="ctx-menu-separator"></div>' +
    '<div class="ctx-menu-item" data-action="window"><i data-feather="square" width="16" height="16"></i>  Window settings</div>' +
    '<div class="ctx-menu-item" data-action="engine"><i data-feather="cpu" width="16" height="16"></i>  Engine</div>' +
    '<div class="ctx-menu-separator"></div>' +
    '<div class="ctx-menu-item" id="autostart-item" data-action="autostart"><i data-feather="clock" width="16" height="16"></i>  Loading...</div>' +
    '<div class="ctx-menu-footer" id="settings-version"></div>';

  s._updateWindowHTML = function () {
    var m = typeof currentWindowMode !== 'undefined' ? currentWindowMode : 'windowed';
    return (
      '<div class="ctx-menu-item" data-action="back" style="color:var(--text-muted);font-size:10px"><i data-feather="arrow-left" width="16" height="16"></i>  Back</div>' +
      '<div class="ctx-menu-separator"></div>' +
      '<div class="ctx-menu-item" data-action="windowed">' + (m === 'windowed' ? '<i data-feather="check" width="16" height="16"></i>  ' : '') + '<i data-feather="monitor" width="16" height="16"></i>  Windowed</div>' +
      '<div class="ctx-menu-item" data-action="frameless">' + (m === 'frameless' ? '<i data-feather="check" width="16" height="16"></i>  ' : '') + '<i data-feather="monitor" width="16" height="16"></i>  Frameless</div>' +
      '<div class="ctx-menu-item" data-action="fullscreen">' + (m === 'fullscreen' ? '<i data-feather="check" width="16" height="16"></i>  ' : '') + '<i data-feather="monitor" width="16" height="16"></i>  Fullscreen</div>'
    );
  };

  // Engine/shell selection: one presentation layer per launch. The switch is
  // persisted and the user restarts; a running window cannot be swapped. Servo
  // and cf-native are optional and must already be installed.
  s._updateEngineHTML = function (info) {
    info = info || {};
    // /api/engine is a flat object (viewer, available, version, default, ...);
    // accept a nested `servo` too for older callers.
    var servo = info.servo || info;
    var def = info['default'] || 'webview2';
    var cur = info.mode || info.engine || def;
    var native = info.native || {};
    var blitz = info.blitz || {};
    var hasViewer = !!servo.viewer;
    var servoLabel;
    if (hasViewer) {
      servoLabel = 'Servo (visor propio)';
    } else if (servo.available) {
      servoLabel = 'Servo ' + (servo.version || servo.pinned_version || '') + ' (servoshell)';
    } else {
      servoLabel = 'Servo (no instalado)';
    }
    if (def === 'servo') servoLabel += ' (default)';
    var webLabel = 'WebView2' + (def === 'webview2' ? ' (default)' : '');
    var nativeLabel = 'Native shell (cf-native)' + (native.available ? '' : ' \u2014 no instalado');
    var blitzLabel = 'Blitz (Rust)' + (blitz.available ? '' : ' \u2014 no instalado');
    var out = '<div class="ctx-menu-item" data-action="back" style="color:var(--text-muted);font-size:10px"><i data-feather="arrow-left" width="16" height="16"></i>  Back</div>' +
      '<div class="ctx-menu-separator"></div>' +
      '<div class="ctx-menu-item" data-action="engine-webview2">' + (cur === 'webview2' ? '<i data-feather="check" width="16" height="16"></i>  ' : '') + '<i data-feather="monitor" width="16" height="16"></i>  ' + webLabel + '</div>';
    if (hasViewer || servo.available) {
      out += '<div class="ctx-menu-item" data-action="engine-servo">' + (cur === 'servo' ? '<i data-feather="check" width="16" height="16"></i>  ' : '') + '<i data-feather="cpu" width="16" height="16"></i>  ' + servoLabel + '</div>';
    }
    out += '<div class="ctx-menu-item" data-action="engine-blitz">' + (cur === 'blitz' ? '<i data-feather="check" width="16" height="16"></i>  ' : '') + '<i data-feather="layers" width="16" height="16"></i>  ' + blitzLabel + '</div>';
    out += '<div class="ctx-menu-item" data-action="engine-native">' + (cur === 'native' ? '<i data-feather="check" width="16" height="16"></i>  ' : '') + '<i data-feather="zap" width="16" height="16"></i>  ' + nativeLabel + '</div>';
    if (info.restart_required) {
      out += '<div class="ctx-menu-footer">Restart CoreFrame to apply</div>';
    }
    return out;
  };

  s._renderEngineMenu = function (menu, info) {
    s._engineInfo = info || {};
    menu.innerHTML = s._updateEngineHTML(s._engineInfo);
    if (typeof feather !== 'undefined') feather.replace();
  };

  s._openEngineMenu = function (menu) {
    apiFetch('/api/engine').then(function (info) {
      s._renderEngineMenu(menu, info || {});
    }).catch(function () {
      showToast('Engine settings not available');
    });
  };

  // Start-on-boot has three states, not a toggle; 'minimized' is tray-only background mode.
  s._autostartModes = [
    ['off', 'square', 'Off'],
    ['on', 'monitor', 'On'],
    ['minimized', 'minimize', 'Minimized (background)']
  ];

  s._updateAutostartHTML = function (mode) {
    var m = mode || s._autostartMode || 'off';
    var out = '<div class="ctx-menu-item" data-action="back" style="color:var(--text-muted);font-size:10px"><i data-feather="arrow-left" width="16" height="16"></i>  Back</div>' +
      '<div class="ctx-menu-separator"></div>';
    s._autostartModes.forEach(function (r) {
      out += '<div class="ctx-menu-item" data-action="autostart-' + r[0] + '">' +
        (m === r[0] ? '<i data-feather="check" width="16" height="16"></i>  ' : '') +
        '<i data-feather="' + r[1] + '" width="16" height="16"></i>  ' + r[2] + '</div>';
    });
    return out;
  };

  // Version footer: one /api/health per session, and empty (so hidden) against a
  // host that predates the field.
  s._appVersion = '';
  s._renderVersionLabel = function () {
    var el = document.getElementById('settings-version');
    if (el) el.textContent = s._appVersion ? 'CoreFrame v' + s._appVersion : '';
  };
  s._loadVersion = function () {
    if (s._appVersion) { s._renderVersionLabel(); return; }
    apiFetch('/api/health').then(function (res) {
      if (res && res.version) {
        s._appVersion = String(res.version);
        s._renderVersionLabel();
      }
    }).catch(function () {});
  };

  s.openSettingsDropdown = function (e) {
    e.stopPropagation();
    s.closeCtxMenu();
    s.closeSceneCtxMenu();
    s.closeSettingsDropdown();
    var btn = e.currentTarget;
    var rect = btn.getBoundingClientRect();
    var menu = document.getElementById('settings-ctx-menu');
    if (!menu) {
      menu = document.createElement('div');
      menu.id = 'settings-ctx-menu';
      menu.className = 'ctx-menu';
      document.body.appendChild(menu);
      menu.addEventListener('click', function (e) {
        e.stopPropagation();
        var item = e.target.closest('.ctx-menu-item');
        if (!item) return;
        var action = item.dataset.action;
        if (action === 'window') {
          menu.innerHTML = s._updateWindowHTML();
          if (typeof feather !== 'undefined') feather.replace();
        } else if (action === 'back') {
          menu.innerHTML = s._settingsMainHTML;
          s._renderAutostartItem();
          s._renderVersionLabel();
        } else if (action === 'scenes') {
          s.closeSettingsDropdown();
          s.openSceneSettings();
        } else if (action === 'extensions') {
          s.closeSettingsDropdown();
          s.openExtensionsSettings();
        } else if (action === 'windowed' || action === 'frameless' || action === 'fullscreen') {
          s.closeSettingsDropdown();
          s.setWindowMode(action);
        } else if (action === 'engine') {
          s._openEngineMenu(menu);
        } else if (action.indexOf('engine-') === 0) {
          var eng = action.slice('engine-'.length);
          if (eng === 'help') return;
          apiFetch('/api/engine', {
            method: 'POST', headers: { 'Content-Type': 'application/json' },
            body: JSON.stringify({ engine: eng })
          }).then(function (res) {
            if (!res || res.error) { showToast((res && res.error) || 'Engine not available'); return; }
            s._renderEngineMenu(menu, res);
          });
        } else if (action === 'autostart') {
          menu.innerHTML = s._updateAutostartHTML();
          if (typeof feather !== 'undefined') feather.replace();
        } else if (action.indexOf('autostart-') === 0) {
          var mode = action.slice('autostart-'.length);
          apiFetch('/api/autostart', {
            method: 'POST', headers: { 'Content-Type': 'application/json' },
            body: JSON.stringify({ mode: mode })
          }).then(function (res) {
            if (!res || res.error) return;
            s._autostartMode = res.mode;
            menu.innerHTML = s._updateAutostartHTML(res.mode);
            if (typeof feather !== 'undefined') feather.replace();
          });
        }
      });
    }
    menu.innerHTML = s._settingsMainHTML;
    s._renderAutostartItem();
    s._renderVersionLabel();
    s._loadVersion();
    menu.style.left = Math.min(rect.left, window.innerWidth - 200) + 'px';
    menu.style.top = Math.min(rect.bottom + 4, window.innerHeight - 100) + 'px';
    menu.classList.add('visible');
    apiFetch('/api/autostart').then(function (res) {
      if (res && !res.error) s.updateAutostartItem(res);
    });
  };

  s._autostartMode = 'off';
  s._autostartAvailable = true;

// Paint from cached state: the static HTML says "Loading..." and would stick.
  s._renderAutostartItem = function () {
    var item = document.getElementById('autostart-item');
    if (!item) return;
    if (s._autostartAvailable === false) {
      item.innerHTML = '<i data-feather="clock" width="16" height="16"></i>  Start on boot';
      item.style.opacity = '0.4';
    } else {
      var mode = s._autostartMode || 'off';
      var badge = mode === 'minimized' ? 'MIN' : (mode === 'on' ? 'ON' : 'OFF');
      var icon = mode === 'off' ? 'square' : 'check-circle';
      item.innerHTML = '<i data-feather="' + icon + '" width="16" height="16"></i>  Start on boot' +
        ' <span class="autostart-state' + (mode === 'off' ? '' : ' on') + '">' + badge + '</span>';
      item.style.opacity = '1';
    }
    // Re-render icons: this runs long after the initial feather.replace().
    if (typeof feather !== 'undefined') feather.replace();
  };

  s.updateAutostartItem = function (res) {
    // Fall back to the old boolean for a host that predates mode.
    s._autostartMode = res.mode || (res.enabled ? 'on' : 'off');
    if (res.available !== undefined) s._autostartAvailable = res.available;
    s._renderAutostartItem();
  };

  s.closeSettingsDropdown = function () {
    var menu = document.getElementById('settings-ctx-menu');
    if (menu) menu.classList.remove('visible');
  };

  s.setWindowMode = function (mode) {
    if (typeof currentWindowMode === 'undefined') { currentWindowMode = 'windowed'; }
    cfSetWindowMode(mode).then(function (applied) {
      if (applied === null) {
        if (typeof applyWindowModeFallback !== 'undefined') applyWindowModeFallback(mode);
        currentWindowMode = mode;
        if (typeof updateUrlMode === 'function') updateUrlMode(mode);
        return;
      }
      currentWindowMode = mode;
      if (typeof updateUrlMode === 'function') updateUrlMode(mode);
      if (!applied && mode !== 'fullscreen') {
        s.showToast('Restart CoreFrame to apply');
      }
    });
  };
})();
