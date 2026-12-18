// Serialize a spec's mock IPC table into an init script for headless renderer-only runs.
// RENDERER-MOCK EVIDENCE ONLY. Real Tauri backend runs never inject this script.

function serialize(value, key) {
  if (typeof value === 'function') {
    const src = Function.prototype.toString.call(value).trim()
    if (/\{\s*\[native code\]\s*\}/.test(src)) throw new Error(`mock.${key}: native/bound functions cannot be serialized`)
    if (/^(async\s+)?function\b/.test(src) || /^(async\s*)?(\([^)]*\)|[A-Za-z_$][\w$]*)\s*=>/.test(src)) return `(${src})`
    throw new Error(`mock.${key}: use an arrow or function expression (not a method shorthand or native binding)`)
  }
  const json = JSON.stringify(value)
  if (json === undefined) throw new Error(`mock.${key}: value is not JSON-serializable`)
  return json
}

export function buildMockInitScript(mockDef) {
  if (!mockDef || typeof mockDef !== 'object' || Array.isArray(mockDef)) {
    throw new Error('renderer-mock spec must export `mock` as an object mapping IPC command names to values/functions')
  }
  const entries = Object.entries(mockDef).map(([key, value]) => `${JSON.stringify(key)}: ${serialize(value, key)}`)
  return `(() => {
  'use strict';
  if (window.__PHX_QUIET_MOCK__) throw new Error('quiet mock already installed');
  const handlers = Object.freeze({ ${entries.join(',\n    ')} });
  const state = {};
  const log = [];
  const callbacks = new Map();
  let nextCallbackId = 1;
  function transformCallback(callback, once = false) {
    const id = nextCallbackId++;
    callbacks.set(id, (data) => {
      if (once) callbacks.delete(id);
      return typeof callback === 'function' ? callback(data) : undefined;
    });
    return id;
  }
  function unregisterCallback(id) { callbacks.delete(id); }
  function runCallback(id, data) {
    const callback = callbacks.get(id);
    if (callback) return callback(data);
    console.warn('[quiet-mock] missing callback ' + id);
  }
  function clone(value) {
    if (value === undefined) return undefined;
    if (typeof structuredClone === 'function') {
      try { return structuredClone(value); } catch (_) { /* Svelte proxies and other non-cloneable arguments */ }
    }
    return value === undefined ? undefined : JSON.parse(JSON.stringify(value));
  }
  async function invoke(cmd, args = {}, _options) {
    const entry = { cmd: String(cmd), args: clone(args) };
    log.push(entry);
    try {
      let value;
      if (Object.prototype.hasOwnProperty.call(handlers, cmd)) {
        const handler = handlers[cmd];
        value = typeof handler === 'function' ? await handler(args ?? {}, { state, cmd }) : await handler;
      } else if (cmd === 'plugin:event|listen') {
        // Transport plumbing only: preserve the callback id returned by transformCallback.
        value = args.handler;
      } else if (cmd === 'plugin:event|unlisten' || cmd === 'plugin:event|emit' || cmd === 'plugin:event|emit_to') {
        value = null;
      } else {
        const err = new Error('quiet-mock: unmocked IPC command "' + cmd + '"');
        err.name = 'QuietMockUnmocked';
        entry.error = err.message;
        throw err;
      }
      return clone(value);
    } catch (err) {
      entry.error = String(err && err.message ? err.message : err);
      throw err;
    }
  }
  const internals = {
    invoke, transformCallback, unregisterCallback, runCallback, callbacks,
    metadata: { currentWindow: { label: 'main' }, currentWebview: { windowLabel: 'main', label: 'main' } },
    convertFileSrc: (filePath, protocol = 'asset') => 'http://' + protocol + '.localhost/' + encodeURIComponent(String(filePath)),
    plugins: { path: { sep: '\\\\', delimiter: ';' } }
  };
  Object.defineProperty(window, '__TAURI_INTERNALS__', { value: internals, enumerable: false, configurable: false, writable: false });
  Object.defineProperty(window, '__TAURI_EVENT_PLUGIN_INTERNALS__', {
    value: { unregisterListener: (_event, id) => unregisterCallback(id) }, enumerable: false, configurable: false, writable: false
  });
  Object.defineProperty(window, '__PHX_QUIET_MOCK__', { value: { log, state, handlers }, enumerable: false, configurable: false, writable: false });
})();`
}

export async function readMockLog(page) {
  const text = await page.evaluate(`JSON.stringify(globalThis.__PHX_QUIET_MOCK__?.log ?? [])`)
  return JSON.parse(text)
}
