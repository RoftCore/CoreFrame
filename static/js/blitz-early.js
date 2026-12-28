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

  function BlitzFile(parts, name, options) {
    this.name = String(name || '');
    this.type = (options && options.type) || '';
    this.lastModified = (options && options.lastModified) || Date.now();
    this.__cfBlitzData = '';
    this.size = 0;
    if (Array.isArray(parts)) {
      var text = '';
      for (var i = 0; i < parts.length; i++) {
        if (typeof parts[i] === 'string') text += parts[i];
      }
      try {
        var encoded = unescape(encodeURIComponent(text));
        this.size = encoded.length;
        this.__cfBlitzData = btoa(encoded);
      } catch (e) {}
    }
  }
  if (typeof window.File === 'undefined') window.File = BlitzFile;

  function fileFromHost(info) {
    var file = new BlitzFile([], info.name, info);
    file.size = info.size || 0;
    file.type = info.type || 'application/octet-stream';
    file.lastModified = info.lastModified || Date.now();
    file.__cfBlitzData = info.data || '';
    return file;
  }

  function FileReader() {
    this.readyState = 0;
    this.result = null;
    this.error = null;
    this.onload = null;
    this.onerror = null;
    this.onloadend = null;
    this.onabort = null;
    this.__listeners = {};
  }
  FileReader.prototype.addEventListener = function (type, handler) {
    if (typeof handler !== 'function') return;
    (this.__listeners[type] = this.__listeners[type] || []).push(handler);
  };
  FileReader.prototype.removeEventListener = function (type, handler) {
    var list = this.__listeners[type] || [];
    var i = list.indexOf(handler);
    if (i !== -1) list.splice(i, 1);
  };
  FileReader.prototype._fire = function (type) {
    var event = { type: type, target: this, currentTarget: this };
    var handler = this['on' + type];
    if (typeof handler === 'function') {
      try { handler.call(this, event); } catch (e) { console.error('[BLITZ] FileReader handler failed', e); }
    }
    var list = this.__listeners[type] || [];
    for (var i = 0; i < list.length; i++) {
      try { list[i].call(this, event); } catch (e) { console.error('[BLITZ] FileReader listener failed', e); }
    }
  };
  FileReader.prototype._done = function (result) {
    this.result = result;
    this.readyState = 2;
    this._fire('load');
    this._fire('loadend');
  };
  FileReader.prototype._fail = function () {
    this.error = { name: 'NotReadableError', message: 'The file could not be read' };
    this.readyState = 2;
    this._fire('error');
    this._fire('loadend');
  };
  FileReader.prototype.readAsDataURL = function (file) {
    var self = this;
    this.readyState = 1;
    this.result = null;
    setTimeout(function () {
      if (!file || typeof file.__cfBlitzData !== 'string') { self._fail(); return; }
      self._done('data:' + (file.type || 'application/octet-stream') +
        ';base64,' + file.__cfBlitzData);
    }, 0);
  };
  FileReader.prototype._bytes = function (file) {
    var binary = atob(file.__cfBlitzData || '');
    var bytes = new Uint8Array(binary.length);
    for (var i = 0; i < binary.length; i++) bytes[i] = binary.charCodeAt(i);
    return bytes;
  };
  FileReader.prototype.readAsArrayBuffer = function (file) {
    var self = this;
    this.readyState = 1;
    this.result = null;
    setTimeout(function () {
      try {
        if (!file || typeof file.__cfBlitzData !== 'string') throw new Error('missing data');
        self._done(self._bytes(file).buffer);
      } catch (e) { self._fail(); }
    }, 0);
  };
  FileReader.prototype.readAsText = function (file) {
    var self = this;
    this.readyState = 1;
    this.result = null;
    setTimeout(function () {
      try {
        if (!file || typeof file.__cfBlitzData !== 'string') throw new Error('missing data');
        var bytes = self._bytes(file);
        var text;
        try { text = new TextDecoder('utf-8').decode(bytes); }
        catch (e) { text = decodeURIComponent(escape(atob(file.__cfBlitzData || ''))); }
        self._done(text);
      } catch (e) { self._fail(); }
    }, 0);
  };
  FileReader.prototype.readAsBinaryString = function (file) {
    var self = this;
    this.readyState = 1;
    this.result = null;
    setTimeout(function () {
      try {
        if (!file || typeof file.__cfBlitzData !== 'string') throw new Error('missing data');
        self._done(atob(file.__cfBlitzData));
      } catch (e) { self._fail(); }
    }, 0);
  };
  FileReader.prototype.abort = function () {
    this.readyState = 2;
    this._fire('abort');
    this._fire('loadend');
  };
  FileReader.prototype.EMPTY = 0;
  FileReader.prototype.LOADING = 1;
  FileReader.prototype.DONE = 2;
  FileReader.EMPTY = 0;
  FileReader.LOADING = 1;
  FileReader.DONE = 2;
  if (typeof window.FileReader === 'undefined') window.FileReader = FileReader;
  if (typeof window.URL !== 'undefined' && typeof URL.createObjectURL !== 'function') {
    URL.createObjectURL = function (file) {
      if (file && typeof file.__cfBlitzData === 'string') {
        return 'data:' + (file.type || 'application/octet-stream') +
          ';base64,' + file.__cfBlitzData;
      }
      return '';
    };
    URL.revokeObjectURL = noop;
  }

  // Synthetic events: Blitz dispatches native events itself but does not expose
  // Element.dispatchEvent, so record listeners and replay them for extensions.
  try {
    var eventNodeProto = Object.getPrototypeOf(document.createElement('div'));
    while (eventNodeProto && !Object.getOwnPropertyDescriptor(eventNodeProto, 'addEventListener')) {
      eventNodeProto = Object.getPrototypeOf(eventNodeProto);
    }
    if (eventNodeProto) {
      var nativeAdd = eventNodeProto.addEventListener;
      var nativeRemove = eventNodeProto.removeEventListener;
      if (typeof nativeAdd === 'function') {
        eventNodeProto.addEventListener = function (type, handler, options) {
          if (typeof handler === 'function') {
            var map = this.__cfBlitzListeners || (this.__cfBlitzListeners = {});
            var list = map[type] || (map[type] = []);
            if (list.indexOf(handler) === -1) list.push(handler);
          }
          return nativeAdd.call(this, type, handler, options);
        };
      }
      if (typeof nativeRemove === 'function') {
        eventNodeProto.removeEventListener = function (type, handler) {
          var map = this.__cfBlitzListeners;
          var list = map && map[type];
          var i = list ? list.indexOf(handler) : -1;
          if (i !== -1) list.splice(i, 1);
          return nativeRemove.call(this, type, handler);
        };
      }
      if (typeof eventNodeProto.dispatchEvent !== 'function') {
        eventNodeProto.dispatchEvent = function (event) {
          if (!event || !event.type) return true;
          var type = event.type;
          try { event.target = this; event.currentTarget = this; } catch (e) {}
          var handler = this['on' + type];
          if (typeof handler === 'function') {
            try { handler.call(this, event); } catch (e) { console.error('[BLITZ] event handler failed', e); }
          }
          var list = (this.__cfBlitzListeners && this.__cfBlitzListeners[type]) || [];
          for (var i = 0; i < list.length; i++) {
            try { list[i].call(this, event); } catch (e) { console.error('[BLITZ] event listener failed', e); }
          }
          return !event.defaultPrevented;
        };
      }
    }
  } catch (e) {}

  try {
    window.CustomEvent = function CustomEvent(type, init) {
      this.type = String(type);
      this.detail = init && init.detail !== undefined ? init.detail : null;
      this.bubbles = !!(init && init.bubbles);
      this.cancelable = !!(init && init.cancelable);
      this.defaultPrevented = false;
      this.preventDefault = function () { if (this.cancelable) this.defaultPrevented = true; };
      this.stopPropagation = function () {};
    };
    var nativeWinAdd = window.addEventListener;
    var nativeWinRemove = window.removeEventListener;
    window.addEventListener = function (type, handler, options) {
      if (typeof handler === 'function') {
        var map = window.__cfBlitzListeners || (window.__cfBlitzListeners = {});
        var list = map[type] || (map[type] = []);
        if (list.indexOf(handler) === -1) list.push(handler);
      }
      if (typeof nativeWinAdd === 'function') return nativeWinAdd.call(window, type, handler, options);
    };
    if (typeof nativeWinRemove === 'function') {
      window.removeEventListener = function (type, handler) {
        var map = window.__cfBlitzListeners;
        var list = map && map[type];
        var i = list ? list.indexOf(handler) : -1;
        if (i !== -1) list.splice(i, 1);
        return nativeWinRemove.call(window, type, handler);
      };
    }
    window.dispatchEvent = function (event) {
      if (!event || !event.type) return true;
      var type = event.type;
      try { event.target = window; event.currentTarget = window; } catch (e) {}
      var handler = window['on' + type];
      if (typeof handler === 'function') {
        try { handler.call(window, event); } catch (e) { console.error('[BLITZ] window event handler failed', e); }
      }
      var list = (window.__cfBlitzListeners && window.__cfBlitzListeners[type]) || [];
      for (var i = 0; i < list.length; i++) {
        try { list[i].call(window, event); } catch (e) { console.error('[BLITZ] window event listener failed', e); }
      }
      return !event.defaultPrevented;
    };
  } catch (e) {}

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

  // File inputs use the host's native picker and expose synthetic File objects.
  try {
    function isFileInput(element) {
      if (!element || String(element.tagName || '').toUpperCase() !== 'INPUT') return false;
      var type = element.type || (element.getAttribute && element.getAttribute('type')) || '';
      return String(type).toLowerCase() === 'file';
    }
    function openFileInput(input) {
      if (!input || input.__cfBlitzBusy) return;
      input.__cfBlitzBusy = true;
      var multiple = !!(input.multiple ||
        (input.hasAttribute && input.hasAttribute('multiple')));
      var accept = input.accept || (input.getAttribute && input.getAttribute('accept')) || '';
      fetch('/api/blitz/file_dialog', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ multiple: multiple, accept: accept })
      }).then(function (res) {
        if (!res.ok) throw new Error('HTTP ' + res.status);
        return res.json();
      }).then(function (data) {
        var files = (data && data.files ? data.files : []).map(fileFromHost);
        if (!files.length) return;
        files.item = function (index) { return this[index] || null; };
        try {
          Object.defineProperty(input, 'files', { value: files, configurable: true });
        } catch (e) {
          try { input.files = files; } catch (e2) {}
        }
        try { input.value = files.map(function (file) { return file.name; }).join(', '); } catch (e) {}
        var event;
        try { event = new Event('change', { bubbles: true }); }
        catch (e) { event = { type: 'change', target: input }; }
        try { input.dispatchEvent(event); } catch (e) {}
      }).catch(function (err) {
        console.warn('[BLITZ] file dialog failed', err);
      }).then(function () {
        input.__cfBlitzBusy = false;
      });
    }
    var fileInputProto = Object.getPrototypeOf(document.createElement('input'));
    var clickProto = fileInputProto;
    while (clickProto && !Object.getOwnPropertyDescriptor(clickProto, 'click')) {
      clickProto = Object.getPrototypeOf(clickProto);
    }
    if (!clickProto) clickProto = fileInputProto;
    if (clickProto) {
      var nativeClick = clickProto.click;
      clickProto.click = function () {
        if (isFileInput(this)) { openFileInput(this); return; }
        if (typeof nativeClick === 'function') return nativeClick.apply(this, arguments);
      };
    }
    document.addEventListener('click', function (event) {
      var target = event && event.target;
      if (!isFileInput(target)) return;
      if (event.cancelable && typeof event.preventDefault === 'function') event.preventDefault();
      openFileInput(target);
    }, true);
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
