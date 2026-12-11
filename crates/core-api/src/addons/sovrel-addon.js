// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

// The bridge between an add-on page and Sovrel (docs/design/addons.md, slice 2).
//
// An add-on page runs in a sandboxed frame with no network and no access to Sovrel. Load this
// file with <script src="/addon-ui/sovrel-addon.js"></script>; it defines `window.Sovrel`:
//
//   await Sovrel.call("GET", "/visits")         -> { status, body }  (the add-on's own API)
//   await Sovrel.call("POST", "/visits", {...}) -> the body is sent as JSON
//   await Sovrel.me()       -> { character_id, character_name, permissions }
//   await Sovrel.theme()    -> { mode: "dark", accent: "#..." }
//   Sovrel.navigate("/ops/timers")  -> opens a Sovrel page
//   Sovrel.resize()         -> fits the frame to the page (also done automatically)
(function () {
  "use strict";
  var script = document.currentScript;
  // The frame's own origin is opaque ("null"); Sovrel's is the origin this file came from.
  var parentOrigin = script ? new URL(script.src).origin : "*";
  var pending = {};
  var next = 1;

  window.addEventListener("message", function (event) {
    if (event.source !== window.parent) return;
    var m = event.data;
    if (!m || m.sovrel !== 1 || typeof m.id !== "number" || !pending[m.id]) return;
    var p = pending[m.id];
    delete pending[m.id];
    if (m.ok) p.resolve(m.result);
    else p.reject(new Error(m.error || "Sovrel refused the request"));
  });

  function ask(type, payload) {
    return new Promise(function (resolve, reject) {
      var id = next++;
      pending[id] = { resolve: resolve, reject: reject };
      var message = { sovrel: 1, id: id, type: type };
      for (var k in payload) message[k] = payload[k];
      window.parent.postMessage(message, parentOrigin);
      setTimeout(function () {
        if (pending[id]) {
          delete pending[id];
          reject(new Error("Sovrel didn't answer"));
        }
      }, 30000);
    });
  }

  function resize() {
    // The body's height plus its margins: unlike scrollHeight, this can shrink below the
    // frame's current height.
    var b = document.body;
    if (!b) return;
    var cs = getComputedStyle(b);
    var h = Math.ceil(b.getBoundingClientRect().height + parseFloat(cs.marginTop) + parseFloat(cs.marginBottom));
    window.parent.postMessage({ sovrel: 1, id: 0, type: "resize", height: h }, parentOrigin);
  }

  window.Sovrel = {
    call: function (method, path, body) {
      return ask("call", { method: String(method || "GET"), path: String(path || "/"), body: body === undefined ? null : body });
    },
    me: function () {
      return ask("me", {});
    },
    theme: function () {
      return ask("theme", {});
    },
    navigate: function (path) {
      window.parent.postMessage({ sovrel: 1, id: 0, type: "navigate", path: String(path) }, parentOrigin);
    },
    resize: resize,
  };

  if (typeof ResizeObserver === "function") {
    new ResizeObserver(resize).observe(document.documentElement);
  }
  window.addEventListener("load", resize);
})();
