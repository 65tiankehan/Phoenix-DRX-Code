// 只读档案页的隔离真窗口探针：加载真实 SPT5 夹具，记录页面文本并留截图。
export default {
  name: '只读成长档案与交易档案探针',
  backend: 'editor-real',
  route: '/prestige',
  timeoutMs: 180000,
  async run(ctx) {
    const invoke = (name, args) =>
      `window.__TAURI_INTERNALS__.invoke(${JSON.stringify(name)}, ${JSON.stringify(args)})`
    await ctx.waitFor(
      `location.origin === 'http://tauri.localhost' && typeof window.__TAURI_INTERNALS__?.invoke === 'function'`,
      { timeoutMs: 30000, description: '真实 Tauri 页面就绪' },
    )
    try {
      await ctx.waitFor(`document.body?.innerText?.includes('点击任意处进入')`, { timeoutMs: 6000 })
      const vp = await ctx.viewport()
      await ctx.clickAt(Math.round(vp.innerWidth / 2), Math.round(vp.innerHeight - 36))
    } catch { /* already onboarded */ }
    await ctx.sleep(1500)
    for (let attempt = 0; attempt < 5; attempt += 1) {
      const open = await ctx.evaluate(`!!document.querySelector('[role="alertdialog"][aria-modal="true"], [role="dialog"][aria-modal="true"]')`)
      if (open) {
        await ctx.pressKey('escape')
        await ctx.sleep(500)
        continue
      }
      // 公告面板不是模态 role，只点明确的“知道了/先不管”，不改存档。
      const dismissed = await ctx.evaluate(`(() => {
        const button = [...document.querySelectorAll('button')].find((b) => ['知道了', '先不管'].includes((b.innerText || '').trim()))
        if (!button) return false
        button.click()
        return true
      })()`)
      if (!dismissed) break
      await ctx.sleep(700)
    }
    await ctx.sleep(500)
    const route = await ctx.evaluate('location.pathname')
    await ctx.waitFor(
      `!!document.querySelector('h1') && (!document.body.innerText.includes('正在读取存档') && document.querySelector('.prestige-page, .flea-page'))`,
      { timeoutMs: 30000, description: '档案页完成首次读取' },
    )
    await ctx.sleep(700)
    const page = await ctx.evaluate(`(() => {
      const root = document.querySelector('.prestige-page, .flea-page')
      const box = root?.getBoundingClientRect()
      return {
        pathname: location.pathname,
        title: document.title,
        h1: document.querySelector('h1')?.innerText,
        text: root?.innerText,
        viewport: { width: innerWidth, height: innerHeight },
        root: box ? { x: box.x, y: box.y, width: box.width, height: box.height } : null,
        overflow: root ? { scrollWidth: root.scrollWidth, clientWidth: root.clientWidth, scrollHeight: root.scrollHeight, clientHeight: root.clientHeight } : null,
        buttons: [...(root?.querySelectorAll('button') ?? [])].map((b) => ({ text: b.innerText.replace(/\\s+/g, ' ').trim(), pressed: b.getAttribute('aria-pressed'), disabled: b.disabled })),
        overflowNodes: root ? [...root.querySelectorAll('*')].filter((el) => el.scrollWidth > el.clientWidth + 1 && !['overflow-x: auto', 'overflow-x: scroll'].includes(getComputedStyle(el).overflowX) && getComputedStyle(el).overflowX !== 'auto' && getComputedStyle(el).overflowX !== 'scroll').slice(0, 8).map((el) => ({ cls: el.getAttribute('class'), sw: el.scrollWidth, cw: el.clientWidth, overflowX: getComputedStyle(el).overflowX })) : [],
      }
    })()`)
    const backend = route === '/prestige'
      ? await ctx.evaluate(invoke('prestige_load', {}))
      : await ctx.evaluate(invoke('flea_load', { locale: 'zh-CN' }))
    await ctx.snapshot('page', page)
    await ctx.snapshot('backend', backend)
    const shot = route === '/prestige' ? 'prestige-page' : 'flea-page'
    let lastShotError = null
    for (let attempt = 0; attempt < 3; attempt += 1) {
      try {
        await ctx.screenshot(shot)
        lastShotError = null
        break
      } catch (error) {
        lastShotError = error
        await ctx.sleep(1200)
      }
    }
    if (lastShotError) throw lastShotError
    return page
  },
}
