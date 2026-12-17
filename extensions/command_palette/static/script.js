// Command Palette + Clipboard Vault + Snippets + Workspaces.
// Alt+Space / Ctrl+K toggles the palette in the panel; the host can also
// toggle it with the 'host_hotkey' socket event or a 'coreframe:hotkey'
// CustomEvent, and a --palette launch is picked up from
// GET /api/window/pending-action on load.
const API = '/api/extension/command_palette/';
let state = { actions: [], clipboard: [], snippets: [], clipboard_backend: null };
let workspaces = [];
let flat = [];        // visible palette results, in order
let sel = 0;          // selected index in flat
let overlay = null;
let lastRestoreKey = '';
let lastRestoreAt = 0;

function esc(s) {
  return String(s == null ? '' : s).replace(/[&<>"']/g, c =>
    ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]));
}
function expandVars(text) {
  const d = new Date(), p = n => String(n).padStart(2, '0');
  const date = d.getFullYear() + '-' + p(d.getMonth() + 1) + '-' + p(d.getDate());
  return text.replace(/\{datetime\}/g, date + ' ' + p(d.getHours()) + ':' + p(d.getMinutes()))
             .replace(/\{date\}/g, date)
             .replace(/\{time\}/g, p(d.getHours()) + ':' + p(d.getMinutes()));
}
function status(msg) {
  const el = document.getElementById('cp-status');
  if (el) el.textContent = msg;
}
async function copyText(text, label) {
  text = expandVars(text);
  let ok = false;
  try { await navigator.clipboard.writeText(text); ok = true; } catch (e) { /* Servo/headless */ }
  if (!ok) {  // classic fallback
    const ta = document.createElement('textarea');
    ta.value = text; ta.style.position = 'fixed'; ta.style.opacity = '0';
    document.body.appendChild(ta); ta.select();
    try { ok = document.execCommand('copy'); } catch (e) { ok = false; }
    ta.remove();
  }
  if (!ok) {  // last resort: backend (Windows / wl-copy / xclip)
    const r = await apiFetch(API + 'set_clipboard', {
      method: 'POST', headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ text }) });
    ok = !!(r && r.value && r.value.ok);
  }
  status(ok ? 'Copied: ' + (label || text.slice(0, 60))
            : 'Could not copy (no clipboard here). Text: ' + text.slice(0, 80));
  return ok;
}
async function post(method, data) {
  const r = await apiFetch(API + method, {
    method: 'POST', headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(data || {}) });
  if (r && r.error) { status('Error: ' + r.error); return null; }
  if (r && r.value && r.value.actions) { state = r.value; renderCard(); }
  return r && r.value;
}

// ── workspaces ───────────────────────────────────────────────────────
async function loadWorkspaces() {
  const r = await apiFetch('/api/workspaces');
  if (r && Array.isArray(r.workspaces)) {
    workspaces = r.workspaces;
    renderWorkspaces();
    if (overlay && overlay.querySelector('#cp-pal-input')) renderPalette();
  }
  return workspaces;
}
function reloadLayout(key) {
  // The restore response and the workspace_restored socket event both land
  // here; reload the layout once per restore.
  const now = Date.now();
  if (key && key === lastRestoreKey && now - lastRestoreAt < 3000) return;
  lastRestoreKey = key || '';
  lastRestoreAt = now;
  const wc = window.__wc;
  if (wc && typeof wc.loadState === 'function') {
    wc.loadState().then(() => {
      try { if (wc.applyHiddenState) wc.applyHiddenState(); } catch (e) {}
      try { if (wc.applySavedLayouts) wc.applySavedLayouts(); } catch (e) {}
      try { if (wc.applyWidgetStyles) wc.applyWidgetStyles(); } catch (e) {}
    }).catch(() => location.reload());
  } else {
    location.reload();
  }
}
async function restoreWorkspace(ws) {
  const r = await apiFetch('/api/workspaces/' + encodeURIComponent(ws.id) + '/restore',
    { method: 'POST' });
  if (!r || r.error) { status('Error: ' + ((r && r.error) || 'restore failed')); return; }
  status('Workspace restored: ' + ws.name);
  reloadLayout(ws.id);
}
function renderWorkspaces() {
  const list = document.getElementById('cp-ws-list');
  if (!list) return;
  list.innerHTML = workspaces.length ? workspaces.map(w =>
    '<div class="cp-row"><span class="cp-row-text" title="' + esc(w.name) + '">' +
    esc(w.name) + '</span><span class="cp-dim">' + (w.scene_count || 0) + ' scenes</span>' +
    '<button data-ws-restore="' + esc(w.id) + '">Restore</button></div>').join('')
    : '<div class="cp-empty">No workspaces yet. Open the palette and choose ' +
      '"Save current workspace".</div>';
}

// ── card ─────────────────────────────────────────────────────────────
function renderCard() {
  const clip = document.getElementById('cp-clip-list');
  const snip = document.getElementById('cp-snip-list');
  if (!clip) return;
  const q = (document.getElementById('cp-clip-search').value || '').toLowerCase();
  const items = state.clipboard.filter(i => !q || i.text.toLowerCase().includes(q));
  clip.innerHTML = items.length ? items.map(i =>
    '<div class="cp-row"><span class="cp-row-text" title="' + esc(i.text) + '">' +
    (i.pinned ? '📌 ' : '') + esc(i.text.replace(/\n/g, ' ').slice(0, 70)) + '</span>' +
    '<button data-clip-copy="' + i.id + '">Copy</button>' +
    '<button data-clip-pin="' + i.id + '">' + (i.pinned ? 'Unpin' : 'Pin') + '</button>' +
    '<button data-clip-del="' + i.id + '">✕</button></div>').join('')
    : '<div class="cp-empty">Vault is empty. Paste a text above and save it.</div>';
  snip.innerHTML = state.snippets.length ? state.snippets.map(s =>
    '<div class="cp-row"><span class="cp-row-text"><b>' + esc(s.title) + '</b> ' +
    '<code>' + esc(s.trigger) + '</code> ' + esc(s.body.replace(/\n/g, ' ').slice(0, 40)) +
    '</span><button data-snip-copy="' + s.id + '">Copy</button>' +
    '<button data-snip-del="' + s.id + '">✕</button></div>').join('')
    : '<div class="cp-empty">No snippets.</div>';
  document.getElementById('cp-counts').textContent =
    state.clipboard.length + ' in vault · ' + state.snippets.length + ' snippets' +
    (state.clipboard_backend ? '' : ' · no system clipboard: manual entry');
  renderWorkspaces();
}

// ── palette ──────────────────────────────────────────────────────────
function matches(q, text) {
  return q.split(/\s+/).filter(Boolean).every(t => text.toLowerCase().includes(t));
}
function paletteResults(q) {
  q = q.trim().toLowerCase();
  const out = [];
  if (!q || matches(q, 'save current workspace snapshot layout scenes'))
    out.push({ kind: 'Workspace', title: 'Save current workspace',
               hint: 'snapshot scenes + layout', keepOpen: true,
               run: () => openSaveWorkspace() });
  workspaces.forEach(w => {
    if (!q || matches(q, 'workspace restore layout ' + w.name))
      out.push({ kind: 'Workspace', title: 'Workspace: ' + w.name,
                 hint: 'restore layout', run: () => restoreWorkspace(w) });
  });
  state.actions.forEach(a => {
    if (!q || matches(q, a.title + ' ' + a.keywords))
      out.push({ kind: 'Action', title: a.title, hint: a.hint, run: () => runAction(a) });
  });
  state.clipboard.forEach(i => {
    if (!q || matches(q, i.text))
      out.push({ kind: 'Vault', title: i.text.replace(/\n/g, ' ').slice(0, 70),
                 hint: i.pinned ? 'pinned · copy' : 'copy',
                 run: () => copyText(i.text) });
  });
  state.snippets.forEach(s => {
    if (!q || matches(q, s.title + ' ' + s.trigger + ' ' + s.body))
      out.push({ kind: 'Snippet', title: s.title + '  ' + s.trigger,
                 hint: s.body.replace(/\n/g, ' ').slice(0, 50),
                 run: () => copyText(s.body, s.title) });
  });
  return out;
}
function renderPalette() {
  const input = overlay.querySelector('#cp-pal-input');
  if (!input) return;
  flat = paletteResults(input.value);
  if (sel >= flat.length) sel = Math.max(0, flat.length - 1);
  overlay.querySelector('#cp-pal-list').innerHTML = flat.length
    ? flat.map((r, i) =>
        '<div class="cp-pal-item' + (i === sel ? ' sel' : '') + '" data-i="' + i + '">' +
        '<span class="cp-kind">' + r.kind + '</span><span class="cp-pal-title">' +
        esc(r.title) + '</span><span class="cp-pal-hint">' + esc(r.hint) + '</span></div>').join('')
    : '<div class="cp-empty">No results</div>';
  const el = overlay.querySelector('.cp-pal-item.sel');
  if (el && el.scrollIntoView) el.scrollIntoView({ block: 'nearest' });
}
async function runAction(a) {
  const v = await post('run_action', { id: a.id });
  if (!v) return;
  if (v.copy_text) await copyText(v.copy_text, a.title);
  else status(v.message || a.title);
}
function chooseResult(r) {
  if (!r) return;
  if (r.keepOpen) r.run();
  else { closePalette(); r.run(); }
}
function openPalette() {
  if (overlay) { closePalette(); return; }
  overlay = document.createElement('div');
  overlay.className = 'cp-overlay';
  overlay.innerHTML =
    '<div class="cp-pal"><input id="cp-pal-input" placeholder="Search actions, workspaces, vault text or snippets… (↑↓ + Enter, Esc closes)" autocomplete="off">' +
    '<div id="cp-pal-list"></div>' +
    '<div class="cp-pal-foot">Alt+Space / Ctrl+K opens and closes · Enter runs or copies</div></div>';
  document.body.appendChild(overlay);
  sel = 0; renderPalette();
  loadWorkspaces();
  const input = overlay.querySelector('#cp-pal-input');
  input.focus();
  input.addEventListener('input', () => { sel = 0; renderPalette(); });
  input.addEventListener('keydown', e => {
    if (e.key === 'ArrowDown') { e.preventDefault(); sel = Math.min(sel + 1, flat.length - 1); renderPalette(); }
    else if (e.key === 'ArrowUp') { e.preventDefault(); sel = Math.max(sel - 1, 0); renderPalette(); }
    else if (e.key === 'Enter') { e.preventDefault(); chooseResult(flat[sel]); }
    else if (e.key === 'Escape') { e.preventDefault(); closePalette(); }
  });
  overlay.addEventListener('click', e => {
    const item = e.target.closest('.cp-pal-item');
    if (item) chooseResult(flat[+item.dataset.i]);
    else if (e.target === overlay) closePalette();
  });
}
function openPaletteOnly() { if (!overlay) openPalette(); }
function closePalette() { if (overlay) { overlay.remove(); overlay = null; } }

// Inline name input inside the palette: native dialogs are blocked in the host.
function openSaveWorkspace() {
  if (!overlay) openPaletteOnly();
  if (!overlay) return;
  const pal = overlay.querySelector('.cp-pal');
  pal.innerHTML =
    '<input id="cp-ws-name" placeholder="Workspace name… (Enter saves, Esc cancels)" ' +
    'maxlength="80" autocomplete="off">' +
    '<div class="cp-pal-foot" id="cp-ws-foot">Saves the scenes, the active scene and ' +
    'the widget layout. OS windows are not included.</div>';
  const input = pal.querySelector('#cp-ws-name');
  input.focus();
  input.addEventListener('keydown', async e => {
    if (e.key === 'Escape') { e.preventDefault(); closePalette(); return; }
    if (e.key !== 'Enter') return;
    e.preventDefault();
    const name = input.value.trim();
    const foot = pal.querySelector('#cp-ws-foot');
    if (!name) { foot.textContent = 'Give the workspace a name first.'; return; }
    const r = await apiFetch('/api/workspaces', {
      method: 'POST', headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ name }) });
    if (!r || r.error) {
      foot.textContent = 'Error: ' + ((r && r.error) || 'save failed');
      return;
    }
    closePalette();
    status('Workspace saved: ' + name);
    loadWorkspaces();
  });
}

// ── host hotkey ──────────────────────────────────────────────────────
function isPaletteAction(data) {
  if (!data) return true;
  if (typeof data === 'string') return data.toLowerCase().includes('palette');
  if (data.palette === true || data.open_palette === true) return true;
  const named = data.action || data.pending || data.pending_action || data.name || data.type;
  if (!named) return true;
  return String(named).toLowerCase().includes('palette');
}
let lastHostHotkeyAt = 0;
function onHostHotkey(data) {
  if (!isPaletteAction(data)) return;
  // One host press may arrive on both channels (socket + CustomEvent);
  // toggling twice would cancel itself out.
  const now = Date.now();
  if (now - lastHostHotkeyAt < 300) return;
  lastHostHotkeyAt = now;
  openPalette();
  // The host also leaves the action pending for a suspended renderer;
  // consume it so a later page load does not reopen the palette.
  apiFetch('/api/window/pending-action');
}
function attachSocketHandlers(tries) {
  const socket = window.__socket;
  if (socket && !socket.__cpAttached) {
    socket.__cpAttached = true;
    socket.on('host_hotkey', onHostHotkey);
    socket.on('workspace_restored', data => {
      status('Workspace restored: ' + ((data && data.name) || ''));
      reloadLayout(data && data.id);
      loadWorkspaces();
    });
    return;
  }
  if (!socket && tries > 0) setTimeout(() => attachSocketHandlers(tries - 1), 250);
}
async function checkPendingAction() {
  // A --palette launch starts the app with the palette requested before this
  // script existed; ask once on load. Any other answer (or no such route
  // yet) is ignored.
  const r = await apiFetch('/api/window/pending-action');
  if (r && !r.error && isPaletteAction(r) &&
      (r.action || r.pending || r.pending_action || r.palette || r.open_palette ||
       typeof r === 'string')) {
    lastHostHotkeyAt = Date.now();
    openPaletteOnly();
  }
}

// ── init ─────────────────────────────────────────────────────────────
function init() {
  const widget = document.querySelector('.ext-command_palette');
  if (!widget || widget.dataset.cpInit) return;
  widget.dataset.cpInit = '1';
  widget.innerHTML =
    '<div class="cp-wrap">' +
    '<div class="cp-head"><b>⌘ Command Palette</b><span id="cp-counts"></span></div>' +
    '<button id="cp-open" class="cp-open">Open palette&nbsp; <kbd>Alt+Space</kbd> <kbd>Ctrl+K</kbd></button>' +
    '<div id="cp-status" class="cp-status">Search actions, workspaces, vault and snippets without the mouse.</div>' +
    '<div class="cp-sec">Workspaces</div>' +
    '<div id="cp-ws-list" class="cp-list"></div>' +
    '<div class="cp-sec">Clipboard Vault</div>' +
    '<textarea id="cp-clip-input" rows="2" placeholder="Paste here (Ctrl+V) or type a text to save in the vault…"></textarea>' +
    '<div class="cp-bar"><button id="cp-clip-add" class="cp-primary">Save to vault</button>' +
    '<input id="cp-clip-search" placeholder="Search vault…">' +
    '<button id="cp-clip-clear">Clear (keeps pinned)</button></div>' +
    '<div id="cp-clip-list" class="cp-list"></div>' +
    '<div class="cp-sec">Snippets <span class="cp-dim">variables: {date} {time} {datetime}</span></div>' +
    '<div class="cp-bar"><input id="cp-snip-title" placeholder="Title">' +
    '<input id="cp-snip-trigger" placeholder="Trigger (;sign)"></div>' +
    '<textarea id="cp-snip-body" rows="2" placeholder="Snippet text…"></textarea>' +
    '<div class="cp-bar"><button id="cp-snip-add" class="cp-primary">Create snippet</button></div>' +
    '<div id="cp-snip-list" class="cp-list"></div></div>';

  document.getElementById('cp-open').addEventListener('click', openPalette);
  document.addEventListener('keydown', e => {
    const altSpace = e.altKey && (e.code === 'Space' || e.key === ' ');
    const ctrlK = (e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'k';
    if (altSpace || ctrlK) { e.preventDefault(); openPalette(); }
  });
  window.addEventListener('coreframe:hotkey', e => onHostHotkey(e.detail));
  attachSocketHandlers(40);
  document.getElementById('cp-clip-add').addEventListener('click', async () => {
    const ta = document.getElementById('cp-clip-input');
    if (!ta.value.trim()) { status('Paste or type a text first.'); return; }
    await post('clipboard_add', { text: ta.value, source: 'manual' });
    ta.value = ''; status('Saved to the vault.');
  });
  document.getElementById('cp-clip-input').addEventListener('paste', () =>
    setTimeout(() => status('Text pasted: press "Save to vault".'), 0));
  document.getElementById('cp-clip-search').addEventListener('input', renderCard);
  document.getElementById('cp-clip-clear').addEventListener('click', () => post('clipboard_clear'));
  document.getElementById('cp-snip-add').addEventListener('click', async () => {
    const t = document.getElementById('cp-snip-title'),
          tr = document.getElementById('cp-snip-trigger'),
          b = document.getElementById('cp-snip-body');
    const v = await post('snippet_create', { title: t.value, trigger: tr.value, body: b.value });
    if (v) { t.value = tr.value = b.value = ''; status('Snippet created.'); }
  });
  widget.addEventListener('click', e => {
    const btn = e.target.closest('button'); if (!btn) return;
    const d = btn.dataset;
    if (d.wsRestore) { const w = workspaces.find(x => x.id === d.wsRestore); if (w) restoreWorkspace(w); }
    else if (d.clipCopy) { const i = state.clipboard.find(x => x.id === +d.clipCopy); if (i) copyText(i.text); }
    else if (d.clipPin) post('clipboard_pin', { id: +d.clipPin });
    else if (d.clipDel) post('clipboard_delete', { id: +d.clipDel });
    else if (d.snipCopy) { const s = state.snippets.find(x => x.id === +d.snipCopy); if (s) copyText(s.body, s.title); }
    else if (d.snipDel) post('snippet_delete', { id: +d.snipDel });
  });

  window.commandPalette = { open: openPaletteOnly, toggle: openPalette, close: closePalette };
  apiFetch(API + 'get_state').then(r => {
    if (r && r.value) {
      state = r.value; renderCard();
      if (overlay) renderPalette();
    } else if (r && r.error) status('Error: ' + r.error);
  });
  loadWorkspaces();
  checkPendingAction();
}
(function wait() {
  if (typeof apiFetch !== 'undefined' && document.querySelector('.ext-command_palette')) init();
  else setTimeout(wait, 250);
})();
