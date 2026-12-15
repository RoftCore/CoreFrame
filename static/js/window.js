// ── Window mode state & F11 ───────────────────────────────────────

let currentWindowMode = new URLSearchParams(window.location.search).get('mode') || 'windowed';

function applyStartupMode() {
  var done = function () {
    try { var ae = document.activeElement; if (ae && typeof ae.blur === 'function') ae.blur(); } catch (e) {}
    document.body.classList.remove('booting');
  };
  setTimeout(done, 250);
}

function applyWindowModeFallback(mode) {
  if (mode === 'fullscreen') {
    if (document.fullscreenElement) document.exitFullscreen().catch(function(){});
    else document.documentElement.requestFullscreen().catch(function(){});
  } else {
    if (document.fullscreenElement) document.exitFullscreen().catch(function(){});
  }
}

function updateUrlMode(mode) {
  const url = new URL(window.location);
  url.searchParams.set('mode', mode);
  window.history.replaceState({}, '', url);
}

document.addEventListener('keydown', (e) => {
  if (e.key === 'F11') {
    e.preventDefault();
    const next = currentWindowMode === 'fullscreen' ? 'windowed' : 'fullscreen';
    cfSetWindowMode(next).then(function(applied) {
      if (applied === null) {
        // No host (page opened outside CoreFrame): fall back to the browser.
        applyWindowModeFallback(next);
        currentWindowMode = next;
        updateUrlMode(next);
        return;
      }
      currentWindowMode = next;
      updateUrlMode(next);
      if (!applied && next !== 'fullscreen') showToast('Restart CoreFrame to apply');
    });
  }
});

// ── Minimize window ───────────────────────────────────────────────

document.getElementById('btn-minimize').addEventListener('click', function () {
  cfMinimizeWindow();
});

// ── Settings button (placeholder) ─────────────────────────────────

const settingsBtn = document.getElementById('btn-settings');
