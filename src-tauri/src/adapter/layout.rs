//! 服务器目录布局适配：4.1 起是 `SPT_Runtime`，4.0 及更早是 `SPT`。
//! 候选顺序与命中特征沿用基线，只做只读探测，不创建目录、不写配置。

use std::path::{Path, PathBuf};

/// 按代际优先的已知目录名；首项也是全部缺失时的回落位置。
pub(crate) const SPT_DIR_CANDIDATES: [&str; 2] = ["SPT_Runtime", "SPT"];

/// 单个候选目录的命中特征：可执行、存档目录、数据库目录。
fn layout_hits(dir: &Path) -> (bool, bool, bool) {
    (
        dir.join("SPT.Server.exe").exists(),
        dir.join("user").join("profiles").exists(),
        dir.join("SPT_Data").join("database").exists(),
    )
}

/// 从用户选择的根解析真实服务器目录。
///
/// 候选含根自身（用户可能直接选到服务器目录）与 `SPT_Runtime` / `SPT` 子目录；
/// 取命中特征最多者，同分保留先命中者。全不命中时回落到 `root/SPT_Runtime`，
/// 让调用方把缺失项如实报给界面。
pub(crate) fn resolve_spt_dir(root: &str) -> PathBuf {
    let root_path = Path::new(root.trim_end_matches(['\\', '/']));
    let mut candidates: Vec<PathBuf> = Vec::with_capacity(3);
    candidates.push(root_path.to_path_buf());
    for name in SPT_DIR_CANDIDATES {
        candidates.push(root_path.join(name));
    }

    let mut best: Option<(PathBuf, u8)> = None;
    for dir in candidates {
        let (exe, profiles, db) = layout_hits(&dir);
        let score = u8::from(exe) + u8::from(profiles) + u8::from(db);
        if score > 0 && best.as_ref().map_or(true, |(_, s)| score > *s) {
            best = Some((dir, score));
        }
    }

    match best {
        Some((dir, _)) => dir,
        None => root_path.join(SPT_DIR_CANDIDATES[0]),
    }
}
