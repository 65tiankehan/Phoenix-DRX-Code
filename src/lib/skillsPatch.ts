import type { PhxSkillRow, PhxSkillSideData, PhxSkillsSaveRow } from './ipc'

type SkillSideName = 'pmc' | 'scav'
type SkillGroupName = 'Common' | 'Mastering'

const SIDES: readonly SkillSideName[] = ['pmc', 'scav']
const GROUPS: readonly SkillGroupName[] = ['Common', 'Mastering']

function keyOf(side: string, group: string, id: string): string {
  return JSON.stringify([side, group, id])
}

function rowsOf(side: SkillSideName, group: SkillGroupName, pmc: PhxSkillSideData, scav: PhxSkillSideData) {
  return (side === 'pmc' ? pmc : scav)[group === 'Common' ? 'common' : 'mastering']
}

/** 记录刚读回（或刚保存）的界面数值，作为后续自动保存的基线。 */
export function snapshotSkillProgress(pmc: PhxSkillSideData, scav: PhxSkillSideData): Map<string, number> {
  const snapshot = new Map<string, number>()
  for (const side of SIDES) {
    for (const group of GROUPS) {
      for (const row of rowsOf(side, group, pmc, scav)) {
        snapshot.set(keyOf(side, group, row.id), row.progress)
      }
    }
  }
  return snapshot
}

/**
 * 只返回用户实际动过的行。
 * 存档里的技能 Progress 可带小数，而原版界面按整数点数展示；未动的行不能把截断后的展示值写回档案。
 */
export function changedSkillRows(
  pmc: PhxSkillSideData,
  scav: PhxSkillSideData,
  saved: ReadonlyMap<string, number>
): PhxSkillsSaveRow[] {
  const changed: PhxSkillsSaveRow[] = []
  for (const side of SIDES) {
    for (const group of GROUPS) {
      for (const row of rowsOf(side, group, pmc, scav)) {
        if (saved.get(keyOf(side, group, row.id)) !== row.progress) {
          changed.push({ side, group, id: row.id, progress: row.progress })
        }
      }
    }
  }
  return changed
}

/** 只在写入成功后调用；保存期间发生的新编辑会继续与本次写入值比较。 */
export function markSkillRowsSaved(rows: readonly PhxSkillsSaveRow[], saved: Map<string, number>): void {
  for (const row of rows) saved.set(keyOf(row.side, row.group, row.id), row.progress)
}

// 供类型检查：PhxSkillRow 的进度是数值，而不是仅限整数的字符串或定点小数类型。
export type SkillProgress = PhxSkillRow['progress']
