// Acceptance-only CDP helper for remaining-pages. Own Vite/CDP and own isolated profile only.
import fs from 'node:fs';
import path from 'node:path';

export const ROOT = path.resolve('src-tauri/target/remaining-live');
export const EVIDENCE = path.join(ROOT, 'evidence');

export async function connect({ port = 9255, route = null } = {}) {
  const targets = await (await fetch(`http://127.0.0.1:${port}/json/list`)).json();
  let t = null;
  if (route) t = targets.find((x) => x.type === 'page' && new URL(x.url).pathname === route);
  if (!t) t = targets.find((x) => x.type === 'page' && !new URL(x.url).pathname.startsWith('/tray'));
  if (!t) t = targets.find((x) => x.type === 'page');
  if (!t) throw new Error('no CDP page target on ' + port);
  const ws = new WebSocket(t.webSocketDebuggerUrl);
  let seq = 0;
  const pending = new Map();
  ws.onmessage = (e) => {
    const m = JSON.parse(e.data);
    if (m.id && pending.has(m.id)) {
      pending.get(m.id)(m);
      pending.delete(m.id);
    }
  };
  await new Promise((resolve, reject) => { ws.onopen = resolve; ws.onerror = reject; });
  const call = (method, params = {}) => new Promise((resolve) => {
    const id = ++seq;
    pending.set(id, resolve);
    ws.send(JSON.stringify({ id, method, params }));
  });
  const evaluate = async (expression) => {
    const r = await call('Runtime.evaluate', { expression, returnByValue: true, awaitPromise: true, userGesture: true });
    if (r.result?.exceptionDetails) {
      throw new Error('page exception: ' + JSON.stringify(r.result.exceptionDetails).slice(0, 1200));
    }
    return r.result?.result?.value;
  };
  const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
  const waitFor = async (expression, timeout = 12000) => {
    const end = Date.now() + timeout;
    let last;
    while (Date.now() < end) {
      try { last = await evaluate(expression); if (last) return last; } catch (e) { last = String(e); }
      await sleep(150);
    }
    throw new Error(`waitFor timeout: ${expression}; last=${String(last).slice(0, 400)}`);
  };
  const screenshot = async (name) => {
    fs.mkdirSync(EVIDENCE, { recursive: true });
    const r = await call('Page.captureScreenshot', { format: 'png', fromSurface: true });
    const file = path.join(EVIDENCE, name + '.png');
    fs.writeFileSync(file, Buffer.from(r.result.data, 'base64'));
    return file;
  };
  const goto = async (routePath) => {
    await evaluate(`location.href = ${JSON.stringify('http://127.0.0.1:1420' + routePath)}`);
  };
  return { target: t, call, evaluate, waitFor, sleep, screenshot, goto, close: () => ws.close() };
}

// Real left click at the center of a rendered element. Used only on our isolated window.
export async function clickElement(c, locatorExpr, label = '') {
  const p = await c.evaluate(`(() => { const el = ${locatorExpr}; if (!el) return null; el.scrollIntoView({block:'center',inline:'center'}); const r = el.getBoundingClientRect(); if (!r.width || !r.height) return null; return {x:r.left+r.width/2,y:r.top+r.height/2,txt:(el.innerText||el.getAttribute('aria-label')||'').slice(0,80),disabled:!!el.disabled}; })()`);
  if (!p) throw new Error('click target not visible: ' + label);
  if (p.disabled) throw new Error('click target disabled: ' + label + ' ' + p.txt);
  for (const type of ['mousePressed', 'mouseReleased']) {
    await c.call('Input.dispatchMouseEvent', { type, x: p.x, y: p.y, button: 'left', clickCount: 1 });
  }
  return p;
}
