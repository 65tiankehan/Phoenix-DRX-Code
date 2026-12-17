# 原生编辑规则 B 线只读取证

> **已封存｜2026-12-18｜只读证据，不是开发待办。** 以下静态、反编译与隔离观察可供后续原版整页适配查证；它们不自动成为实现授权、优先级或用户已可用的能力，也不再沿 B 线单独扩量。当前唯一口径：[交接-新对话必读](../guides/交接-新对话必读.md)、[重建设计：4.1.6 原版整页与 SPT 5 适配](重建-原版整页适配方案.md)。

> 日期：2026-12-18（北京时间，承接 12-17 夜间批次）。
> 性质：只读源码、模板和本地反编译产物；没有执行游戏内交易，也没有向真实档写入。
> 结论用途：约束下一批资格与分族实现，不等于已实现这些编辑能力。

## 一、客户端运行时尺寸：强证据

| 规则 | 证据 | 确定性与实现含义 |
| --- | --- | --- |
| 基础 `Item.CalculateCellSize()` 读取虚拟 `Width/Height`，`CompoundItem` 覆写并按运行时组成重算 | `src-tauri/target/research/client/dump-asm4/Dump0/DiffableCs/Assembly-CSharp/EFT/InventoryLogic/Item.cs`；同目录 `CompoundItem.cs` 的 `CalculateCellSize`、`CalculateExtraSize` | 强：静态汇编调用及覆写关系明确。武器、带挂件或可附加物资容器的复合物品不得以模板静态宽高作为最终网格真值。 |
| `CalculateExtraSize()` 合并基础宽高与额外四向尺寸；来源包括模板 `ExtraSize`、`MergesWithChildren` 和折叠部件，需纳入 ForceAdd 与子挂件影响 | `CompoundItem.cs`、`ItemTemplate.cs`、`FoldableComponent.cs` | 强：存在尺寸相加和子项影响；精确挂件几何与折叠公式仍待完全还原。不要以固定倍率或仅模板尺寸替代。 |
| 折叠状态参与尺寸计算；`FoldableComponent.SizeReduceRight`、`SetFolded` 沿子组件查找 | `FoldableComponent.cs`；`Item.cs` 的 `GetItemComponentsInChildren` 调用链 | 强：折叠状态与尺寸存在连接；数值公式为中/弱。折叠枪托、折叠枪械在公式闭环前保持保守。 |
| `Item.CalculateRotatedSize()` 先取动态尺寸，旋转值非 0 时交换宽高 | `Item.cs` 约 2106 行后，RVA `0x10C6530` | 强：应基于动态尺寸再交换轴。具体 `ItemRotation` 标签与多数值的映射仍待对照。 |
| `SearchableItem` 与 `UnknownItem` 各自覆写 `get_Width/get_Height` | 客户端 `Assembly-CSharp` | 同为物品也有不同尺寸来源；未知运行时信息的物品不进入通用批量。 |

静态模板清点（`src-tauri/target/research/b_line_template_census.json`）：828 个模板有非零额外尺寸，141 个 `ExtraSizeForceAdd=true`；枪类模板的该标志均为 false，但多处附加件仍贡献尺寸。清点脚本、日志与计数在同一 `src-tauri/target/research/` 目录。

## 二、Grid、旋转、放置与叠放

| 规则 | 证据 / 数量 | 确定性与实现含义 |
| --- | --- | --- |
| `Grid.AddInternal` 是放置链入口，使用旋转后尺寸并进入矩形占用检查 | `.../EFT/InventoryLogic/Grid.cs`，RVA `0x107AA10` | 强：资格至少包括动态尺寸、旋转、边界、格子冲突。 |
| 网格有 `LiesWithinGrid`、`HasFreeSpace`、`GetItemsInRect`、`IsInRect`、`IsConflicting` | `Grid.cs`；`LiesWithinGrid` RVA `0x107E600`，`HasFreeSpace` RVA `0x107D6E0` | 强：方法与调用存在；边界不等式、端点是否包含等为弱。纯几何函数仍需指令级核对与客户端隔离验证。 |
| `Grid.CheckCompatibility` 还有可见过滤器、父级递归、缺失必需部件检查 | `Grid.cs`、`ItemFilterExtension.CheckItem`、`ParentRecursiveCheck`、`MissingVitalParts` | 强：调用存在；完整过滤器语义为中/弱。几何合法不等于客户端接受；武器缺必需件、递归过滤和容器过滤器都可能拒收。 |
| `FindFreeSpace` 是独立算法，经过 `FindFreeSpaceInGrid`、`GetFreeLocation`、`PlaceItem` | `Grid.cs` | 弱至中：关系明确，是否总试两方向、排序键及紧凑策略未知。手工指定位置校验与自动搜位分开。 |
| 服务端合并流程显式改 `Upd.StackObjectsCount`，相加前对两边调用 `EnsureItemHasValidStackCount()` | `src-tauri/target/research/core-project/SPTarkov.Server.Core.Controllers/InventoryController.cs` 第 825–831 行 | 强：方法名不代表上限校验；其实际实现只补缺失/零计数，之后直接相加，没有按 `StackMaxSize` 截断。 |
| 客户端 `StackSlot.Add/Remove` 只负责整个 Item 节点入槽或离槽，不负责并叠或部分转移 | `dump-asm4/.../StackSlot.cs:172–225, 1655–1927, 1987–2299, 2302–2573` | 强：`GetMaxAddCount` 按槽余量和入参数量判定；`Add` 不接收超余量的整叠、不改数量、不查宽高；`Remove` 仅能移末尾项。详见下文第七节。 |

叠放模板数据：5902 个模板中，除一个外 `StackObjectsCount` 都为 1；`StackMaxSize=1` 有 5690 个；子弹与霰弹树 221 个模板的最大叠数为 1 到 100；229 个弹药盒有 `StackSlots`，盒容量与单发上限有大于、等于、小于三类。单发上限和盒容量是不同维度，不能据此推出任意叠数写盘可被接受。

## 三、装备 Slots、内衬、维修与加载补全

| 主题 | 证据 | 结论 |
| --- | --- | --- |
| 护甲外层与内衬 | 模板 census 的 `ARMOR_RAW`、`SLOTS`、`REPRESENTATIVES` | 强：护甲可有独立 `BuiltInInserts` 子件与引用槽；外层 `armorClass=0` / 无耐久不能代表没有护甲。补装备必须按槽模板处理。 |
| 插板槽 | 4881 个模板槽条目中 `isPlate=true` 1008 个；`locked=true` 709、缺失声明 3699、false 473；`required=true` 1335、`merge=true` 1031 | 强：原始计数。缺失的 `locked` 是未声明，不等同 true 或 false。先按模板与显式规则处理，不开放通用槽位补全。 |
| 自带内衬 | 907 个非空 `Slots.Plate` 引用 | 强：模板存在。运行时缺省填充规则未完整解码；不完整软内衬组合、加载补齐及历史档修复仍需验证。 |
| 维修字段 | `RepairCost/RepairSpeed` 在模板广泛存在，非护甲或不可维修物也常为零；`Repairable` 更多见数据库额外 UPD 数据 | 强：分布；弱：运行时可写/可修判据。不能因模板有 `RepairCost` 开放维修，也不能把外层零值当独立护甲真值。 |
| 加载 / 交易 / 迁移的补全器 | `SPTarkov.Server.Core.Helpers`、`SPTarkov.Server.Core.Services` | 中存在不同 fixer 调用；各字段默认值与触发条件未闭环。规则未明确前只读。 |

## 四、保存链、可逆性与尚未确认

- `SaveProfileAsync` 在已审计路径直接序列化当前档案对象；未发现每次保存前统一重算尺寸、重排网格、删除不合法物品的步骤。这里是已审计范围，不能宣称全工程绝无其他入口干预。
- `SortInventory` 是显式请求；迁移中检索到 `InvalidStackObjectsCountFix` 等有限项，迁移不能作为日常写盘兜底。
- 叠数、网格几何、过滤器是不同层的不变量，编辑器负责提交后校验与失败回滚；保存成功不表示服务端修复了非法布局。
- 未闭环：`ItemManipulator.TransferMaxStackCount` 的完整计数写入和回滚分支、调用者如何结算结果与发事件；网格端点与旋转；挂件递归、折叠公式；维修服务、耐久、软内衬的字段—默认值—接受范围；其余移动/拆分/合并入口是否有特有例外。

### 叠数有效性的精确定义（00:43 订正）

- `SPTarkov.Server.Core.Extensions/ItemExtensions.cs` 第 578–590 行的 `EnsureItemHasValidStackCount()`：只有 `Upd == null` 时新建并把计数设为 `1`；已有 `Upd` 时仅在计数没有值或等于 `0` 时改成 `1`。它不读取模板上限，也不把超限值截回上限。
- `InventoryController.MergeItem` 第 825–831 行在求和前调用上述补默认方法，然后 `destination.Upd.StackObjectsCount += source.Upd.StackObjectsCount`。`SplitItem` 第 868–870 行直接给新叠赋值 `request.Count` 并从来源相减，同样没有声明最大值校验或钳制。回调层的 `MergeItem`/`SplitItem` 入口只是转调控制器。
- 因而“SPT 服务端请求处理器会拒绝超限或自动修正非法布局”均无此路径证据；也不能据方法名推出“合法叠数已经核验”。模板声明上限、客户端 `StackSlot.GetMaxAddCount/Add/Remove` 的接受行为和服务端请求处理是三层规则，必须分别取证。服务端另有 `ItemHelper.SplitStack` 按 `StackMaxSize` 把超限叠分拆为多叠，但上述请求路径没有调用它，不能当作提交兜底。

## 五、分族决定与下一批最小问题

1. 普通占格物品可继续使用已核验的显式位置、有限轴变换、备份与可逆事务；真实模板尺寸与叠数上限不由界面显示反推。
2. 武器、带挂件复合物、可折叠物、未知运行时信息物品归入动态尺寸族，公式闭环前不进入通用移动或自动整理。
3. 插板、软内衬、弹药盒、StackSlot 各自按模板族处理；弹药单叠、盒容量和槽内允收列表分别建模。
4. `StackSlot.Add/Remove` 与 `GetMaxAddCount` 的首轮指令级还原已补入下文第七节；它证明底层入槽路径按槽容量整件接收，但整档载入遇到超限或非整数叠数的行为仍未闭环。普通固定矩形模板可用声明上限和客户端正常槽操作交叉约束；新增矩形类别的数量/合并/拆叠仍须补隔离客户端代表验收，不能把静态合格写成已接受。
5. 维修、内衬与自动排布均先补运行时证据，不写成生产承诺，不重复建设事务底座。

完整客户端汇编位于 `src-tauri/target/research/client/dump-asm4/Dump0/DiffableCs/Assembly-CSharp/`，服务端核心反编译位于 `src-tauri/target/research/core-project/`。它们仅作为只读取证产物。

## 六、现有写链的承接边界（只读勘察）

- **命令、IPC、卡片和九语按 `id/role/count` 参数化，资格由 Rust 决定。** 扩普通模板不应新增命令、卡片、账本或九语 key；真正新增交互或修改资格说明时才动相应文案。
- **固定矩形移动**：`src-tauri/src/native_move.rs` 的 v3 已覆盖无 `Grids/Slots`、无 ForceAdd/Foldable/额外四向尺寸、正宽高的普通顶层整叠件，没有物品名白名单。可复用其资格解析、占用/包络、整数 token 补丁与现有备份→原子替换→复验→单槽回滚链；不松动对未知件/子件的保守阻挡。
- **数量调整**：`src-tauri/src/native_stack.rs` 已改用共享 `native_fixed_stack::eligible_template`，只改已有顶层 `StackObjectsCount`，保留正整数 `1..=min(StackMaxSize, 1_000_000)`、无子件、仓库根、元数据保守门和原事务回滚，不再按名称前缀放行。
- **合并**：`src-tauri/src/native_merge.rs` 也改用同一普通固定矩形可叠模板门；真实核心 `overflow_transfer` 仍仅当来源大于目标余量时搬运余量，来源保留正数；同模板、同元数据，只改两个计数 token。复用现有独立事务/摘要/恢复锁，不借此开放异模板、清空源或删除语义。
- **拆叠**：`src-tauri/src/native_split.rs` 共用模板门后按来源的固定宽高调用 `first_free_rect`：先行后列扫描每个候选，整块在仓库格界内且全部格未占用才落新叠，不旋转且只新增一个同模板顶层叶件。继续核对全档新 ID 无碰撞、来源留正、有效上限、保守占用证明和原独立事务；`native_fixed_stack` 不代替实例、占用或写前绑定校验。
- **等占地互换**：`src-tauri/src/native_stash.rs` 仍是旧直立等占地互换，非拆叠/合并必需底座；本批不把它顺带扩成任意放置。
- **冻结的旧夹具与建议新矩阵**：`src-tauri/tests/fixtures/native_move_rect_matrix.json` 保留为回归基线；新矩阵按共享资格与操作特有规则分表，至少覆盖模板字段与缺省、真实固定矩形、四边/空洞/满格、确定性首格、容量边界、预览后模板/数量/位置变化和坏备份/盘面分叉。移动已有多形状覆盖不等于数量/合并/拆叠已有同等覆盖。
- **本机真实模板只读清点**：`src-tauri/target/research/b_stack_eligibility_census.py` 及输出 `b_stack_eligibility_census.json`：5902 模板中 `StackMaxSize>1` 恰 212 个，全部通过共享普通固定形状字段门：198 个 `patron_*` 弹药、5 个 `item_money_*`、9 个 `Item_barter_info_*`（`secretdoc/testing/user/finance/operating/personal/project/medicine` 为 1×2，`scheme` 为 2×2，均上限 999）。旧五前缀候选中原有203个，现共享门同时承认这9个信息文档模板；静态承认只决定核心资格候选，不代表每个模板或每种新操作已获游戏接受。隔离客户端 00:40 已加载并保存其中三件代表性矩形整叠的移动结果；数量调整、合并、拆叠的矩形化仍须以本地矩阵与客户端验收分别记录。
- **暂不外推**：弹药盒/`StackSlots`、旋转/折叠、维修耐久、软内衬、嵌套挂件和跨模板合并仍按上列未闭环问题隔离；共享门对非空 `StackSlots` 保守拒绝（真实 212 个可叠模板均未带该字段），服务端默认补全不是上限钳制。共享门与矩形扫描已有核心/纯状态验证，不表示 9 个信息文档的新增数量调整、合并、拆叠或任意空位自动排布已经实机通过，也不表示任意超上限、零、负数、小数可写。

## 七、StackSlot 与叠数上限的首轮指令级证据

以下为对现有 `src-tauri/target/research/client/dump-asm4/Dump0/DiffableCs/Assembly-CSharp/EFT/InventoryLogic/StackSlot.cs`、`Item.cs` 及 `ItemManipulator.cs` 的只读分析；未执行游戏、未改档。

- **数量与空叠**：`StackSlot.get_Count()` 遍历 `_items` 累加每个 `Item.StackObjectsCount`，不是子件个数；`Item.IsEmptyStack` 在计数 `<= 0` 时为真，零或负数是空/非法语义，不是无限。
- **整件入槽**：`Add(item, simulate)` 先取 `GetMaxAddCount`；过滤器不通过、已在同槽或槽余量不足以容纳整个入参都会返回错误，溢出不部分接收、不拆叠、不改数量。成功路径只把整个 Item 节点追加到槽并设置当前地址；真实写入还要求地址为空。模拟路径不做后两项检查与写入，所以模拟成功不等于真实入槽成功。该方法不查模板 `StackMaxSize`、宽高、子件或其它耐久/资源状态。
- **离槽**：`Remove(item, simulate)` 只能移除槽列表最后一项，成功时只移除节点并清地址，不调整叠数；非末尾或不在槽内走失败错误。空槽等畸形状态的底层实现存在越界/误报边界，不能据此写入坏状态。
- **高层并叠不是 Add**：`ItemManipulator.Merge` 调 `TransferMaxStackCount`，达到条件后才移除源节点；部分并叠由更高层先算数量再移动整节点。该传递方法的所有计数写入、失败回滚与结果结算尚未逐指令闭环，不能直接用底层 Add 推论生产并叠算法已经等价验证。
- **可落地的保守边界**：模板 `StackMaxSize == 1` 的护甲、枪、配件、医疗包、维修包及独立资源状态不通过 `StackObjectsCount` 表示耐久/份数/余额。模板上限与生成随机上下限分开；弹药盒父计数与 cartridge 子槽容量分开。对整档载入超上限、负数、分数时客户端究竟拒绝、整理还是删除仍未知，因此编辑器只生成规范正整数，不把这些异常值用作“游戏接受”的素材。
