import { describe, expect, it } from 'vitest'
import { changedSkillRows, markSkillRowsSaved, snapshotSkillProgress } from '../src/lib/skillsPatch'
import type { PhxSkillSideData, PhxSkillRow } from '../src/lib/ipc'

function row(id: string, progress: number, bot = false): PhxSkillRow {
  return { id, name: id, progress, cap: 5100, bot }
}

function side(common: PhxSkillRow[], mastering: PhxSkillRow[] = []): PhxSkillSideData {
  return { common, mastering }
}

describe('原版技能自动保存只提交改动行', () => {
  it('未操作时，即使普通技能和武器熟练带小数也不生成写盘载荷', () => {
    const pmc = side([row('Endurance', 109.970825), row('Health', 57.8457832)], [row('M4A1', 14.8499985)])
    const scav = side([row('Endurance', 0.5)])
    const saved = snapshotSkillProgress(pmc, scav)
    expect(changedSkillRows(pmc, scav, saved)).toEqual([])
  })

  it('点一次耐力只提交耐力，其他带小数或整数的行不进入载荷', () => {
    const pmc = side([row('Endurance', 109.970825), row('Strength', 37.1249962), row('BotReload', 0, true)])
    const scav = side([row('Endurance', 0.5)], [row('M4A1', 14.8499985)])
    const saved = snapshotSkillProgress(pmc, scav)
    pmc.common[0].progress = 200
    expect(changedSkillRows(pmc, scav, saved)).toEqual([
      { side: 'pmc', group: 'Common', id: 'Endurance', progress: 200 }
    ])
  })

  it('保存成功更新基线；再次编辑只发新改动，改回基线不发送', () => {
    const pmc = side([row('Endurance', 100), row('Strength', 37.1249962)])
    const scav = side([], [row('M4A1', 14.8499985)])
    const saved = snapshotSkillProgress(pmc, scav)
    pmc.common[0].progress = 200
    const first = changedSkillRows(pmc, scav, saved)
    markSkillRowsSaved(first, saved)
    expect(changedSkillRows(pmc, scav, saved)).toEqual([])
    pmc.common[0].progress = 300
    scav.mastering[0].progress = 100
    expect(changedSkillRows(pmc, scav, saved)).toEqual([
      { side: 'pmc', group: 'Common', id: 'Endurance', progress: 300 },
      { side: 'scav', group: 'Mastering', id: 'M4A1', progress: 100 }
    ])
    pmc.common[0].progress = 200
    expect(changedSkillRows(pmc, scav, saved)).toEqual([
      { side: 'scav', group: 'Mastering', id: 'M4A1', progress: 100 }
    ])
  })
})
