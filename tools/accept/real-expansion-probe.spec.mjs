// Isolated SPT5 real-backend probe used to shape the final expansion-center acceptance.
export default {
  name: 'real fixture expansion center probe',
  backend: 'editor-real',
  route: '/expansions',
  timeoutMs: 180000,
  async run(ctx) {
    const invoke = (name, args) =>
      `window.__TAURI_INTERNALS__.invoke(${JSON.stringify(name)}, ${JSON.stringify(args)})`
    await ctx.waitFor(
      `location.origin === 'http://tauri.localhost' && typeof window.__TAURI_INTERNALS__?.invoke === 'function'`,
      { timeoutMs: 30000, description: '真实 Tauri 页面就绪' }
    )
    try {
      await ctx.waitFor(`document.body?.innerText?.includes('点击任意处进入')`, { timeoutMs: 8000 })
      const vp = await ctx.viewport()
      await ctx.clickAt(Math.round(vp.innerWidth / 2), Math.round(vp.innerHeight - 36))
    } catch { /* already onboarded */ }
    await ctx.sleep(1800)
    for (let attempt = 0; attempt < 3; attempt += 1) {
      if (await ctx.evaluate(`!!document.querySelector('[role="dialog"][aria-modal="true"]')`)) {
        await ctx.pressKey('escape')
        await ctx.sleep(450)
      }
    }
    await ctx.sleep(1200)
    const href = await ctx.href()
    const text = await ctx.evaluate(`document.body.innerText`)
    const overview = await ctx.evaluate(invoke('expansions_load', { locale: 'zh-CN' }))
    await ctx.snapshot('probe-overview', overview)
    await ctx.snapshot('probe-page', { href, text, viewport: await ctx.viewport() })
    await ctx.screenshot('probe-page')
    return { href, text, overview }
  }
}
