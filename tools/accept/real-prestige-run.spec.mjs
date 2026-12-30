// 真实转生验收：隔离 SPT 5 夹具、真 Tauri IPC、写前整档备份、重建、发奖与读回复核。
import fs from 'node:fs'
import path from 'node:path'
import crypto from 'node:crypto'
const ROOT = path.resolve('src-tauri/target/quiet-accept/appdata')
const PROFILE = path.join(ROOT, 'semantics', 'SPT_Runtime', 'user', 'profiles', '6b238731e798324858b36026.json')
const BACKUPS = path.join(ROOT, 'backups')
const TEMPLATES = path.join(ROOT, 'semantics', 'SPT_Runtime', 'SPT_Data', 'database', 'templates')
const sha = (b) => crypto.createHash('sha256').update(b).digest('hex')
const assert = (ok, m) => { if (!ok) throw new Error(`验收断言失败：${m}`) }
const files = () => { const out=[]; const walk=(d)=>{ if(!fs.existsSync(d))return; for(const e of fs.readdirSync(d,{withFileTypes:true})){const p=path.join(d,e.name); if(e.isDirectory())walk(p); else out.push({p,sha:sha(fs.readFileSync(p))})}}; walk(BACKUPS); return out }
export default {
 name: '真实转生：确认后整档备份、官方模板重建 PMC、技能继承、晋升记录与奖励实装', backend: 'editor-real', route: '/prestige', timeoutMs: 180000,
 async run(ctx) {
  const wait = (e,d,t=20000) => ctx.waitFor(e,{timeoutMs:t,description:d}); const sleep=(n)=>ctx.sleep(n)
  await wait(`location.origin === 'http://tauri.localhost' && typeof window.__TAURI_INTERNALS__?.invoke === 'function'`,'真实 Tauri 页面',30000)
  await sleep(2200)
  for(let i=0;i<12;i++){const open=await ctx.evaluate(`!!document.querySelector('[role="alertdialog"][aria-modal="true"], [role="dialog"][aria-modal="true"]')`); if(!open)break; await ctx.pressKey('escape'); await sleep(350)}
  await wait(`!!document.querySelector('.level-card') && !document.querySelector('.sp')`,'转生页面载入')
  const raw0=fs.readFileSync(PROFILE); const old=JSON.parse(raw0.toString()); const oldUnlocks=old.customisationUnlocks.length; const oldTar=old.characters.pmc.TarCoinBalance??0; const oldBackups=files()
  const profilesTpl=JSON.parse(fs.readFileSync(path.join(TEMPLATES,'profiles.json'))); const tierTpl=JSON.parse(fs.readFileSync(path.join(TEMPLATES,'prestige.json'))); const base=profilesTpl[old.info.edition].usec.character; const firstCfg=tierTpl.elements[0].transferConfigs
  assert(old.spt.version.startsWith('5.0.0') && old.characters.pmc.Info.PrestigeLevel===0 && oldUnlocks===36,'夹具初始 0 阶、36 项外观解锁')
  const clean = (d,cls)=>wait(`(() => {const c=document.querySelector('.level-card');return c?.querySelector('.level-value b')?.innerText.trim()===${JSON.stringify(String(d))}&&c.querySelector('.level-status > span')?.classList.contains(${JSON.stringify(cls)})})()` ,`界面 ${d}/${cls}`)
  await clean(0,'clean')
  const dismiss=async()=>{for(let i=0;i<6;i++){const own=await ctx.evaluate(`!!document.querySelector('.level-card [role="alertdialog"]') || [...document.querySelectorAll('[role="alertdialog"]')].some(x=>x.querySelector('h3')?.innerText.includes('确认转生'))`); if(own)break; const open=await ctx.evaluate(`!!document.querySelector('[role="dialog"][aria-modal="true"], [role="alertdialog"][aria-modal="true"]')`); if(!open)break; await ctx.pressKey('escape'); await sleep(350)}}
  await dismiss(); await ctx.click('.level-stepper .step-btn:nth-child(3)'); await clean(1,'dirty')
  assert(fs.readFileSync(PROFILE).equals(raw0),'点加号只改草稿')
  await dismiss(); await ctx.screenshot('prestige-real-01-draft')
  await ctx.click('.level-card .btn.btn-primary'); await wait(`!!document.querySelector('[role="alertdialog"]')`,'确认框')
  const dlg=await ctx.evaluate(`document.querySelector('[role="alertdialog"]').innerText`); assert(dlg.includes('确认转生到第 1 阶')&&dlg.includes('重建角色')&&dlg.includes('确认执行转生'),'确认框如实说明真实转生'); await ctx.screenshot('prestige-real-02-confirm')
  assert(fs.readFileSync(PROFILE).equals(raw0),'确认前不写盘')
  await ctx.click('[role="alertdialog"] .btn.btn-primary')
  await wait(`document.querySelector('.level-status > span')?.classList.contains('saved') && document.querySelector('.level-value b')?.innerText.trim()==='1'`,'真实转生完成并读回 1 阶',60000)
  try { await ctx.screenshot('prestige-real-03-done') } catch (e) { console.warn(`完成后截图受隐藏窗口限制，继续做盘面断言：${e.message}`) }
  const raw1=fs.readFileSync(PROFILE); const next=JSON.parse(raw1.toString()); const p=next.characters.pmc; const ids=['6aad4b9ebe4ab598ffc34517']
  assert(p.Info.PrestigeLevel===1 && p.Info.PrestigeLevels.pve===1 && p.Info.PrestigeLevels.regular===0 && p.Info.SelectedPrestigeGameMode==='pve','当前显示档位与 PvE 档位写为 1，常规档保持 0')
  for(const key of ['CarExtractCounts','CoopExtractCounts']){const v=p[key];assert(v!==null&&typeof v==='object'&&!Array.isArray(v),`PMC 运行期字段 ${key} 必须保留为 JSON 对象，不能缺失或写成 null`)}
  assert(JSON.stringify(next.characters.scav)===JSON.stringify(old.characters.scav),'Scav 角色原样保留，不套用 PMC 的补字段规则')
  for(const key of Object.keys(old.characters.pmc)){if(key==='CarExtractCounts'||key==='CoopExtractCounts'||key in base)continue;assert(key in p&&JSON.stringify(p[key])===JSON.stringify(old.characters.pmc[key]),`旧 PMC 未建模字段 ${key} 必须原样保留`)}
  assert(typeof p.Prestige[ids[0]]==='number' && Object.keys(p.Prestige).length===1,'晋升记录写入官方第一阶 ID 与时间')
 assert(p.Info.Level===1 && p.Info.Experience===0,'转生后角色从 1 级、0 经验重新开始，不继承特殊版本模板的预设等级')
 const tcfg=profilesTpl[old.info.edition][p.Info.Side.toLowerCase()].trader; const tids=Object.keys(tcfg.initialLoyaltyLevel)
 assert(Object.keys(p.TradersInfo).length===tids.length && tids.length>=10,'所有商人都按服务器初始配置重新建立')
 for(const id of tids){const baseTrader=JSON.parse(fs.readFileSync(path.join(TEMPLATES,'..','traders',id,'base.json'))).base??JSON.parse(fs.readFileSync(path.join(TEMPLATES,'..','traders',id,'base.json')));const got=p.TradersInfo[id];const lvl=tcfg.initialLoyaltyLevel[id]??1;const standing=tcfg.initialStanding?.[id]??tcfg.initialStanding?.default??0;let unlocked=baseTrader.unlockedByDefault??false;if(tcfg.lockedByDefaultOverride?.includes(id))unlocked=true;if(id==='5a7c2eca46aef81a7ca2145d')unlocked=tcfg.jaegerUnlocked??unlocked;assert(got&&got.loyaltyLevel===lvl&&got.standing===standing&&got.salesSum===(tcfg.initialSalesSum??0)&&got.unlocked===unlocked&&got.disabled===false&&got.nextResupply===baseTrader.nextResupply,`商人 ${id} 的等级、声望、销售、解锁与补货时间符合官方重置口径`)}
 assert(p.Info.Nickname==='T55' && p.Info.LowerNickname==='t55' && p._id===old.characters.pmc._id && p.aid===old.characters.pmc.aid,'人物身份沿用')
  assert(Array.isArray(p.Quests) && p.Quests.length<old.characters.pmc.Quests.length && p.TradersInfo && typeof p.TradersInfo==='object','任务按官方模板重置，商人表保持可序列化对象')
  assert(p.Inventory.items.length===base.Inventory.items.length+2 && p.Inventory.items.length<old.characters.pmc.Inventory.items.length,'旧仓库替换为官方初始仓库并多出两件转生奖励')
  assert(p.RepeatableQuests.length===0 && p.Hideout.Seed!==old.characters.pmc.Hideout.Seed && /^[0-9a-f]{32}$/.test(p.Hideout.Seed),'新档重复任务清空，藏身处生成新的 32 位十六进制种子')
  assert(Object.keys(next.dialogues).length===0,'旧消息随官方空对话模板清空')
  const newIds=new Set(p.Inventory.items.map(x=>x._id)); assert(newIds.size===p.Inventory.items.length,'物品实例 ID 全部唯一')
  const rewardTpls=['6aa2d63bcff7211b380d9f77','67614b542eb91250020f2b86']; for(const tpl of rewardTpls){ assert(p.Inventory.items.some(x=>x._tpl===tpl),`奖励物品 ${tpl} 已实际放进新仓库`) }
  assert(p.TarCoinBalance===base.TarCoinBalance+50 && oldTar!==p.TarCoinBalance,'以官方新档余额为底，第一阶 50 塔币已到账')
  const commonKeep=1-firstCfg.skillConfig.transferMultiplier; const masteryKeep=1-firstCfg.masteringConfig.transferMultiplier
  for(const before of old.characters.pmc.Skills.Common){const after=p.Skills.Common.find(x=>x.Id===before.Id);const expected=before.Progress*commonKeep+(before.Id==='Charisma'?100:0);assert(after&&Math.abs(after.Progress-expected)<0.01,`技能 ${before.Id} 按官方比例继承并叠加奖励：期望 ${expected}，实际 ${after?.Progress}`)}
  assert(p.Skills.Mastering.length===old.characters.pmc.Skills.Mastering.length,'模板缺失的专精按官方做法带入')
  for(const before of old.characters.pmc.Skills.Mastering){const after=p.Skills.Mastering.find(x=>x.Id===before.Id);const expected=before.Progress*masteryKeep;assert(after&&Math.abs(after.Progress-expected)<0.01,`专精 ${before.Id} 按官方比例继承：期望 ${expected}，实际 ${after?.Progress}`)}
  const charm=p.Skills.Common.find(x=>x.Id==='Charisma')
  assert(p.Achievements['676091c0f457869a94017a23']>0,'第一阶晋升成就已写入')
  assert(next.customisationUnlocks.length===oldUnlocks+6 && next.customisationUnlocks.slice(oldUnlocks).every(x=>x.source==='prestige'),'六项外观奖励写入并标记 prestige 来源')
  const added=files().filter(x=>!oldBackups.some(y=>y.p===x.p&&y.sha===x.sha)); assert(added.length===1&&added[0].sha===sha(raw0),'写前整档备份保留且与原始字节完全一致')
  const over=await ctx.evaluate(`window.__TAURI_INTERNALS__.invoke('prestige_load')`); assert(over.prestigeLevel===1&&over.claims.length===1&&over.claims[0].stage===1,'后端读回晋升记录与阶位')
  console.log(JSON.stringify({ ok:true, backup:added[0].p, items:p.Inventory.items.length, charisma:charm.Progress, tarcoin:p.TarCoinBalance, unlocks:next.customisationUnlocks.length }))
 }
}
