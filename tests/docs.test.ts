import { existsSync, readFileSync, readdirSync, statSync } from 'node:fs'
import { join, resolve } from 'node:path'
import { describe, expect, it } from 'vitest'

/**
 * 文档断言守卫：把「文档说做了 / 没做」与代码事实绑在一起。
 *
 * 为什么需要它：2026-12-05 盘点发现一处系统性失真——整理抽屉的预览 / 撤回 / 收行 /
 * 多方案四条早就落地，面向玩家的 wiki 还写着「还没做」。根因不是笔误，是清账机制缺一个环：
 * 功能落地时只给交接卷打勾，没人回头改 wiki、视觉基线、发版历史表。
 *
 * 机制本体 = docs/gates/文档断言.json 里的一行行断言：
 *   - anchor 必须真的出现在那份文档里（删了句子 → 红，逼你回来改断言）
 *   - probe 指向的代码必须真的存在（expect=present）或真的不存在（expect=absent）
 *     （做了却没更新文档 → 红，逼你把「未做」改成「已做」）
 *
 * 新增断言 = 加一条 JSON，不在测试里写死逻辑。
 */

const root = resolve(import.meta.dirname, '..')
const registryPath = join(root, 'docs/gates/文档断言.json')
const pkg = JSON.parse(readFileSync(join(root, 'package.json'), 'utf-8')) as { version: string }

type Probe = {
  kind: 'grep' | 'doc-version' | 'release-history' | 'doc-order'
  path?: string
  pattern?: string
  expect?: 'present' | 'absent'
  doc?: string
  anchors?: string[]
}

type Claim = {
  id: string
  say: string
  doc: string
  anchor?: string
  probe: Probe
}

const registry = JSON.parse(readFileSync(registryPath, 'utf-8')) as { claims: Claim[] }

const TEXT_EXT = ['.rs', '.ts', '.svelte', '.js', '.json', '.md', '.css']

/** 深度优先收集文本文件（跳过 target / build / node_modules） */
function walk(dir: string): string[] {
  const out: string[] = []
  for (const name of readdirSync(dir)) {
    if (name === 'target' || name === 'build' || name === 'node_modules' || name === '.git') continue
    const p = join(dir, name)
    if (statSync(p).isDirectory()) out.push(...walk(p))
    else if (TEXT_EXT.some((e) => name.endsWith(e))) out.push(p)
  }
  return out
}

function grepHits(path: string, pattern: string): number {
  const re = new RegExp(pattern, 'm')
  const files = statSync(path).isDirectory() ? walk(path) : [path]
  let hits = 0
  for (const f of files) {
    if (re.test(readFileSync(f, 'utf-8'))) hits += 1
  }
  return hits
}

function docVersion(docPath: string): string | null {
  const m = readFileSync(docPath, 'utf-8').match(/\*\*版本\*\*：(\d+\.\d+\.\d+)/)
  return m ? m[1] : null
}

function releaseHistoryLastVersion(docPath: string): string | null {
  const rows = [...readFileSync(docPath, 'utf-8').matchAll(/^\| (v\d+\.\d+\.\d+) \|/gm)]
  return rows.length ? rows[rows.length - 1][1].slice(1) : null
}

describe('文档断言（docs/gates/文档断言.json）', () => {
  it('断言 id 唯一', () => {
    const ids = registry.claims.map((c) => c.id)
    expect(new Set(ids).size, `重复 id: ${ids.join(', ')}`).toBe(ids.length)
  })

  for (const claim of registry.claims) {
    describe(`${claim.id} — ${claim.say}`, () => {
      it('文档存在且 anchor 在文中', () => {
        const docPath = join(root, claim.doc)
        expect(existsSync(docPath), `文档不存在：${claim.doc}`).toBe(true)
        if (!claim.anchor) return
        const text = readFileSync(docPath, 'utf-8')
        expect(
          text.includes(claim.anchor),
          `「${claim.doc}」里找不到 ${JSON.stringify(claim.anchor)}；改过文档就把断言里的 anchor 一起改`
        ).toBe(true)
      })

      it('代码探针与断言一致', () => {
        const probe = claim.probe
        if (probe.kind === 'doc-version') {
          expect(docVersion(join(root, claim.doc))).toBe(pkg.version)
          return
        }
        if (probe.kind === 'release-history') {
          expect(
            releaseHistoryLastVersion(join(root, claim.doc)),
            '发版流程历史表没跟上 package.json：发版时补一行'
          ).toBe(pkg.version)
          return
        }
        if (probe.kind === 'doc-order') {
          const text = readFileSync(join(root, probe.doc!), 'utf-8')
          let last = -1
          for (const anchor of probe.anchors ?? []) {
            const at = text.indexOf(anchor, last + 1)
            expect(
              at,
              `「${probe.doc}」里 ${JSON.stringify(anchor)} 不在期望位置上（顺序被改了或句子被删了）`
            ).toBeGreaterThan(last)
            last = at
          }
          return
        }
        const target = join(root, probe.path!)
        expect(existsSync(target), `探针路径不存在：${probe.path}`).toBe(true)
        const hits = grepHits(target, probe.pattern!)
        if (probe.expect === 'absent') {
          expect(
            hits,
            `${probe.path} 里出现了 /${probe.pattern}/，说明这件事已经做了：把文档改成「已做」并删掉这条 gaps 断言`
          ).toBe(0)
        } else {
          expect(hits, `${probe.path} 里找不到 /${probe.pattern}/，文档说做了但代码没有：先查是不是被改名/删除`).toBeGreaterThan(0)
        }
      })
    })
  }
})
