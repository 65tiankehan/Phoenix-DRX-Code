// Real original-page acceptance: renderer-scoped pointer + text into the health page's energy input,
// automatic save through real Tauri/Rust, backup/restore, and re-read after restore.
// Only run against the disposable quiet-accept fixture materialized by --fresh-data --fixture.
export default {
  name: 'real fixture health input autosave and restore',
  backend: 'editor-real',
  route: '/health',
  timeoutMs: 110000,
  async run(ctx) {
    const id = '6b2251434dd54816a8b923e1'
    const invoke = (name, args) =>
      `window.__TAURI_INTERNALS__.invoke(${JSON.stringify(name)}, ${JSON.stringify(args)})`

    await ctx.waitFor(
      `location.origin === 'http://tauri.localhost' && typeof window.__TAURI_INTERNALS__?.invoke === 'function'`,
      { timeoutMs: 30000, description: '真实 Tauri 页面就绪' }
    )
    // 启动欢迎层是原版真实渲染；以渲染器指针关闭它，不使用系统键鼠或 CUA。
    try {
      await ctx.waitFor(`document.body?.innerText?.includes('点击任意处进入')`, {
        timeoutMs: 12000,
        description: '原版启动欢迎层'
      })
      const vp = await ctx.viewport()
      await ctx.clickAt(Math.round(vp.innerWidth / 2), Math.round(vp.innerHeight - 36))
    } catch {
      // 已完成欢迎层的正常会话直接继续。
    }
    await ctx.waitFor(`!document.body?.innerText?.includes('点击任意处进入')`, {
      timeoutMs: 15000,
      description: '欢迎层退出'
    })
    // 新夹具可能第一次展示原版公告；用真实 Esc 关闭。没有公告时不发多余输入。
    await ctx.sleep(1600)
    for (let attempt = 0; attempt < 2; attempt += 1) {
      if (await ctx.evaluate(`!!document.querySelector('[role="dialog"][aria-modal="true"]')`)) {
        await ctx.pressKey('escape')
        await ctx.sleep(450)
      }
    }

    const energyInput = 'input[aria-label="能量 当前值"]'
    await ctx.waitFor(
      `(() => { const el = document.querySelector(${JSON.stringify(energyInput)}); return !!el && !el.disabled && document.body.innerText.includes('水分 / 能量') })()`,
      { timeoutMs: 30000, description: '健康页原版输入框加载完成' }
    )
    const beforeHealth = await ctx.evaluate(invoke('health_load', { id }))
    const beforeBackups = await ctx.evaluate(invoke('backup_list', { id }))
    ctx.check(beforeHealth?.pmc?.energy?.current === 95 && beforeHealth?.pmc?.energy?.maximum === 100, '隔离档初始能量应为 95/100')

    await ctx.click(energyInput)
    await ctx.pressKey('a', { modifiers: ['ctrl'] })
    await ctx.typeText('93')
    await ctx.pressKey('tab')
    await ctx.sleep(300)
    const typedValue = await ctx.evaluate(`document.querySelector(${JSON.stringify(energyInput)}).value`)
    ctx.check(typedValue === '93', '真实数字输入框应显示输入的 93，实际 ' + typedValue)

    // 等原版 800ms 防抖自动保存经真实 IPC/Rust 落盘并被同页面读到成功提示。
    let toastSeen = false
    await ctx.waitFor(
      `(async () => { const h = await ${invoke('health_load', { id })}; return h?.pmc?.energy?.current === 93 })()`,
      { timeoutMs: 12000, description: '真实后端读回能量 93' }
    )
    try {
      await ctx.waitFor(`document.body.innerText.includes('健康数据已保存（已自动备份）')`, {
        timeoutMs: 5000,
        description: '健康保存成功提示'
      })
      toastSeen = true
    } catch {
      // 保存与读回是硬断言；短时提示可能已被后续 DOM 更新移除，单独记录。
      toastSeen = false
    }
    const afterHealth = await ctx.evaluate(invoke('health_load', { id }))
    const afterBackups = await ctx.evaluate(invoke('backup_list', { id }))
    ctx.check(afterHealth?.pmc?.energy?.current === 93, '自动保存后真实健康读回应为 93')
    ctx.check(afterHealth?.pmc?.energy?.maximum === 100, '编辑当前能量不应改变上限')
    ctx.check(afterBackups.length === beforeBackups.length + 1, '真实自动保存应新增恰好一份写前备份')
    const writtenBackup = afterBackups[0]

    // 用刚生成的写前备份恢复；这是隔离夹具的专用用户数据目录。
    await ctx.evaluate(invoke('backup_restore', { id, backupId: writtenBackup.id }))
    const restored = await ctx.evaluate(invoke('health_load', { id }))
    ctx.check(restored?.pmc?.energy?.current === 95, '回档后真实健康读回应恢复 95')
    ctx.check(restored?.pmc?.energy?.maximum === 100, '回档后能量上限应保持 100')

    // 再载入原版页面，核对输入值来自回档后的真实后端，而不是旧页面状态。
    await ctx.navigate('/health')
    await ctx.waitFor(
      `(() => { const el = document.querySelector(${JSON.stringify(energyInput)}); return !!el && !el.disabled && el.value === '95' })()`,
      { timeoutMs: 30000, description: '回档后原版输入框重读 95' }
    )
    // 整页导航会重新播放约 1.5s+560ms 的原版启动层；它退场前不发送验收指针。
    await ctx.waitFor(`!document.querySelector('.sp')`, {
      timeoutMs: 12000,
      description: '重载后的原版启动层退场'
    })
    // 缓存公告会异步弹出（首屏在公告出现前即可用）；等它入场后再用真实 Esc 关闭，
    // 避免验收指针被模态遮罩正确拦截却误判成按钮失效。
    await ctx.sleep(1600)
    for (let attempt = 0; attempt < 2; attempt += 1) {
      if (await ctx.evaluate(`!!document.querySelector('[role="dialog"][aria-modal="true"]')`)) {
        await ctx.pressKey('escape')
        await ctx.sleep(450)
      }
    }
    ctx.check(
      await ctx.evaluate(`!document.querySelector('[role="dialog"][aria-modal="true"]')`),
      '全部回满前原版公告遮罩应已关闭'
    )
    // 真实点击原版“全部回满”，核对同一自动保存链路把能量由 95 提回上限 100。
    const restoreButton = await ctx.evaluate(`(() => {
      const b = [...document.querySelectorAll('button')].find(x => x.innerText.trim() === '全部回满');
      if (!b) return null;
      const r = b.getBoundingClientRect();
      return { x: Math.round(r.left + r.width / 2), y: Math.round(r.top + r.height / 2), disabled: b.disabled };
    })()`)
    ctx.check(restoreButton && !restoreButton.disabled, '原版全部回满按钮应可见且可用')
    await ctx.clickAt(restoreButton.x, restoreButton.y)
    await ctx.sleep(250)
    const afterFillClick = await ctx.evaluate(`(async () => ({
      energyInput: document.querySelector(${JSON.stringify(energyInput)})?.value,
      body: document.body.innerText.slice(0, 650),
      dialogs: [...document.querySelectorAll('[role="dialog"]')].map(d => d.getAttribute('aria-label')),
      active: document.activeElement?.tagName + '.' + document.activeElement?.className,
      health: await ${invoke('health_load', { id })}
    }))()`)
    await ctx.snapshot('after-fill-click', afterFillClick)
    await ctx.screenshot('after-fill-click')
    await ctx.waitFor(
      `(async () => { const h = await ${invoke('health_load', { id })}; return h?.pmc?.energy?.current === 100 && h?.pmc?.energy?.maximum === 100 })()`,
      { timeoutMs: 12000, description: '全部回满后真实能量读回 100/100' }
    )
    const afterFillHealth = await ctx.evaluate(invoke('health_load', { id }))
    const afterFillBackups = await ctx.evaluate(invoke('backup_list', { id }))
    ctx.check(afterFillBackups.length === afterBackups.length + 1, '全部回满保存应新增恰好一份写前备份')
    ctx.check(afterFillHealth?.scav?.energy?.current === 100, '只编辑 PMC 不应越界修改 Scav')
    const fillBackup = afterFillBackups[0]
    await ctx.evaluate(invoke('backup_restore', { id, backupId: fillBackup.id }))
    const finalHealth = await ctx.evaluate(invoke('health_load', { id }))
    ctx.check(finalHealth?.pmc?.energy?.current === 95, '第二次回档后真实能量应回到基线 95')
    const evidence = {
      beforeHealth,
      beforeBackupCount: beforeBackups.length,
      typedValue,
      toastSeen,
      afterHealth,
      afterBackupCount: afterBackups.length,
      writtenBackup,
      restored,
      restoreButton,
      afterFillHealth,
      afterFillBackups,
      fillBackup,
      finalHealth
    }
    await ctx.snapshot('health-real-cycle', evidence)
    await ctx.screenshot('health-restored')
    return evidence
  }
}
