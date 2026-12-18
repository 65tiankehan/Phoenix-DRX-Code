# 函数级验收

逻辑验收默认走这里：在已启动的隔离编辑器页里导入真实的 `src/lib/ipc.ts`，
直接调用导出的前端函数，经 Tauri `invoke` 进入真实 Rust 命令；不点鼠标、不截图、不 mock 后端。

## 跑一个用例

```powershell
# 只读：列出隔离档的接口返回
npm run test:functions -- --port 9237 --out src-tauri/target/function-accept-smoke/readonly.json

# 可写：先确认目标是隔离副本，且插件用同一份档
npm run test:functions -- --port 9237 --profile <隔离档id> --spec tools/function-accept/character-prestige.mjs --out <结果.json> --allow-write
```

- 工具只连接已启动的编辑器，不负责启动、关闭进程或替换存档。
- `write: true` 的用例必须显式带 `--allow-write`；写前核对隔离档 SHA-256 和资源管理器路径，流程见交接必读的「调试链路」。不要对真实玩家档运行。
- `--out` 写出逐用例报告；控制台显示每例结论，失败时同时看报告的 `error.message`。
- 每个用例拿到同一个 `ctx` 的 `api / assert / profileId / state`；`state` 只在本轮页面内存中传递夹具事实。有依赖顺序的用例仍各自做前置断言，防止前面失败后误写；中途失败先用 `restore-backup.mjs` 把隔离档恢复到核对过的基线，再重跑。

## 用例形状

```js
export default {
  name: 'suite-name',
  write: true,
  cases: [{
    name: '可读结论',
    run: async ({ api, assert, profileId, state }) => {
      const id = profileId || await api.phxProfile.current()
      const before = await api.phxBackup.list(id)
      state.beforeIds = before.map((r) => r.id)
      return { count: before.length }
    }
  }]
}
```

`run` 会被 `toString()` 后注入页面，**只能使用 `ctx`，不能闭包引用模块里的辅助函数或 Node 变量**；小助手写在 `run` 内，或先用 `new Function` 把字面量封进函数体（参考 `restore-backup.mjs`）。需要服务端语义或纯函数时，可 `await import('/src/lib/xxx.ts')`。

## 现有用例

| 文件 | 类型 | 验什么 |
| --- | --- | --- |
| `smoke.mjs` | 只读 | 真实页的 IPC 连通与基本读返回 |
| `profile-state.mjs` | 只读 | 当前隔离档角色、转生元数据与选项数量 |
| `inspect-branches.mjs` | 只读 | 技能、健康、商人、任务、藏身处与备份清单清点 |
| `skills-branches.mjs` | 可写 | 全部拉满、统一设置 1000、手工值上下界；含可回档夹具 |
| `skills-edges.mjs` | 可写 | 技能零扰动保存（同值/空行/纯非法行不留快照）与越界夹取、未知行跳过、定点回档 |
| `health-branches.mjs` | 可写 | 分项调低、当前值超过上限时同步抬上限、全部恢复；Scav/其余项保持 |
| `health-edges.mjs` | 可写 | 当前值与上限独立：上限单独降到当前值以下仍保真写入，其他指标/Scav 不动，回档一致 |
| `health-model.mjs` | 可写 | 原版健康页实际规则模块：联动抬上限、独立下调、步进、九项回满、无效/同值输入不排保存；再由规则改状态调真实保存、备份、复读与回档 |
| `traders-branches.mjs` | 可写 | 全部拉满的解锁/门槛联动、声望反推等级与跳蚤评分下限 |
| `quests-branches.mjs` | 可写 | 缺失任务补齐、重复保存幂等、全部完成、单项失败与备份 |
| `hideout-branches.mjs` | 可写 | 已在 fixture 上覆盖藏身处批量写入、保存备份与恢复（运行前读文件核对前置） |
| `backup-branches.mjs` | 可写 | 列表排序/时间换算、保存轮换与 10 份保留上限、单份删除、回档消耗与写前另存 |
| `character-prestige.mjs` | 可写 | 非法档位/已到顶拒绝无写入、准备只写待执行标记、取消与幂等取消、备份、回档 |
| `presets-branches.mjs` | 可写 | 原版预设与检视：加入/重复加入、单项导出、混合导入部分失败与改名避重、全部导出冲突文件名、移除/清空与回档；从空预设隔离基线开始 |
| `character-branches.mjs` | 可写 | 原版角色概览与形象服装：昵称、等级/经验、服装解锁与外观还原、切 BEAR 后外观白名单一致性与回档 |
| `arsenal-branches.mjs` | 可写 | 原版套装军械库：12 套解析、未知套装拒绝、只入武器/整套入库的增量与备份、各自回档 |
| `examine-branches.mjs` | 可写 | 原版图鉴/检视目录、全部标为已检视、重复执行幂等不写盘、回档 |
| `scav-branches.mjs` | 可写 | 原版 Scav 装备槽/口袋目录、删除一件顶层装备、备份及回档；其他槽与 PMC 保持 |
| `stash-core-branches.mjs` | 可写 | 原版仓库常用写回：加卢布、加 1×1 物品、删非容器物品；失败多操作既不落半截也不新增/删除备份；每组校验后回档 |
| `stash-actions-branches.mjs` | 可写 | 原版仓库附加行、口袋放入/空位移动/占用格互换/取出/满额与非法格拒绝，以及一格非武器物品原地旋转；每组核对写前备份、复读、旁项保持与回档 |
| `stash-organize-branches.mjs` | 可写 | 原版仓库体检与一键整理：四种策略只预览不写盘；按品类实际整理核对写前备份、布局落位、非位置字段保持与回档；空盒零移动不留备份；真实归箱后整理有物品的容器，并分别回档到归箱后和最初基线 |
| `restore-backup.mjs` | 可写 | 从指定的隔离写前备份回档并核对库存基线 |

各可写用例的最终目标是把隔离档恢复到开始时基线并停止自己启动的进程；写后通过报告、原始备份与磁盘复读交叉核对，不把函数调用算成按钮/弹窗/导航等交互本身的验收。

写盘用例的断言应放在校验备份成功后的 `try/finally` 中，在 `finally` 中消费本次写前快照恢复；否则一次断言失败会让后续用例继承脏状态。备份文件会轮换，恢复后只核对档案语义回到基线，不要求备份 id 列表逐项等于开始前。

`save` 返回的 `backupPath` 是文件路径；`api.phxBackup.restore(profileId, backupId)` 的第二个参数是去掉目录与 `.json` 后缀的备份时间戳标识。可在保存前记录备份列表，保存后从路径末段取标识并用真实恢复函数，恢复调用本身应放在 `finally`。

## 哪些仍需真实交互样本

- 按钮/快捷键/开关的 `onclick` 接线，抽屉、确认框的显示与焦点管理；
- 文本输入、输入法、滑杆拖动、页面原生拖拽或指针放置；
- 系统文件选择/另存为窗口、托盘/独立小窗、跨页导航和仅渲染层处理的反馈；
- 设置页写入（`phxSettings.set/reset` 改的是真实用户级 `%APPDATA%\com.phoenix.drx\settings.json`，不随隔离档路径隔离；未把它纳入可写用例）、真实账号登录/云同步，以及游戏客户端内逐类加载。
