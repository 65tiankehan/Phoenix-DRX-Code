// 底部正式导航箭头与滚动：隔离验收编辑器、真实 Tauri 页面。
// 只读取页面并临时收窄导航容器（DOM 内联样式，不写档、不改数据）；运行结束恢复。

const assert = (ok, message) => {
  if (!ok) throw new Error(`验收断言失败：${message}`)
}

const metricsExpr = `(() => {
  const dock = document.querySelector('nav.dock')
  const viewport = dock?.querySelector('.nav-viewport')
  if (!dock || !viewport) return null
  const buttons = [...dock.querySelectorAll('.nav-step')]
  const rect = viewport.getBoundingClientRect()
  const links = [...viewport.querySelectorAll('a')]
  const active = viewport.querySelector('a.on')
  const onRect = active?.getBoundingClientRect()
  return {
    pathname: location.pathname,
    viewportLeft: rect.left,
    viewportRight: rect.right,
    viewportWidth: rect.width,
    clientWidth: viewport.clientWidth,
    scrollWidth: viewport.scrollWidth,
    scrollLeft: viewport.scrollLeft,
    maxScroll: viewport.scrollWidth - viewport.clientWidth,
    links: links.length,
    labels: links.map((a) => a.innerText.trim()),
    buttonLabels: buttons.map((b) => b.getAttribute('aria-label')),
    disabled: buttons.map((b) => b.disabled),
    activeVisible: onRect ? onRect.left >= rect.left - 1 && onRect.right <= rect.right + 1 : null,
    indicator: !!dock.querySelector('.ind'),
    background: getComputedStyle(dock).backgroundColor,
  }
})()`

export default {
  name: '底部正式导航：溢出箭头、边界禁用、平滑推进、激活项露出与恢复',
  backend: 'editor-real',
  route: '/expansions',
  timeoutMs: 180000,
  async run(ctx) {
    const metrics = () => ctx.evaluate(metricsExpr)
    const read = async () => {
      const raw = await metrics()
      assert(raw !== null, '正式导航尚未渲染')
      return raw
    }
    const waitFor = (expression, description, timeoutMs = 15000) =>
      ctx.waitFor(expression, { timeoutMs, description })
    // 体检提示由真实编辑器异步弹出；它在底部导航之上，会拦截验收点击。
    // 用编辑器自身支持的 Esc 关闭提示后再继续，不改变任何业务数据。
    const dismissTransient = async () => {
      for (let i = 0; i < 4; i += 1) {
        const open = await ctx.evaluate(
          `!!document.querySelector('[role="alertdialog"][aria-modal="true"], [role="dialog"][aria-modal="true"]')`,
        )
        if (!open) return
        await ctx.pressKey('escape')
        await ctx.sleep(450)
      }
      const stillOpen = await ctx.evaluate(
        `!!document.querySelector('[role="alertdialog"][aria-modal="true"], [role="dialog"][aria-modal="true"]')`,
      )
      assert(!stillOpen, '编辑器提示应可由 Escape 正常关闭')
    }
    const checks = []
    const pass = (name, detail) => {
      checks.push({ name, passed: true, detail })
      return detail
    }
    await waitFor(
      `location.origin === 'http://tauri.localhost' && typeof window.__TAURI_INTERNALS__?.invoke === 'function'`,
      '真实 Tauri 页面就绪',
      30000,
    )
    await waitFor(
      `document.querySelectorAll('nav.dock .nav-viewport .nav-track a').length >= 12 && !!document.querySelector('nav.dock .ind')`,
      '正式导航和液体滑块就绪',
      30000,
    )
    await ctx.sleep(1600)
    await dismissTransient()
    // 只读体检是异步完成的；若它稍晚才弹，再给一次正常的「先不管」关闭机会。
    await ctx.sleep(700)
    await dismissTransient()

    // 正常宽度：现有入口全部装得下，不显示任何箭头，原导航视觉不变。
    const normal = await read()
    assert(normal.links >= 12, `应有完整正式导航，实际 ${normal.links}`)
    assert(normal.maxScroll <= 1 && normal.buttonLabels.length === 0, '不溢出时应隐藏箭头')
    assert(normal.activeVisible === true && normal.indicator, '当前入口的滑块应可见')
    pass('正常宽度不出现多余控件', normal)
    await ctx.screenshot('nav-01-normal')

    // 模拟可用宽度变窄（也等价于未来追加更多入口）：只收窄导航最大宽度，不改任何数据。
    await ctx.evaluate(`(() => {
      const dock = document.querySelector('nav.dock')
      dock.dataset.acceptMaxWidth = dock.style.maxWidth
      dock.style.maxWidth = '620px'
    })()`)
    await waitFor(
      `document.querySelectorAll('nav.dock .nav-step').length === 2 && document.querySelector('nav.dock .nav-viewport').scrollWidth > document.querySelector('nav.dock .nav-viewport').clientWidth`,
      '宽度不足后自动出现左右箭头',
    )
    await ctx.sleep(260)
    await dismissTransient()
    const narrow = await read()
    assert(narrow.buttonLabels.join('|') === '向左滚动导航|向右滚动导航', '两个箭头应有本地化可访问名称')
    assert(narrow.disabled.join(',') === 'true,false', '起点只应禁用向左，向右可用')
    assert(narrow.activeVisible === true, '初次溢出时当前入口应被带入可见区域')
    assert(narrow.scrollLeft <= 1, '首次排布时不应莫名滚到中部')
    pass('变窄后出现左右箭头并对齐起点', narrow)
    await ctx.screenshot('nav-02-overflow-left')

    // 点击右箭头：滚一段、右箭头仍可用；连续点到尾，末项完整可见且右箭头禁用。
    await ctx.click('nav.dock .nav-step[aria-label="向右滚动导航"]')
    await waitFor(`document.querySelector('nav.dock .nav-viewport').scrollLeft > 5`, '右箭头带动视口滚动')
    await ctx.sleep(500)
    await dismissTransient()
    const moved = await read()
    assert(moved.scrollLeft > 5 && moved.disabled[0] === false, '右移后向左按钮应启用')
    pass('点击右箭头向尾部滚动', moved)
    await ctx.screenshot('nav-03-scrolled')

    let clicks = 1
    while (clicks < 8) {
      await dismissTransient()
      const now = await read()
      if (now.disabled[1]) break
      await ctx.click('nav.dock .nav-step[aria-label="向右滚动导航"]')
      await ctx.sleep(650)
      clicks += 1
    }
    await dismissTransient()
    const atEnd = await read()
    assert(atEnd.disabled.join(',') === 'false,true', '到尾部后应只禁用向右')
    assert(atEnd.scrollLeft >= atEnd.maxScroll - 1, '滚动位置应夹紧在最大余量')
    assert(atEnd.activeVisible === true, '末项应完整露出')
    pass('连续推进夹紧至尾部并禁用向右', { ...atEnd, clicks })
    await ctx.screenshot('nav-04-overflow-right')

    // 向左回滚一步：左箭头有效且右箭头重新可用。
    await dismissTransient()
    await ctx.click('nav.dock .nav-step[aria-label="向左滚动导航"]')
    await waitFor(`document.querySelector('nav.dock .nav-viewport').scrollLeft < ${atEnd.scrollLeft - 5}`, '左箭头带动视口回滚')
    await ctx.sleep(500)
    await dismissTransient()
    const back = await read()
    assert(back.disabled[1] === false, '左移后向右按钮应重新启用')
    pass('点击左箭头回滚并重新启用向右', back)

    // 在视口处于起点时点一个当前在视口外的真实路由入口：激活项应自动滚入视口。
    await dismissTransient()
    await ctx.evaluate(`(() => {
      const viewport = document.querySelector('nav.dock .nav-viewport')
      viewport.scrollTo({ left: 0, behavior: 'auto' })
    })()`)
    await ctx.sleep(300)
    await dismissTransient()
    const atStart = await read()
    assert(atStart.scrollLeft <= 1 && atStart.disabled[0] === true, '已回到起点')
    await ctx.evaluate(`document.querySelector('nav.dock .nav-viewport a[href="/settings"]').click()`)
    await waitFor(`location.pathname === '/settings'`, '真实导航到设置页')
    await waitFor(
      `(() => { const v = document.querySelector('nav.dock .nav-viewport'); const a = v?.querySelector('a.on'); const r = v?.getBoundingClientRect(); const ar = a?.getBoundingClientRect(); return !!r && !!ar && v.scrollLeft > 0 && ar.left >= r.left - 1 && ar.right <= r.right + 1 })()`,
      '切到视口外的设置入口时自动露出激活项',
    )
    await ctx.sleep(350)
    await dismissTransient()
    const revealed = await read()
    assert(revealed.activeVisible === true && revealed.scrollLeft > 1, '激活项应被自动带进视口')
    assert(revealed.labels.some((label) => label.length > 0), '滚动后导航仍由真实入口组成')
    pass('当前入口在视口外时自动滚入', revealed)
    await ctx.screenshot('nav-05-active-revealed')

    // 恢复宽度：重新装得下后箭头消失，原导航恢复完整静态布局。
    await ctx.evaluate(`(() => {
      const dock = document.querySelector('nav.dock')
      dock.style.maxWidth = dock.dataset.acceptMaxWidth || ''
      delete dock.dataset.acceptMaxWidth
    })()`)
    await waitFor(
      `document.querySelectorAll('nav.dock .nav-step').length === 0 && (() => { const v = document.querySelector('nav.dock .nav-viewport'); return v.scrollWidth <= v.clientWidth + 1 })()`,
      '恢复宽度后箭头隐藏',
    )
    await ctx.sleep(350)
    const restored = await read()
    assert(restored.maxScroll <= 1 && restored.indicator, '恢复后无横向余量且滑块仍在')
    pass('恢复宽度后箭头消失', restored)
    await ctx.screenshot('nav-06-restored')

    return { checks, normal, narrow, moved, atEnd, back, revealed, restored }
  },
}
