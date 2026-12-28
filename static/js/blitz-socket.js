// Socket.IO-compatible polling shim for the Blitz viewer.
(function () {
  'use strict';
  if (!window.__CF_BLITZ) return;

  function BlitzSocket() {
    this.connected = false;
    this.handlers = {};
    this.lastValues = {};
    this.stopped = false;
    this.timer = null;
    this.poll();
  }

  BlitzSocket.prototype.on = function (event, handler) {
    if (typeof handler !== 'function') return this;
    (this.handlers[event] = this.handlers[event] || []).push(handler);
    return this;
  };

  BlitzSocket.prototype.off = function (event, handler) {
    var list = this.handlers[event];
    if (!list) return this;
    if (!handler) { delete this.handlers[event]; return this; }
    for (var i = list.length - 1; i >= 0; i--) {
      if (list[i] === handler) list.splice(i, 1);
    }
    return this;
  };

  BlitzSocket.prototype.once = function (event, handler) {
    var self = this;
    function wrapper() {
      self.off(event, wrapper);
      return handler.apply(this, arguments);
    }
    return this.on(event, wrapper);
  };

  BlitzSocket.prototype.emit = function () { return this; };
  BlitzSocket.prototype.disconnect = function () { this.stopped = true; return this; };

  BlitzSocket.prototype.fire = function (event, data) {
    var list = this.handlers[event];
    if (!list) return;
    for (var i = 0; i < list.length; i++) {
      try { list[i](data); } catch (e) { console.error('[BLITZ] socket handler failed: ' + event, e); }
    }
  };

  BlitzSocket.prototype.poll = function () {
    var self = this;
    if (this.stopped) return;
    fetch('/api/blitz/realtime').then(function (res) {
      if (!res.ok) throw new Error('HTTP ' + res.status);
      return res.json();
    }).then(function (data) {
      if (!self.connected) {
        self.connected = true;
        self.fire('connect');
      }
      if (!data || typeof data !== 'object') return;
      for (var ext in data) {
        if (!Object.prototype.hasOwnProperty.call(data, ext)) continue;
        var update = data[ext];
        if (!update || typeof update !== 'object' || !update.values) continue;
        var signature = JSON.stringify(update.values);
        if (self.lastValues[ext] === signature) continue;
        self.lastValues[ext] = signature;
        self.fire('realtime_update', update);
      }
    }).catch(function () {
      if (self.connected) {
        self.connected = false;
        self.fire('disconnect');
      }
    }).then(function () {
      if (!self.stopped) self.timer = setTimeout(function () { self.poll(); }, 500);
    });
  };

  window.io = function () { return new BlitzSocket(); };
})();
