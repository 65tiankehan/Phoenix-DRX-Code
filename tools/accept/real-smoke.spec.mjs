// 冒烟：只证明静默桌面里的原版编辑器可连接、可截图、可读真实后端返回。
export default {
  name: 'real editor quiet smoke',
  backend: 'editor-real',
  route: '/',
  timeoutMs: 60000,
  async run(ctx) {
    await ctx.waitFor(
      `(document.body?.innerText?.trim().length ?? 0) > 20`,
      { timeoutMs: 30000, description: '原版页面正文可见' }
    )
    const snapshot = await ctx.evaluate(`({
      href: location.href,
      title: document.title,
      text: document.body.innerText.slice(0, 800),
      width: innerWidth,
      height: innerHeight,
      hasTauri: typeof window.__TAURI_INTERNALS__ === 'object'
    })`)
    await ctx.snapshot('initial', snapshot)
    const shot = await ctx.screenshot('initial')
    ctx.check(snapshot.hasTauri === true, '应运行在真实 Tauri WebView2 中')
    ctx.check(snapshot.width > 300 && snapshot.height > 300, '视口应具有有效尺寸')
    return { mode: ctx.mode, snapshot, screenshot: shot }
  }
}
