// Read-only geometry probe for the isolated original stash page.
export default {
  name: 'real fixture stash geometry probe',
  backend: 'editor-real',
  route: '/stash',
  timeoutMs: 100000,
  async run(ctx) {
    const id = '6b2251434dd54816a8b923e1'
    const invoke = (name, args) => `window.__TAURI_INTERNALS__.invoke(${JSON.stringify(name)}, ${JSON.stringify(args)})`
    await ctx.waitFor(`location.origin === 'http://tauri.localhost' && typeof window.__TAURI_INTERNALS__?.invoke === 'function'`, { timeoutMs: 30000, description: '真实 Tauri 页面就绪' })
    try {
      await ctx.waitFor(`document.body?.innerText?.includes('点击任意处进入')`, { timeoutMs: 10000, description: '欢迎层' })
      const vp = await ctx.viewport()
      await ctx.clickAt(Math.round(vp.innerWidth / 2), Math.round(vp.innerHeight - 36))
    } catch { /* A direct relaunch can skip the welcome layer. */ }
    await ctx.waitFor(`!document.body?.innerText?.includes('点击任意处进入')`, { timeoutMs: 15000, description: '欢迎层退出' })
    await ctx.sleep(1600)
    for (let attempt = 0; attempt < 2; attempt += 1) {
      if (await ctx.evaluate(`!!document.querySelector('[role="dialog"][aria-modal="true"]')`)) {
        await ctx.pressKey('escape')
        await ctx.sleep(450)
      }
    }
    await ctx.waitFor(`!!document.querySelector('.gstage .gitem') && document.querySelectorAll('.gcell').length > 100`, { timeoutMs: 35000, description: '仓库网格加载完成' })
    await ctx.sleep(1000)
    const data = await ctx.evaluate(`(async () => {
      const stage=document.querySelector('.gstage'), items=document.querySelector('.gitems'), wrap=document.querySelector('.gridwrap');
      const rect=o=>{const r=o.getBoundingClientRect();return {l:r.left,t:r.top,r:r.right,b:r.bottom,w:r.width,h:r.height}};
      const cells=[...document.querySelectorAll('.gcell')];
      const els=[...document.querySelectorAll('.gstage .gitem')];
      const visibleCells=cells.filter(c=>{const r=c.getBoundingClientRect();return r.width>0 && r.top>=wrap.getBoundingClientRect().top-10 && r.top<wrap.getBoundingClientRect().bottom}).slice(0,25).map(c=>{const r=rect(c);return {x:c.style.gridColumn,y:c.style.gridRow,l:r.l,t:r.t,w:r.w,h:r.h}});
      const visibleItems=els.filter(c=>{const r=c.getBoundingClientRect();return r.width>0 && r.top>=wrap.getBoundingClientRect().top-10 && r.top<wrap.getBoundingClientRect().bottom}).slice(0,35).map((c,i)=>{const r=rect(c);return {i,x:c.style.gridColumn,y:c.style.gridRow,l:r.l,t:r.t,w:r.w,h:r.h,text:c.innerText.trim().slice(0,45)}});
      const load=await ${invoke('stash_load',{id})};
      return {href:location.href, viewport:{w:innerWidth,h:innerHeight,dpr:devicePixelRatio}, stage:rect(stage),items:rect(items),wrap:rect(wrap),wrapScroll:{top:wrap.scrollTop,h:wrap.scrollHeight,cw:wrap.clientWidth,sw:wrap.scrollWidth},gcellCount:cells.length,gitemCount:els.length,firstCell:rect(cells[0]),visibleCells,visibleItems,loadKeys:Object.keys(load),sample:JSON.parse(JSON.stringify(load)).slice?undefined:null};
    })()`)
    await ctx.snapshot('geometry', data)
    await ctx.screenshot('stash')
    return { data }
  }
}
