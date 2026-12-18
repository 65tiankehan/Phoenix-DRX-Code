import { beforeEach, describe, expect, it, vi } from 'vitest'

const invokeMock = vi.hoisted(() => vi.fn())
vi.mock('@tauri-apps/api/core', () => ({ invoke: invokeMock }))

import { phxStash, type PhxStashTransferRequest } from '../src/lib/ipc'

// 跨父级转移的字段名以 Rust serde 为准：请求原样交给单次写命令，不拼旧 save op 列表。
describe('特殊槽 / 仓库跨父级转移 IPC', () => {
  beforeEach(() => {
    invokeMock.mockReset().mockResolvedValue({ backupPath: 'C:/backup/profile.json' })
  })

  it('网格落点把档案 id、显式父级和精确坐标交给 stash_transfer_item', async () => {
    const request: PhxStashTransferRequest = {
      itemId: 'item-1',
      fromParentId: 'STASH',
      toParentId: 'RIG',
      destination: { slotId: '2', x: 1, y: 0, rot: true }
    }
    await expect(phxStash.transferItem('profile-a', request)).resolves.toEqual({
      backupPath: 'C:/backup/profile.json'
    })
    expect(invokeMock).toHaveBeenCalledTimes(1)
    expect(invokeMock).toHaveBeenLastCalledWith('stash_transfer_item', {
      id: 'profile-a',
      request
    })
  })

  it('口袋与特殊槽只带 slotId，父级使用读档返回的口袋容器 id', async () => {
    const toSpecial: PhxStashTransferRequest = {
      itemId: 'item-2',
      fromParentId: 'POCKETS_CONT',
      toParentId: 'POCKETS_CONT',
      destination: { slotId: 'SpecialSlot2' }
    }
    await phxStash.transferItem('profile-b', toSpecial)
    expect(invokeMock).toHaveBeenLastCalledWith('stash_transfer_item', {
      id: 'profile-b',
      request: {
        itemId: 'item-2',
        fromParentId: 'POCKETS_CONT',
        toParentId: 'POCKETS_CONT',
        destination: { slotId: 'SpecialSlot2' }
      }
    })
    expect(invokeMock.mock.calls[0][1].request.destination).not.toHaveProperty('x')
    expect(invokeMock.mock.calls[0][1].request).not.toHaveProperty('ops')
  })
})
