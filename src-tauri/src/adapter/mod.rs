//! 版本适配层 —— 只翻译“版本之间的数据形状差异”，不改变产品行为。
//!
//! 基线编辑器面对多个 SPT 版本时，实际采用的是**宽容读 + 原形状写回**：
//! 同一个逻辑字段在不同版本可能叫 `cellsH`/`CellsH`、`id`/`Id`，
//! 或者从数组变成字典。这里把这些版本知识集中成纯函数；业务模块不再各写一套。
//!
//! 边界：
//! - 只放纯数据翻译与只读布局探测，不做备份、事务、权限、UI 或命令分发；
//! - 不按版本号新增写入门槛，不删减基线已经支持的读写能力；
//! - 同一字段多种合法形状同时兼容，写回形状仍由各业务模块按基线规则决定。

pub(crate) mod identity;
pub(crate) mod health_wire;
pub(crate) mod item_grid;
pub(crate) mod layout;
pub(crate) mod preset_wire;
pub(crate) mod quest_wire;
pub(crate) mod scav_wire;
pub(crate) mod skills_wire;
pub(crate) mod traders_wire;
