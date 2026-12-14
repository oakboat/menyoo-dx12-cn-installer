pub fn explain(message: &str) -> (&'static str, &'static str) {
    let lower = message.to_lowercase();
    if lower.contains("已取消") {
        return ("操作已取消", "可调整选项后重新开始。");
    }
    if lower.contains("os error 112")
        || lower.contains("disk full")
        || lower.contains("磁盘空间不足")
    {
        return (
            "磁盘空间不足",
            "清理系统盘与目标盘空间后重试，安装需要下载缓存和备份空间。",
        );
    }
    if lower.contains("os error 32")
        || lower.contains("os error 33")
        || lower.contains("being used")
        || lower.contains("被占用")
        || lower.contains("其他程序修改")
    {
        return (
            "文件被占用或修改",
            "退出游戏和启动器后重试，并检查是否有另一个安装器正在运行。",
        );
    }
    if lower.contains("os error 5")
        || lower.contains("access is denied")
        || lower.contains("拒绝访问")
        || lower.contains("写入权限")
        || lower.contains("unauthorizedaccess")
    {
        return (
            "无法写入目标文件",
            "检查目录与文件的写入权限及安全软件拦截记录，受保护目录可使用管理员身份运行。",
        );
    }
    if lower.contains("wrong folder") {
        return (
            "运行目录不匹配",
            "通过选择 EXE 指定实际启动的运行程序，并使用检测按钮确认目录。",
        );
    }
    if lower.contains("sha-256")
        || lower.contains("校验失败")
        || lower.contains("zip")
        || lower.contains("安装包") && lower.contains("缺少")
    {
        return (
            "安装包校验未通过",
            "重新下载官方 Windows x64 完整 ZIP，或清空本地 ZIP 选项后在线重试。",
        );
    }
    if lower.contains("download")
        || lower.contains("下载失败")
        || lower.contains("timeout")
        || lower.contains("连接失败")
        || lower.contains("无法获取官方版本")
        || lower.contains("dns")
    {
        return (
            "网络连接失败",
            "切换 gh-proxy.com 加速或官方直连后重试，也可以导入本地官方 ZIP。",
        );
    }
    if lower.contains("语言包") {
        return (
            "中文语言包需要修复",
            "使用完整官方 ZIP 更新或修复后，再点击菜单设为中文。",
        );
    }
    if lower.contains("目录")
        || lower.contains("folder")
        || lower.contains("os error 2")
        || lower.contains("os error 3")
    {
        return (
            "请检查所选路径",
            "通过选择 EXE 指定实际运行程序，更新与卸载需选择已有 Menyoo 的目录。详情见日志。",
        );
    }
    (
        "操作未完成",
        "查看下方日志中的具体原因，处理后点击重试。可保存日志用于排查。",
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn common_failures_have_chinese_solutions() {
        for (message, expected) in [
            ("保存下载缓存失败 os error 112", "磁盘空间不足"),
            ("os error 32", "文件被占用或修改"),
            ("Access is denied", "无法写入目标文件"),
            ("SHA-256 校验失败", "安装包校验未通过"),
            ("无法获取官方版本", "网络连接失败"),
            ("WRONG FOLDER", "运行目录不匹配"),
            ("操作已取消", "操作已取消"),
        ] {
            let (title, solution) = explain(message);
            assert_eq!(title, expected);
            assert!(!solution.is_empty());
        }
    }
}
