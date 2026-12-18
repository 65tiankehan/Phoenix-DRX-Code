#!/usr/bin/env node
// 函数级验收：在已启动的隔离编辑器页内导入真实前端 API，
// 由前端函数 invoke 到真实 Rust 命令；不点鼠标、不截图、不 mock 后端。
// 只连接已经启动的编辑器，不负责启动/关闭进程。
import { mkdir, writeFile } from 'node:fs/promises'
import { dirname, resolve } from 'node:path'
import { fileURLToPath, pathToFileURL } from 'node:url'

const HERE = dirname(fileURLToPath(import.meta.url))
const argv = process.argv.slice(2)
const opts = {
  port: Number(process.env.PHX_CDP_PORT || 9241),
  urlPart: process.env.PHX_APP_URL_PART || '1420',
  ipc: '/src/lib/ipc.ts',
  spec: resolve(HERE, 'smoke.mjs'),
  profile: process.env.PHX_PROFILE_ID || '',
  out: '',
  allowWrite: false
}
for (let i = 0; i < argv.length; i++) {
  const flag = argv[i]
  const next = () => {
    const value = argv[++i]
    if (!value) throw new Error(`${flag} 缺少参数`)
    return value
  }
  if (flag === '--port') opts.port = Number(next())
  else if (flag === '--url-part') opts.urlPart = next()
  else if (flag === '--ipc') opts.ipc = next()
  else if (flag === '--spec') opts.spec = resolve(next())
  else if (flag === '--profile') opts.profile = next()
  else if (flag === '--out') opts.out = resolve(next())
  else if (flag === '--allow-write') opts.allowWrite = true
  else if (flag === '--help' || flag === '-h') {
    console.log('用法: node tools/function-accept/run.mjs [--port 9241] [--profile <隔离档id>] [--spec <用例.mjs>] [--out <结果.json>] [--allow-write]')
    process.exit(0)
  } else throw new Error(`未知参数: ${flag}`)
}
if (!Number.isInteger(opts.port) || opts.port <= 0) throw new Error('--port 必须是正整数')

const spec = (await import(pathToFileURL(opts.spec).href)).default
if (!spec?.name || !Array.isArray(spec.cases) || spec.cases.length === 0) throw new Error('spec 需导出 { name, cases }，且 cases 非空')
if (spec.write === true && !opts.allowWrite) throw new Error('这份用例声明会写盘：确认目标是隔离副本后用 --allow-write 显式启用')
for (const item of spec.cases) {
  if (!item?.name || typeof item.run !== 'function') throw new Error('每个 case 需有 name 与 run(ctx) 函数')
}

let targets
try {
  const res = await fetch(`http://127.0.0.1:${opts.port}/json/list`)
  if (!res.ok) throw new Error(`HTTP ${res.status}`)
  targets = await res.json()
} catch (error) {
  console.error(`连不上编辑器调试端口 ${opts.port}：${error.message}。先启动隔离编辑器并开放 CDP；本工具不会改任何存档。`)
  process.exit(2)
}
const target = targets.find((x) => x.type === 'page' && new RegExp(`^https?://(localhost|127\\.0\\.0\\.1):${opts.urlPart}/(?!tray)`).test(String(x.url)))
  || targets.find((x) => x.type === 'page' && String(x.url).includes(opts.urlPart) && !String(x.url).includes('/tray'))
  || targets.find((x) => x.type === 'page' && String(x.url).startsWith('http'))
if (!target) {
  console.error(`端口 ${opts.port} 没有可用的页面目标：${JSON.stringify(targets.map((x) => ({ type: x.type, url: x.url })))}`)
  process.exit(2)
}

const ws = new WebSocket(target.webSocketDebuggerUrl)
await new Promise((res, rej) => {
  const timer = setTimeout(() => rej(new Error('WebSocket 连接超时')), 10000)
  ws.addEventListener('open', () => { clearTimeout(timer); res() }, { once: true })
  ws.addEventListener('error', () => { clearTimeout(timer); rej(new Error('WebSocket 连接失败')) }, { once: true })
})
let nextId = 1
const pending = new Map()
ws.addEventListener('message', (event) => {
  const msg = JSON.parse(typeof event.data === 'string' ? event.data : Buffer.from(event.data).toString('utf8'))
  if (!msg.id) return
  const p = pending.get(msg.id)
  if (!p) return
  pending.delete(msg.id)
  clearTimeout(p.timer)
  if (msg.error) p.reject(new Error(`CDP 错误: ${JSON.stringify(msg.error)}`))
  else p.resolve(msg.result)
})
ws.addEventListener('close', () => {
  for (const p of pending.values()) { clearTimeout(p.timer); p.reject(new Error('CDP 连接已关闭')) }
  pending.clear()
})
function send(method, params = {}, timeoutMs = 120000) {
  return new Promise((resolveSend, rejectSend) => {
    const id = nextId++
    const timer = setTimeout(() => { pending.delete(id); rejectSend(new Error(`CDP ${method} 超时（${timeoutMs} ms）`)) }, timeoutMs)
    pending.set(id, { resolve: resolveSend, reject: rejectSend, timer })
    ws.send(JSON.stringify({ id, method, params }))
  })
}

async function evaluate(expression) {
  const r = await send('Runtime.evaluate', { expression, awaitPromise: true, returnByValue: true, userGesture: false })
  if (r.exceptionDetails) {
    const ex = r.exceptionDetails.exception
    throw new Error(`页内异常: ${ex?.description || ex?.value || r.exceptionDetails.text}`)
  }
  return r.result?.value
}

// 用例函数会原样 toString 后注入页面，因此只使用 ctx，不闭包引用 Node 变量。
const caseRows = spec.cases.map((item) => `{ name: ${JSON.stringify(item.name)}, run: (${item.run.toString()}) }`).join(',\n')
const expression = `(async () => {
  const api = await import(${JSON.stringify(opts.ipc)});
  const assert = (condition, message) => { if (!condition) throw new Error(message || '断言未通过'); };
  const ctx = { api, profileId: ${JSON.stringify(opts.profile)}, assert, state: {} };
  const cases = [${caseRows}];
  const results = [];
  for (const item of cases) {
    const t0 = performance.now();
    try {
      const detail = await item.run(ctx);
      results.push({ name: item.name, ok: true, ms: Math.round(performance.now() - t0), detail: detail === undefined ? null : detail });
    } catch (error) {
      results.push({ name: item.name, ok: false, ms: Math.round(performance.now() - t0), error: { message: String(error?.message ?? error), stack: error?.stack ? String(error.stack).split('\\n').slice(0, 5).join('\\n') : null } });
    }
  }
  return { suite: ${JSON.stringify(spec.name)}, ok: results.every((row) => row.ok), page: location.href, cases: results };
})()`

let report
try {
  await send('Runtime.enable', {}, 10000)
  report = await evaluate(expression)
} catch (error) {
  console.error(error.message)
  ws.close()
  process.exit(1)
}
ws.close()
if (!report || !Array.isArray(report.cases)) {
  console.error('编辑器没有返回可识别的结果')
  process.exit(1)
}
for (const row of report.cases) {
  console.log(`${row.ok ? 'PASS' : 'FAIL'} ${report.suite} :: ${row.name} (${row.ms} ms)`)
  if (row.detail !== null) console.log(`  ${JSON.stringify(row.detail)}`)
  if (!row.ok) {
    console.error(`  ${row.error?.message}`)
    if (row.error?.stack) console.error(row.error.stack.split('\n').map((line) => `    ${line}`).join('\n'))
  }
}
console.log(`${report.ok ? 'OK' : 'FAILED'} ${report.cases.filter((row) => row.ok).length}/${report.cases.length} · ${report.page}`)
if (opts.out) {
  await mkdir(dirname(opts.out), { recursive: true })
  await writeFile(opts.out, JSON.stringify(report, null, 2) + '\n', 'utf8')
  console.log(`结果: ${opts.out}`)
}
process.exit(report.ok ? 0 : 1)
