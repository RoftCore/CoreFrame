// Blitz presentation-shell shims. Loaded before socket.io so its XHR probe survives.
(function () {
  'use strict';
  var ua = '';
  try { ua = String(navigator.userAgent || ''); } catch (e) {}
  if (ua.indexOf('Blitz') === -1) return;
  window.__CF_BLITZ = true;
  if (typeof window.globalThis === 'undefined') window.globalThis = window;
  if (typeof window.self === 'undefined') window.self = window;
  try {
    if (navigator) {
      if (typeof navigator.platform === 'undefined') {
        Object.defineProperty(navigator, 'platform', { value: 'Win32', configurable: true });
      }
      if (typeof navigator.vendor === 'undefined') {
        Object.defineProperty(navigator, 'vendor', { value: '', configurable: true });
      }
      if (typeof navigator.language === 'undefined') {
        Object.defineProperty(navigator, 'language', { value: 'en-US', configurable: true });
      }
      if (typeof navigator.languages === 'undefined') {
        Object.defineProperty(navigator, 'languages', { value: ['en-US'], configurable: true });
      }
      if (typeof navigator.maxTouchPoints === 'undefined') {
        Object.defineProperty(navigator, 'maxTouchPoints', { value: 0, configurable: true });
      }
      if (typeof navigator.hardwareConcurrency === 'undefined') {
        Object.defineProperty(navigator, 'hardwareConcurrency', { value: 4, configurable: true });
      }
    }
  } catch (e) {}

  function noop() {}
  var nativeFetch = window.fetch ? window.fetch.bind(window) : null;
  var NativeResponse = window.Response;
  window.__cfBlitzNativeFetch = nativeFetch;

  if (typeof window.AbortController === 'undefined') {
    window.AbortController = function AbortController() {
      this.signal = { aborted: false, addEventListener: noop, removeEventListener: noop };
    };
    window.AbortController.prototype.abort = function () {
      this.signal.aborted = true;
    };
  }

  // socket.io's module-level feature probes construct an XMLHttpRequest even
  // though CoreFrame replaces io() below and never uses its transports.
  if (typeof window.XMLHttpRequest === 'undefined') {
    function XMLHttpRequest() {
      this.readyState = 0;
      this.status = 0;
      this.statusText = '';
      this.responseType = '';
      this.response = '';
      this.responseText = '';
      this.withCredentials = false;
      this.timeout = 0;
    }
    XMLHttpRequest.prototype.open = function (method, url, async) {
      this.method = method;
      this.url = url;
      this.async = async !== false;
      this.readyState = 1;
    };
    XMLHttpRequest.prototype.setRequestHeader = noop;
    XMLHttpRequest.prototype.getResponseHeader = function () { return null; };
    XMLHttpRequest.prototype.getAllResponseHeaders = function () { return ''; };
    XMLHttpRequest.prototype.overrideMimeType = noop;
    XMLHttpRequest.prototype.addEventListener = noop;
    XMLHttpRequest.prototype.removeEventListener = noop;
    XMLHttpRequest.prototype.abort = noop;
    XMLHttpRequest.prototype.send = function () {
      this.readyState = 4;
      if (typeof this.onreadystatechange === 'function') {
        try { this.onreadystatechange(); } catch (e) {}
      }
      if (typeof this.onerror === 'function') {
        try { this.onerror(); } catch (e) {}
      }
    };
    window.XMLHttpRequest = XMLHttpRequest;
  }

  function memoryStorage() {
    var data = {};
    return {
      getItem: function (key) {
        key = String(key);
        return Object.prototype.hasOwnProperty.call(data, key) ? data[key] : null;
      },
      setItem: function (key, value) { data[String(key)] = String(value); },
      removeItem: function (key) { delete data[String(key)]; },
      clear: function () { data = {}; },
      key: function (index) {
        var keys = Object.keys(data);
        return index >= 0 && index < keys.length ? keys[index] : null;
      },
      get length() { return Object.keys(data).length; }
    };
  }
  try {
    if (typeof window.localStorage === 'undefined') {
      Object.defineProperty(window, 'localStorage', { value: memoryStorage(), configurable: true });
    }
    if (typeof window.sessionStorage === 'undefined') {
      Object.defineProperty(window, 'sessionStorage', { value: memoryStorage(), configurable: true });
    }
  } catch (e) {
    if (typeof window.localStorage === 'undefined') window.localStorage = memoryStorage();
    if (typeof window.sessionStorage === 'undefined') window.sessionStorage = memoryStorage();
  }

  // Feather (and several extensions) parse SVG fragments with DOMParser.
  // Blitz can build the same detached tree through innerHTML.
  if (typeof window.DOMParser === 'undefined') {
    function DOMParser() {}
    DOMParser.prototype.parseFromString = function (markup, type) {
      var container = document.createElement('div');
      container.innerHTML = String(markup);
      return {
        documentElement: container.firstElementChild,
        body: container,
        querySelector: function (selector) { return container.querySelector(selector); },
        querySelectorAll: function (selector) { return container.querySelectorAll(selector); },
        getElementById: function (id) { return container.querySelector('#' + id); },
        getElementsByTagName: function (tag) { return container.getElementsByTagName(tag); }
      };
    };
    window.DOMParser = DOMParser;
  }

  if (typeof window.Image === 'undefined') {
    window.Image = function Image() { return document.createElement('img'); };
  }
  if (typeof window.matchMedia === 'undefined') {
    window.matchMedia = function (query) {
      return {
        matches: false, media: String(query), onchange: null,
        addListener: noop, removeListener: noop,
        addEventListener: noop, removeEventListener: noop, dispatchEvent: noop
      };
    };
  }
  if (typeof window.devicePixelRatio === 'undefined') window.devicePixelRatio = 1;

  // Blitz renders the DOM but has no 2D canvas backend yet. A no-op context
  // keeps canvas-based extensions initializing; drawing itself stays blank.
  // The small transparent PNG also keeps toDataURL() consumers from throwing.
  try {
    var probeCanvas = document.createElement('canvas');
    var canvasProto = Object.getPrototypeOf(probeCanvas);
    if (canvasProto && typeof canvasProto.getContext !== 'function') {
      var noop = function () { return undefined; };
      canvasProto.getContext = function (kind) {
        if (kind !== '2d') return null;
        if (this.__cfBlitzCtx) return this.__cfBlitzCtx;
        var ctx = { canvas: this, imageSmoothingEnabled: true, lineCap: 'butt', lineJoin: 'miter',
          lineWidth: 1, globalAlpha: 1, font: '10px sans-serif', textAlign: 'start',
          textBaseline: 'alphabetic', fillStyle: '#000', strokeStyle: '#000' };
        var methods = ['beginPath', 'closePath', 'moveTo', 'lineTo', 'stroke', 'fill', 'arc',
          'arcTo', 'rect', 'clearRect', 'fillRect', 'strokeRect', 'drawImage', 'scale',
          'translate', 'rotate', 'save', 'restore', 'fillText', 'strokeText', 'clip',
          'setLineDash', 'setTransform', 'transform', 'resetTransform', 'putImageData'];
        for (var i = 0; i < methods.length; i++) ctx[methods[i]] = noop;
        ctx.measureText = function (text) { return { width: String(text).length * 7 }; };
        ctx.getLineDash = function () { return []; };
        ctx.createLinearGradient = function () { return { addColorStop: noop }; };
        ctx.createRadialGradient = function () { return { addColorStop: noop }; };
        ctx.createPattern = function () { return null; };
        ctx.getImageData = function (x, y, w, h) {
          var width = Math.max(1, w | 0), height = Math.max(1, h | 0);
          return { width: width, height: height, data: new Uint8ClampedArray(width * height * 4) };
        };
        this.__cfBlitzCtx = ctx;
        return ctx;
      };
      canvasProto.toDataURL = function () {
        return 'data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=';
      };
      canvasProto.toBlob = function (callback) {
        if (typeof callback === 'function') callback(null);
      };
    }
  } catch (e) {}

  // Blitz has no intersection events yet. Reporting every observed target as
  // visible is the useful approximation for lazy assets and poll visibility.
  if (typeof window.IntersectionObserver === 'undefined') {
    function IntersectionObserver(callback) {
      this.callback = callback;
      this.targets = [];
      this.scheduled = false;
    }
    IntersectionObserver.prototype.observe = function (target) {
      if (this.targets.indexOf(target) === -1) this.targets.push(target);
      var self = this;
      if (this.scheduled) return;
      this.scheduled = true;
      setTimeout(function () {
        self.scheduled = false;
        if (!self.targets.length || typeof self.callback !== 'function') return;
        var entries = [];
        for (var i = 0; i < self.targets.length; i++) {
          var target = self.targets[i];
          var rect = {};
          try { rect = target.getBoundingClientRect(); } catch (e) {}
          entries.push({ target: target, isIntersecting: true, intersectionRatio: 1, boundingClientRect: rect });
        }
        try { self.callback(entries, self); } catch (e) { console.error('[BLITZ] IntersectionObserver callback failed', e); }
      }, 0);
    };
    IntersectionObserver.prototype.unobserve = function (target) {
      var i = this.targets.indexOf(target);
      if (i !== -1) this.targets.splice(i, 1);
    };
    IntersectionObserver.prototype.disconnect = function () { this.targets = []; };
    IntersectionObserver.prototype.takeRecords = function () { return []; };
    window.IntersectionObserver = IntersectionObserver;
  }

  if (typeof window.ResizeObserver === 'undefined') {
    function ResizeObserver(callback) {
      this.callback = callback;
      this.targets = [];
      this.sizes = [];
      this.timer = null;
    }
    ResizeObserver.prototype.check = function () {
      var entries = [];
      for (var i = 0; i < this.targets.length; i++) {
        var target = this.targets[i];
        var rect = target.getBoundingClientRect();
        var size = Math.round(rect.width) + 'x' + Math.round(rect.height);
        if (this.sizes[i] === size) continue;
        this.sizes[i] = size;
        entries.push({
          target: target, contentRect: rect,
          borderBoxSize: [{ inlineSize: rect.width, blockSize: rect.height }],
          contentBoxSize: [{ inlineSize: rect.width, blockSize: rect.height }]
        });
      }
      if (entries.length && typeof this.callback === 'function') this.callback(entries, this);
    };
    ResizeObserver.prototype.observe = function (target) {
      if (this.targets.indexOf(target) !== -1) return;
      this.targets.push(target);
      this.sizes.push('');
      if (!this.timer) {
        var self = this;
        this.timer = setInterval(function () { self.check(); }, 500);
        setTimeout(function () { self.check(); }, 0);
      }
    };
    ResizeObserver.prototype.unobserve = function (target) {
      var i = this.targets.indexOf(target);
      if (i !== -1) { this.targets.splice(i, 1); this.sizes.splice(i, 1); }
      if (!this.targets.length && this.timer) { clearInterval(this.timer); this.timer = null; }
    };
    ResizeObserver.prototype.disconnect = function () {
      if (this.timer) clearInterval(this.timer);
      this.timer = null;
      this.targets = [];
      this.sizes = [];
    };
    window.ResizeObserver = ResizeObserver;
  }

  // Several extensions use MutationObserver only to notice that their card was
  // replaced or repainted. A shared polling observer preserves that behavior.
  if (typeof window.MutationObserver === 'undefined') {
    var observers = [];
    var observerTimer = null;
    function signature(target) {
      var elements = 0;
      try { elements = target.querySelectorAll('*').length; } catch (e) {}
      var text = 0;
      try { text = (target.textContent || '').length; } catch (e) {}
      var html = 0;
      if (target !== document.body && target !== document.documentElement) {
        try { html = (target.innerHTML || '').length; } catch (e) {}
      }
      return elements + ':' + text + ':' + html;
    }
    function tickObservers() {
      for (var i = 0; i < observers.length; i++) {
        var observer = observers[i];
        var records = [];
        for (var j = 0; j < observer.targets.length; j++) {
          var item = observer.targets[j];
          var sig = signature(item.target);
          if (sig === item.signature) continue;
          item.signature = sig;
          records.push({
            type: 'childList',
            target: item.target,
            addedNodes: [item.target],
            removedNodes: [],
            attributeName: null,
            oldValue: null
          });
        }
        if (records.length) {
          try { observer.callback(records, observer); } catch (e) { console.error('[BLITZ] MutationObserver callback failed', e); }
        }
      }
    }
    function MutationObserver(callback) {
      this.callback = callback;
      this.targets = [];
    }
    MutationObserver.prototype.observe = function (target) {
      for (var i = 0; i < this.targets.length; i++) {
        if (this.targets[i].target === target) {
          this.targets[i].signature = signature(target);
          return;
        }
      }
      this.targets.push({ target: target, signature: signature(target) });
      if (observers.indexOf(this) === -1) observers.push(this);
      if (!observerTimer) observerTimer = setInterval(tickObservers, 300);
    };
    MutationObserver.prototype.unobserve = function (target) {
      for (var i = 0; i < this.targets.length; i++) {
        if (this.targets[i].target === target) { this.targets.splice(i, 1); break; }
      }
    };
    MutationObserver.prototype.disconnect = function () { this.targets = []; };
    MutationObserver.prototype.takeRecords = function () { return []; };
    window.MutationObserver = MutationObserver;
  }

  // blitz-vibey-script's fetch is GET/HEAD only and sends no headers. Keep the
  // native GET for assets, and tunnel every /api call through the host bridge.
  var tokenCache = '';
  function getToken() {
    if (tokenCache) return Promise.resolve(tokenCache);
    return nativeFetch('/api/token').then(function (res) { return res.json(); }).then(function (data) {
      tokenCache = data.token || '';
      return tokenCache;
    });
  }
  function normalizeHeaders(input) {
    var out = {};
    if (!input) return out;
    if (typeof input.forEach === 'function' && typeof input.entries === 'function' &&
        !Array.isArray(input)) {
      var it = input.entries();
      var step;
      while (!(step = it.next()).done) {
        if (step.value && step.value.length >= 2) out[String(step.value[0])] = String(step.value[1]);
      }
      return out;
    }
    if (Array.isArray(input)) {
      for (var i = 0; i < input.length; i++) {
        if (input[i] && input[i].length >= 2) out[String(input[i][0])] = String(input[i][1]);
      }
      return out;
    }
    for (var key in input) {
      if (Object.prototype.hasOwnProperty.call(input, key)) out[key] = String(input[key]);
    }
    return out;
  }
  function pathOf(url) {
    var value = String(url || '');
    var scheme = value.indexOf('://');
    if (scheme !== -1) {
      var slash = value.indexOf('/', scheme + 3);
      return slash === -1 ? '/' : value.slice(slash);
    }
    return value;
  }
  function bodyText(body) {
    if (body === undefined || body === null) return '';
    if (typeof body === 'string') return body;
    if (typeof URLSearchParams !== 'undefined' && body instanceof URLSearchParams) return body.toString();
    if (typeof FormData !== 'undefined' && body instanceof FormData) {
      throw new TypeError('Blitz fetch does not support FormData');
    }
    return String(body);
  }
  function bridgeFetch(input, init) {
    init = init || {};
    var url = (input && typeof input === 'object' && input.url) ? input.url : String(input);
    var path = pathOf(url);
    var method = String(init.method || (input && input.method) || 'GET').toUpperCase();
    var headers = normalizeHeaders(init.headers || (input && input.headers));
    var body = '';
    try { body = bodyText(init.body); } catch (e) { return Promise.reject(e); }
    var token = headers['X-CoreFrame-Token'] || headers['x-coreframe-token'] || tokenCache;

    var tokenReady = token ? Promise.resolve(token) : getToken();
    return tokenReady.then(function (tokenValue) {
      token = tokenValue || '';
      if (!headers['X-CoreFrame-Token']) headers['X-CoreFrame-Token'] = token;
      var query = 'token=' + encodeURIComponent(token) +
        '&path=' + encodeURIComponent(path) +
        '&method=' + encodeURIComponent(method) +
        '&headers=' + encodeURIComponent(JSON.stringify(headers)) +
        '&body=' + encodeURIComponent(body);
      return nativeFetch('/api/blitz/call?' + query).then(function (res) {
        return res.text().then(function (text) {
          if (!res.ok) {
            return new NativeResponse(text, { status: res.status, headers: { 'Content-Type': 'application/json' } });
          }
          var wrapped;
          try { wrapped = JSON.parse(text); }
          catch (e) { throw new TypeError('Blitz bridge returned invalid JSON'); }
          var responseHeaders = {};
          if (wrapped.content_type) responseHeaders['Content-Type'] = wrapped.content_type;
          return new NativeResponse(wrapped.body === undefined ? '' : String(wrapped.body), {
            status: wrapped.status || 200,
            headers: responseHeaders,
            url: path
          });
        });
      });
    });
  }

  if (nativeFetch) {
    window.fetch = function (input, init) {
      var url = (input && typeof input === 'object' && input.url) ? input.url : String(input);
      var path = pathOf(url);
      var direct = path.indexOf('/api/') !== 0 ||
        path === '/api/token' || path === '/api/health' ||
        path === '/api/debug.js' || path.indexOf('/api/blitz/call') === 0;
      if (direct) return nativeFetch(input, init);
      return bridgeFetch(input, init);
    };
  }
  try {
    if (window.location && typeof window.location.reload !== 'function') {
      window.location.reload = function () {
        fetch('/api/blitz/reload', { method: 'POST' }).catch(function () {});
      };
    }
  } catch (e) {}

  // Blitz does not execute script elements appended after parsing. Fetch and
  // evaluate them here so extensions can load their own vendor scripts.
  try {
    var probeNode = document.createElement('script');
    var nodeProto = Object.getPrototypeOf(probeNode);
    while (nodeProto && !Object.getOwnPropertyDescriptor(nodeProto, 'appendChild')) {
      nodeProto = Object.getPrototypeOf(nodeProto);
    }
    if (nodeProto) {
      var nativeAppendChild = nodeProto.appendChild;
      nodeProto.appendChild = function (child) {
        var result = nativeAppendChild.call(this, child);
        if (!child || String(child.tagName || '').toUpperCase() !== 'SCRIPT' || child.__cfBlitzLoaded) {
          return result;
        }
        child.__cfBlitzLoaded = true;
        var src = child.src || (child.getAttribute && child.getAttribute('src')) || '';
        var isModule = String(child.type || '').toLowerCase() === 'module';
        function fail(err) {
          if (typeof child.onerror === 'function') {
            try { child.onerror(err); } catch (e) { console.error('[BLITZ] dynamic script onerror failed', e); }
          } else {
            console.warn('[BLITZ] dynamic script failed: ' + src, err);
          }
        }
        function finish() {
          if (typeof child.onload === 'function') {
            try { child.onload(); } catch (e) { console.error('[BLITZ] dynamic script onload failed', e); }
          }
        }
        function run(code) {
          if (isModule) (new Function('"use strict";\n' + code + '\n//# sourceURL=' + src))();
          else (0, eval)(code + '\n//# sourceURL=' + src);
        }
        if (src) {
          fetch(src).then(function (res) {
            if (!res.ok) throw new Error('HTTP ' + res.status + ' for ' + src);
            return res.text();
          }).then(function (code) {
            try { run(code); } catch (e) { fail(e); return; }
            finish();
          }).catch(fail);
        } else {
          var inline = child.textContent || '';
          if (!inline) return result;
          try { run(inline); } catch (e) { fail(e); return; }
          finish();
        }
        return result;
      };
    }
  } catch (e) {}

  window.__cfBlitzLoadScript = function (extId, src, isModule) {
    return fetch(src).then(function (res) {
      if (!res.ok) throw new Error('HTTP ' + res.status + ' loading ' + src);
      return res.text();
    }).then(function (code) {
      var suffix = '\n//# sourceURL=' + src;
      if (isModule) {
        (new Function('"use strict";\n' + code + suffix))();
      } else {
        (0, eval)(code + suffix);
      }
      if (typeof cfNotifyCardRerender === 'function') cfNotifyCardRerender(extId);
    }).catch(function (err) {
      console.warn('[EXT] Failed to load ' + src, err);
    });
  };

  window.__cfBlitzLoadStyle = function (extId, href) {
    window.__cfBlitzStyles = window.__cfBlitzStyles || {};
    if (window.__cfBlitzStyles[href]) return Promise.resolve();
    window.__cfBlitzStyles[href] = true;
    return fetch(href).then(function (res) {
      if (!res.ok) throw new Error('HTTP ' + res.status + ' loading ' + href);
      return res.text();
    }).then(function (css) {
      var style = document.createElement('style');
      style.setAttribute('data-cf-blitz', extId);
      style.textContent = css;
      document.head.appendChild(style);
    }).catch(function (err) {
      delete window.__cfBlitzStyles[href];
      console.warn('[EXT] Failed to load CSS for ' + extId + ': ' + href, err);
    });
  };
})();
