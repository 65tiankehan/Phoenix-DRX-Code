import { readFileSync } from 'node:fs'
import { beforeEach, describe, expect, it, vi } from 'vitest'

const invokeMock = vi.hoisted(() => vi.fn())
vi.mock('@tauri-apps/api/core', () => ({ invoke: invokeMock }))

import { phxClothing } from '../src/lib/ipc'

// 角色页收尾：档案绑定必须真的到 IPC，读回/切换也不能把旧档留给当前页继续编辑。
describe('角色页按档案保存与加载屏障', () => {
  const page = readFileSync('src/routes/character/+page.svelte', 'utf8')

  beforeEach(() => {
    invokeMock.mockReset().mockResolvedValue(null)
  })

  it('服装读写把显式档案 ID 交给后端', async () => {
    await phxClothing.load('profile-a')
    expect(invokeMock).toHaveBeenLastCalledWith('clothing_load', { profileId: 'profile-a' })

    await phxClothing.save(['suit-a'], 'head-a', 'voice-a', 'profile-a')
    expect(invokeMock).toHaveBeenLastCalledWith('clothing_save', {
      ownedSuiteIds: ['suit-a'],
      head: 'head-a',
      voice: 'voice-a',
      profileId: 'profile-a'
    })
  })

  it('保存与保存后读回沿用当前已加载服装的档案', () => {
    expect(page).toContain('const d = await phxClothing.load(id)')
    expect(page).toContain('const profileId = clothProfileId')
    expect(page).toContain('await phxClothing.save(owned, head, voice, profileId)')
    expect(page).toContain('if (clothRevision === revision && clothProfileId === profileId)')
    expect(page).toContain('await refreshClothing(revision, profileId)')
  })

  it('换档先撤下旧服装，失败不保留可写旧基线；保存后的固定档读回失败保留草稿', () => {
    expect(page).toContain('if (clothProfileId !== id) resetClothing(false)')
    expect(page).toMatch(/if \(!pinned\) resetClothing\(true\)/)
    expect(page).toMatch(/cloth = null\s+clothProfileId = ''\s+clothOwned\.clear\(\)/)
    expect(page).toMatch(/if \(!pinned\) resetClothing\(true\)\s+toast\.error\(String\(e\)\)/)
  })

  it('角色加载屏障在提交时启用，并由该次读取的 finally 释放', () => {
    expect(page).toContain('<div class="page" inert={booting}>')
    expect(page).toMatch(/finally \{\s*if \(request === refreshRequest\) booting = false\s*\}/)
  })
})
