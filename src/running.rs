use std::path::Path;
use windows_sys::Win32::{
    Foundation::{CloseHandle, INVALID_HANDLE_VALUE},
    System::{
        Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
            TH32CS_SNAPPROCESS,
        },
        Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW},
    },
};

pub fn describe(target: &Path) -> String {
    let target = target.to_string_lossy().to_lowercase();
    let parent = Path::new(&target).parent();
    let mut found = Vec::new();
    let mut inaccessible = 0;
    // Every handle returned by Win32 is closed before leaving its scope.
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snapshot == INVALID_HANDLE_VALUE {
            return "进程状态查询失败，请自行确认游戏和启动器是否已退出。".into();
        }
        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        let mut has_entry = Process32FirstW(snapshot, &mut entry) != 0;
        while has_entry {
            if entry.th32ProcessID != std::process::id() && entry.th32ProcessID != 0 {
                let process =
                    OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, entry.th32ProcessID);
                if !process.is_null() {
                    let mut buffer = vec![0u16; 32768];
                    let mut size = buffer.len() as u32;
                    if QueryFullProcessImageNameW(process, 0, buffer.as_mut_ptr(), &mut size) != 0 {
                        let path =
                            String::from_utf16_lossy(&buffer[..size as usize]).to_lowercase();
                        let path = Path::new(&path);
                        let name = path.file_name().unwrap_or_default().to_string_lossy();
                        let launcher = ["launch", "start", "menu", "vodka"]
                            .iter()
                            .any(|word| name.contains(word));
                        if path.starts_with(&target) || (path.parent() == parent && launcher) {
                            found.push(format!("{name}（PID {}）", entry.th32ProcessID));
                        }
                    } else {
                        inaccessible += 1;
                    }
                    CloseHandle(process);
                } else {
                    inaccessible += 1;
                }
            }
            has_entry = Process32NextW(snapshot, &mut entry) != 0;
        }
        CloseHandle(snapshot);
    }
    if found.is_empty() {
        if inaccessible > 0 {
            "未发现目标目录中的运行进程，部分进程受权限限制无法查询。".into()
        } else {
            "未发现目标目录中的运行进程。".into()
        }
    } else {
        format!(
            "检测到运行中的程序 {}。游戏退出时可能回写配置，建议退出后继续，修改于下次启动生效。",
            found.join("、")
        )
    }
}
