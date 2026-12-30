//! 存档直写的运行期保护。
//!
//! SPT 服务器启动后把角色档保存在内存中，并会周期存盘。游戏关闭后服务端通常仍在运行；
//! 此时编辑器只改磁盘，不但不会改变服务端当前状态，磁盘改动还会被旧内存覆盖。
//! 需要独立写档的入口统一先核对服务端进程，未退出时拒绝写入并保持原档与备份池不变。

use std::process::Command;

/// 面向用户的拒绝原因。调用方在创建备份或修改任何内存状态之前检查。
pub const SPT_RUNNING_ERROR: &str =
    "检测到 SPT 服务器正在运行。请先退出游戏并关闭 SPT 服务器，再重新打开编辑器修改；本次未写入任何改动。";

/// 当前正在运行的 SPT 服务端可执行文件名；空表示未检测到。
pub fn running_spt_server() -> Result<Vec<String>, String> {
    let output = Command::new(tasklist_program())
        .args(["/FO", "CSV", "/NH"])
        .output()
        .map_err(|e| format!("无法确认 SPT 服务器是否已关闭：{e}"))?;
    if !output.status.success() {
        return Err("无法确认 SPT 服务器是否已关闭（系统进程查询失败）".into());
    }
    // 进程名是 ASCII；按 UTF-8 解析即可，非 UTF-8 行由解析器忽略。
    let text = String::from_utf8_lossy(&output.stdout);
    Ok(parse_tasklist_names(&text)
        .into_iter()
        .filter(|name| is_spt_server_executable(name))
        .collect())
}

fn tasklist_program() -> std::path::PathBuf {
    #[cfg(windows)]
    {
        let root = std::env::var_os("SystemRoot")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| std::path::PathBuf::from(r"C:\Windows"));
        let native = root.join("System32").join("tasklist.exe");
        if native.is_file() {
            return native;
        }
    }
    std::path::PathBuf::from("tasklist")
}

/// 只认官方 SPT 服务端进程，普通终端、启动器与名称碰巧含 spt 的其他程序不拦截。
fn is_spt_server_executable(name: &str) -> bool {
    let lower = name.trim().to_ascii_lowercase();
    lower == "spt.server.exe" || lower == "spt.server.debug.exe"
}

/// tasklist `/FO CSV /NH` 每行形如 `"名称","PID","会话名","会话#","内存 usage"`。
fn parse_tasklist_names(text: &str) -> Vec<String> {
    text.lines()
        .filter_map(|line| {
            let line = line.trim();
            let name = line.strip_prefix('"')?.split('"').next()?;
            (!name.is_empty()).then(|| name.to_string())
        })
        .collect()
}

/// 独立写档入口的共同闸门；返回 `Ok(())` 才允许继续读档之外的工作。
pub fn ensure_spt_stopped() -> Result<(), String> {
    let running = running_spt_server()
        .map_err(|e| format!("{e}；本次未写入任何改动，请确认服务器已关闭后重试。"))?;
    if running.is_empty() {
        Ok(())
    } else {
        Err(SPT_RUNNING_ERROR.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tasklist_parser_reads_quoted_names_and_ignores_noise() {
        let sample = "\"SPT.Server.exe\",\"4312\",\"Console\",\"1\",\"192,432 K\"\r\n\"Code.exe\",\"1204\",\"Console\",\"1\",\"250,000 K\"\r\nnot a csv row\r\n";
        let names = parse_tasklist_names(sample);
        assert_eq!(names, vec!["SPT.Server.exe", "Code.exe"]);
        assert!(is_spt_server_executable("SPT.Server.exe"));
        assert!(is_spt_server_executable("spt.server.exe"));
        assert!(is_spt_server_executable("SPT.Server.Debug.exe"));
        assert!(!is_spt_server_executable("SPT.Launcher.exe"));
        assert!(!is_spt_server_executable("Code.exe"));
        assert!(!is_spt_server_executable("not-spt.server.exe"));
    }
}
