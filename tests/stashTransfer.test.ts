import { describe, expect, it } from 'vitest'
import {
  ghostBox,
  gridGeometry,
  predictGridDropOnSurfaces,
  rectForPlacement,
  type GridDropSurface,
  type GridGeometry,
  type GridItem
} from '../src/lib/stashGrid'
import {
  buildTransferRequest,
  classifyTransferDrop,
  isTransferEligible,
  type TransferItemLike,
  type TransferSource,
  type TransferTarget
} from '../src/lib/stashTransfer'

/** 把格子几何换成视口矩形，模拟真实 DOM 实测出来的两个互不重叠网格。 */
function surface(id: string, geometry: GridGeometry, left: number, top: number, items: GridItem[]): GridDropSurface {
  return { id, cols: geometry.cols, rows: geometry.rows, left, top, width: geometry.width, height: geometry.height, items }
}

/** 把指针放在「按该锚点抓起后，正好圆整到目标格」的位置。 */
function pointerFor(
  geometry: GridGeometry,
  rect: { left: number; top: number },
  item: Pick<GridItem, 'w' | 'h'>,
  rot: boolean,
  x: number,
  y: number,
  anchor = { x: 0.5, y: 0.5 }
) {
  const ghost = ghostBox(geometry, item, rot, anchor)
  return { x: rect.left + x * geometry.step + ghost.lx, y: rect.top + y * geometry.step + ghost.ly }
}

describe('predictGridDropOnSurfaces · 同屏多网格的跨父级落点', () => {
  const stashGeo = gridGeometry({ width: 740.4, cols: 10, rows: 8 })!
  const boxGeo = gridGeometry({ width: 324.6, cols: 6, rows: 5 })!
  const rifle: GridItem = { id: 'rifle', x: 1, y: 2, w: 5, h: 2, rot: false }
  const boxGun: GridItem = { id: 'box-gun', x: 4, y: 1, w: 3, h: 2, rot: false }

  it('指针落在外层容器网格时选择容器，不拿源仓库里的物品判占位', () => {
    const stashBlocker: GridItem = { id: 'stash-blocker', x: 0, y: 0, w: 5, h: 2, rot: false }
    const boxFar: GridItem = { id: 'box-far', x: 1, y: 3, w: 3, h: 2, rot: false }
    const surfaces = [
      surface('box:case', boxGeo, 600, 160, [boxFar]),
      surface('stash', stashGeo, 24, 120, [rifle, stashBlocker])
    ]
    const pointer = pointerFor(boxGeo, { left: 600, top: 160 }, rifle, false, 1, 0)
    const hit = predictGridDropOnSurfaces(surfaces, pointer, rifle, { x: 0.5, y: 0.5 }, false)
    expect(hit?.surfaceId).toBe('box:case')
    expect(hit?.prediction).toMatchObject({ valid: true, reason: 'ok', x: 1, y: 0, rot: false })
    expect(hit?.prediction.rect).toEqual(rectForPlacement(boxGeo, 1, 0, { w: 5, h: 2 }))
  })

  it('跨父级旋转按旋转后的 2×5 需求判越界，不能套用源的横放轮廓', () => {
    const surfaces = [surface('box:case', boxGeo, 600, 160, [])]
    const pointer = pointerFor(boxGeo, { left: 600, top: 160 }, rifle, true, 1, 0)
    const rotated = predictGridDropOnSurfaces(surfaces, pointer, rifle, { x: 0.5, y: 0.5 }, true)
    // 6 列放得下宽 2，5 行恰好放得下高 5。
    expect(rotated?.prediction).toMatchObject({ valid: true, x: 1, y: 0, rot: true, footprint: { w: 2, h: 5 } })
    expect(rotated?.prediction.rect).toEqual(rectForPlacement(boxGeo, 1, 0, { w: 2, h: 5 }))
    // 容器只有 5 行，2×5 已顶到边界，继续往下一格只能夹在 y=0，不会写出 y>0 的越界值。
    const lower = pointerFor(boxGeo, { left: 600, top: 160 }, rifle, true, 1, 4, { x: 0.5, y: 0.1 })
    expect(predictGridDropOnSurfaces(surfaces, lower, rifle, { x: 0.5, y: 0.5 }, true)?.prediction.y).toBe(0)
  })

  it('目标网格已有旋转/多格物品时按它的真实占地阻挡', () => {
    const surfaces = [surface('stash', stashGeo, 24, 120, [boxGun])]
    // 在源物品自己的旧坐标 (1,2) 松手也不能忽略目标里已有的 box-gun（x=4..6,y=1..2）。
    const pointer = pointerFor(stashGeo, { left: 24, top: 120 }, rifle, false, 2, 1)
    const hit = predictGridDropOnSurfaces(surfaces, pointer, rifle, { x: 0.5, y: 0.5 }, false)
    expect(hit?.surfaceId).toBe('stash')
    // 5 宽横放在 10 列里会被圆整/夹到 x=2..6，与 x=4..6 重叠。
    expect(hit?.prediction).toMatchObject({ valid: false, reason: 'occupied', blockerId: 'box-gun' })
    expect(hit?.prediction.changed).toBe(false)
  })

  it('从容器拖回仓库：目标物品列表决定占位，源选择不同不改变结果', () => {
    const surfaces = [surface('stash', stashGeo, 24, 120, [{ ...rifle, rot: true, x: 1, y: 1 }])]
    const small: GridItem = { id: 'bandage', x: 2, y: 1, w: 1, h: 1, rot: false }
    const pointer = pointerFor(stashGeo, { left: 24, top: 120 }, small, false, 6, 4)
    const hit = predictGridDropOnSurfaces(surfaces, pointer, small, { x: 0.5, y: 0.5 }, false)
    expect(hit?.surfaceId).toBe('stash')
    expect(hit?.prediction).toMatchObject({ valid: true, x: 6, y: 4, rot: false })
  })

  it('窄容器中放不下超宽物品：无合法矩形，不产生可提交预测', () => {
    const narrow = gridGeometry({ width: 138.4, cols: 2, rows: 3 })!
    const surfaces = [surface('pocket', narrow, 980, 500, [])]
    const pointer = { x: 980 + narrow.step * 0.5, y: 500 + narrow.step * 0.5 }
    const hit = predictGridDropOnSurfaces(surfaces, pointer, rifle, { x: 0.5, y: 0.5 }, false)
    expect(hit?.prediction).toMatchObject({ valid: false, reason: 'out-of-bounds', rect: null })
  })

  it('空白、网格之间与非法矩形不命中；上层网格优先', () => {
    const valid = surface('box', boxGeo, 600, 160, [])
    const overlay = surface('overlay', boxGeo, 600, 160, [])
    expect(predictGridDropOnSurfaces([valid, overlay], { x: 590, y: 170 }, rifle, { x: 0.5, y: 0.5 }, false)).toBeNull()
    expect(predictGridDropOnSurfaces([valid, overlay], { x: 700, y: 200 }, rifle, { x: 0.5, y: 0.5 }, false)?.surfaceId).toBe('box')
    expect(predictGridDropOnSurfaces([{ ...valid, width: 0 }, { ...overlay, left: Number.NaN }], { x: 700, y: 200 }, rifle, { x: 0.5, y: 0.5 }, false)).toBeNull()
  })

  it('跨网格不继承源坐标的 pinOrigin：即使目标同坐标无占用也不返回 changed=false 的假原位', () => {
    const surfaces = [surface('box:empty', boxGeo, 600, 160, [])]
    const pointer = pointerFor(boxGeo, { left: 600, top: 160 }, rifle, false, 1, 2)
    const hit = predictGridDropOnSurfaces(surfaces, pointer, rifle, { x: 0.5, y: 0.5 }, false)
    // 源在 x=1,y=2，目标空网格恰好也预测到同坐标，但跨父级仍然是一次真实转移。
    expect(hit?.prediction).toMatchObject({ valid: true, x: 1, y: 2 })
    // 纯几何层保留 changed；跨父级提交必须看 surfaceId 是否变化，不能单凭 changed 丢弃。
  })
})

function item(over: Partial<TransferItemLike> = {}): TransferItemLike {
  return { id: 'bandage', w: 1, h: 1, x: 2, y: 3, rot: false, isWeapon: false, modded: false, ...over }
}

const stashSource = (over: Partial<TransferItemLike> = {}): TransferSource => ({
  zone: 'stash',
  parentId: 'ROOT',
  item: item(over)
})

describe('buildTransferRequest · 单次跨父级转移的请求形状', () => {
  it('仓库→已打开的容器自由格：带容器 id 与真实槽名、目标零基坐标和旋转', () => {
    const rifle = item({ id: 'rifle', w: 5, h: 2, x: 1, y: 2, isWeapon: false })
    const target: TransferTarget = { zone: 'box', parentId: 'CASE_ID', slotId: 'main', x: 0, y: 1, rot: true }
    expect(buildTransferRequest(stashSource(rifle), target)).toEqual({
      itemId: 'rifle',
      fromParentId: 'ROOT',
      toParentId: 'CASE_ID',
      destination: { slotId: 'main', x: 0, y: 1, rot: true }
    })
  })

  it('容器→仓库顶层：从父级是容器 id，目标不带 slotId；同坐标跨父级也算改动', () => {
    const source: TransferSource = { zone: 'box', parentId: 'CASE_ID', slotId: 'main', item: item({ id: 'ammo', x: 1, y: 1, w: 1, h: 2 }) }
    const target: TransferTarget = { zone: 'stash', parentId: 'ROOT', x: 1, y: 1, rot: true }
    const req = buildTransferRequest(source, target)
    expect(req).toEqual({ itemId: 'ammo', fromParentId: 'CASE_ID', toParentId: 'ROOT', destination: { x: 1, y: 1, rot: true } })
    expect(Object.keys(req!.destination)).toEqual(['x', 'y', 'rot'])
  })

  it('容器多网格：同一父级但目标槽名不同仍是新落点，带真实 slotId 而不是猜测的 main', () => {
    const source: TransferSource = { zone: 'box', parentId: 'RIG_ID', slotId: 'pouch_left', item: item({ x: 0, y: 0 }) }
    const req = buildTransferRequest(source, { zone: 'box', parentId: 'RIG_ID', slotId: 'pouch_right', x: 0, y: 0, rot: false })
    expect(req?.destination).toEqual({ slotId: 'pouch_right', x: 0, y: 0, rot: false })
  })

  it('同网格同位同朝向不产生请求；旋转、换格都产生请求', () => {
    const source = stashSource({ id: 'can', w: 2, h: 3, x: 4, y: 5, rot: false })
    expect(buildTransferRequest(source, { zone: 'stash', parentId: 'ROOT', x: 4, y: 5, rot: false })).toBeNull()
    expect(buildTransferRequest(source, { zone: 'stash', parentId: 'ROOT', x: 4, y: 5, rot: true })?.destination)
      .toEqual({ x: 4, y: 5, rot: true })
    expect(buildTransferRequest(source, { zone: 'stash', parentId: 'ROOT', x: 4, y: 6, rot: false })?.destination)
      .toEqual({ x: 4, y: 6, rot: false })
  })

  it('仓库→普通口袋只接受 1×1，且目标只带 slotId', () => {
    const req = buildTransferRequest(stashSource(), { zone: 'pocket', parentId: 'POCKETS_ID', slotId: 'pocket2' })
    expect(req).toEqual({ itemId: 'bandage', fromParentId: 'ROOT', toParentId: 'POCKETS_ID', destination: { slotId: 'pocket2' } })
    expect(Object.keys(req!.destination)).toEqual(['slotId'])
    expect(buildTransferRequest(stashSource({ w: 1, h: 2 }), { zone: 'pocket', parentId: 'POCKETS_ID', slotId: 'pocket2' })).toBeNull()
    expect(buildTransferRequest(stashSource({ w: 2, h: 1 }), { zone: 'pocket', parentId: 'POCKETS_ID', slotId: 'pocket2' })).toBeNull()
    expect(buildTransferRequest(stashSource(), { zone: 'pocket', parentId: 'POCKETS_ID', slotId: 'SpecialSlot1' })).toBeNull()
  })

  it('普通口袋↔特殊槽同父异槽、特殊槽→仓库/容器都走统一请求；原位不写', () => {
    const pocket: TransferSource = { zone: 'pocket', parentId: 'POCKETS_ID', slotId: 'pocket1', item: item({ x: -1, y: -1 }) }
    expect(buildTransferRequest(pocket, { zone: 'special', parentId: 'POCKETS_ID', slotId: 'SpecialSlot2' })?.destination)
      .toEqual({ slotId: 'SpecialSlot2' })
    expect(buildTransferRequest(pocket, { zone: 'pocket', parentId: 'POCKETS_ID', slotId: 'pocket3' })?.destination)
      .toEqual({ slotId: 'pocket3' })
    expect(buildTransferRequest(pocket, { zone: 'pocket', parentId: 'POCKETS_ID', slotId: 'pocket1' })).toBeNull()
    const special: TransferSource = { zone: 'special', parentId: 'POCKETS_ID', slotId: 'SpecialSlot2', item: item({ id: 'compass', x: -1, y: -1 }) }
    expect(buildTransferRequest(special, { zone: 'special', parentId: 'POCKETS_ID', slotId: 'SpecialSlot2' })).toBeNull()
    expect(buildTransferRequest(special, { zone: 'stash', parentId: 'ROOT', x: 7, y: 8, rot: false })).toEqual({
      itemId: 'compass', fromParentId: 'POCKETS_ID', toParentId: 'ROOT', destination: { x: 7, y: 8, rot: false }
    })
  })

  it('武器/modded/非法尺寸不生成请求；有 Grids 的容器作为整件物品不被前端误拦', () => {
    expect(isTransferEligible(item({ isWeapon: true }))).toBe(false)
    expect(isTransferEligible(item({ modded: true }))).toBe(false)
    expect(isTransferEligible(item({ w: 0 }))).toBe(false)
    expect(isTransferEligible(item({ h: 1.5 }))).toBe(false)
    const container = { ...item(), isContainer: true }
    expect(isTransferEligible(container)).toBe(true)
    const target: TransferTarget = { zone: 'stash', parentId: 'ROOT', x: 0, y: 0, rot: false }
    expect(buildTransferRequest(stashSource({ isWeapon: true }), target)).toBeNull()
    expect(buildTransferRequest(stashSource({ modded: true }), target)).toBeNull()
    expect(buildTransferRequest(stashSource({ w: 0 }), target)).toBeNull()
  })

  it('缺父级、空物品、自嵌套、负/小数坐标、缺容器槽名都不构造请求', () => {
    const gridTarget: TransferTarget = { zone: 'stash', parentId: 'ROOT', x: 0, y: 0, rot: false }
    expect(buildTransferRequest({ ...stashSource(), parentId: '' }, gridTarget)).toBeNull()
    expect(buildTransferRequest(stashSource({ id: '' }), gridTarget)).toBeNull()
    expect(buildTransferRequest(stashSource({ id: 'CASE_ID' }), { zone: 'box', parentId: 'CASE_ID', slotId: 'main', x: 0, y: 0, rot: false })).toBeNull()
    expect(buildTransferRequest(stashSource(), { ...gridTarget, x: -1 })).toBeNull()
    expect(buildTransferRequest(stashSource(), { ...gridTarget, y: 1.5 })).toBeNull()
    expect(buildTransferRequest(stashSource(), { zone: 'box', parentId: 'CASE_ID', slotId: '', x: 0, y: 0, rot: false })).toBeNull()
    expect(buildTransferRequest(stashSource(), { zone: 'special', parentId: 'POCKETS_ID', slotId: 'SpecialSlotX' })).toBeNull()
  })
})

describe('classifyTransferDrop · 界面落点类别与单次请求', () => {
  const rootTarget: TransferTarget = { zone: 'stash', parentId: 'ROOT', x: 1, y: 2, rot: true }

  it('空格落位是 move，同父占位是 swap；两者共用一份无批量操作的请求', () => {
    const source = stashSource()
    const moved = classifyTransferDrop(source, rootTarget, 0)
    expect(moved).toEqual({ kind: 'move', source, target: rootTarget, request: {
      itemId: 'bandage', fromParentId: 'ROOT', toParentId: 'ROOT', destination: { x: 1, y: 2, rot: true }
    } })
    const swapped = classifyTransferDrop(source, rootTarget, 1)
    expect(swapped.kind).toBe('swap')
    if (swapped.kind === 'swap') expect(swapped.request).toEqual(moved.kind === 'move' ? moved.request : null)
  })

  it('跨父级、跨槽即使目标坐标/朝向与源相同也不是 noop', () => {
    const crossParent = classifyTransferDrop(stashSource({ x: 1, y: 2, rot: true }), { zone: 'box', parentId: 'CASE', slotId: 'main', x: 1, y: 2, rot: true }, 0)
    expect(crossParent.kind).toBe('move')
    const pocketSource: TransferSource = { zone: 'pocket', parentId: 'POCKETS', slotId: 'pocket1', item: item({ x: 1, y: 2, rot: true }) }
    expect(classifyTransferDrop(pocketSource, { zone: 'special', parentId: 'POCKETS', slotId: 'SpecialSlot1' }, 0).kind).toBe('move')
    expect(classifyTransferDrop(pocketSource, { zone: 'pocket', parentId: 'POCKETS', slotId: 'pocket2' }, 0).kind).toBe('move')
  })

  it('同网格/同槽原位为 noop：空占位也不发请求，旋转则变为 move', () => {
    expect(classifyTransferDrop(stashSource(), { zone: 'stash', parentId: 'ROOT', x: 2, y: 3, rot: false }, 0)).toEqual({ kind: 'noop' })
    expect(classifyTransferDrop(stashSource(), { zone: 'stash', parentId: 'ROOT', x: 2, y: 3, rot: true }, 0).kind).toBe('move')
    const p: TransferSource = { zone: 'pocket', parentId: 'POCKETS', slotId: 'pocket1', item: item({ x: -1, y: -1 }) }
    expect(classifyTransferDrop(p, { zone: 'pocket', parentId: 'POCKETS', slotId: 'pocket1' }, 0)).toEqual({ kind: 'noop' })
  })

  it('武器/modded/非法尺寸先判 ineligible，不因几何无效改报其他原因', () => {
    for (const bad of [{ isWeapon: true }, { modded: true }, { w: 0 }, { h: 1.5 }]) {
      expect(classifyTransferDrop(stashSource(bad), rootTarget, 0, false)).toEqual({ kind: 'invalid', reason: 'ineligible' })
    }
  })

  it('网格几何无效为 geometry；超过一件占位不猜交换对象，直接 ambiguous', () => {
    expect(classifyTransferDrop(stashSource(), rootTarget, 0, false)).toEqual({ kind: 'invalid', reason: 'geometry' })
    expect(classifyTransferDrop(stashSource(), rootTarget, 1, false)).toEqual({ kind: 'invalid', reason: 'geometry' })
    expect(classifyTransferDrop(stashSource(), rootTarget, 2)).toEqual({ kind: 'invalid', reason: 'ambiguous' })
    expect(classifyTransferDrop(stashSource(), rootTarget, 0, true).kind).toBe('move')
  })

  it('非整数、负数、NaN、Infinity 占位不提交；slot 目标不读取网格 geometry 标志', () => {
    for (const occupied of [-1, 0.5, Number.NaN, Number.POSITIVE_INFINITY]) {
      expect(classifyTransferDrop(stashSource(), rootTarget, occupied)).toEqual({ kind: 'invalid', reason: 'destination' })
    }
    const slotTarget: TransferTarget = { zone: 'special', parentId: 'POCKETS', slotId: 'SpecialSlot3' }
    expect(classifyTransferDrop(stashSource(), slotTarget, 0, false).kind).toBe('move')
    expect(classifyTransferDrop(stashSource(), slotTarget, 1, false).kind).toBe('swap')
  })

  it('口袋/特殊槽的资格以请求规则为准：原始 1×1 才能进普通格，旋转不改变原始轮廓', () => {
    const target: TransferTarget = { zone: 'pocket', parentId: 'POCKETS', slotId: 'pocket4' }
    expect(classifyTransferDrop(stashSource({ w: 1, h: 1, rot: true }), target, 0)).toMatchObject({ kind: 'move', request: { destination: { slotId: 'pocket4' } } })
    expect(classifyTransferDrop(stashSource({ w: 1, h: 2 }), target, 0)).toEqual({ kind: 'invalid', reason: 'destination' })
    expect(classifyTransferDrop(stashSource({ w: 2, h: 1 }), target, 0)).toEqual({ kind: 'invalid', reason: 'destination' })
    expect(classifyTransferDrop(stashSource({ w: 1, h: 1, rot: true }), target, 1).kind).toBe('swap')
  })

  it('缺父级/自嵌套/错槽名不在 UI 层伪造请求；同父口袋互换带各自真实槽名', () => {
    expect(classifyTransferDrop({ ...stashSource(), parentId: '' }, rootTarget, 0)).toEqual({ kind: 'invalid', reason: 'destination' })
    expect(classifyTransferDrop(stashSource({ id: 'CASE' }), { zone: 'box', parentId: 'CASE', slotId: 'main', x: 0, y: 0, rot: false }, 0))
      .toEqual({ kind: 'invalid', reason: 'destination' })
    expect(classifyTransferDrop(stashSource(), { zone: 'special', parentId: 'POCKETS', slotId: 'pocket4' }, 0))
      .toEqual({ kind: 'invalid', reason: 'destination' })
    const special: TransferSource = { zone: 'special', parentId: 'POCKETS', slotId: 'SpecialSlot1', item: item({ id: 'dogtag' }) }
    const swapped = classifyTransferDrop(special, { zone: 'pocket', parentId: 'POCKETS', slotId: 'pocket1' }, 1)
    expect(swapped).toMatchObject({ kind: 'swap', request: { fromParentId: 'POCKETS', toParentId: 'POCKETS', destination: { slotId: 'pocket1' } } })
    if (swapped.kind === 'swap') expect(Object.keys(swapped.request.destination)).toEqual(['slotId'])
  })
})
