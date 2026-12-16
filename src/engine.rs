use crate::control::Control;
use anyhow::{Context, Result, bail, ensure};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    fs::{self, File, OpenOptions},
    io::{BufRead, BufReader, Read, Write},
    os::windows::{fs::OpenOptionsExt, process::CommandExt},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        Arc, Mutex,
        mpsc::{self, Sender},
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const REPO: &str = "https://api.github.com/repos/joeplenty/menyoo-dx12/releases/latest";
const OFFICIAL_SCRIPT: &[u8] = include_bytes!("../vendor/install.ps1");
const OFFICIAL_LICENSE: &[u8] = include_bytes!("../vendor/LICENSE-Menyoo.txt");
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub enum Event {
    Log(String),
    Progress(f32, String, String),
    Inspected(Inspection),
    Release(String),
    Preview(String, Sender<bool>),
    Writing,
    Finished(Result<String, String>),
}

#[derive(Clone)]
pub struct Reporter {
    sender: Sender<Event>,
    file: Arc<Mutex<File>>,
    control: Control,
    interactive: bool,
}

impl Reporter {
    pub fn new(sender: Sender<Event>) -> Result<Self> {
        let log_dir = app_data()?.join("logs");
        fs::create_dir_all(&log_dir)?;
        let path = log_dir.join(format!("installer-{}.log", timestamp()));
        let reporter = Self {
            sender,
            file: Arc::new(Mutex::new(File::create(&path)?)),
            control: Control::default(),
            interactive: false,
        };
        reporter.log(format!("日志文件：{}", path.display()));
        Ok(reporter)
    }

    pub fn interactive(sender: Sender<Event>, control: Control) -> Result<Self> {
        let mut reporter = Self::new(sender)?;
        reporter.control = control;
        reporter.interactive = true;
        Ok(reporter)
    }

    fn confirm(&self, description: String) -> Result<()> {
        self.control.check()?;
        self.log(&description);
        if self.interactive {
            let (sender, receiver) = mpsc::channel();
            self.sender.send(Event::Preview(description, sender))?;
            loop {
                self.control.check()?;
                match receiver.recv_timeout(Duration::from_millis(100)) {
                    Ok(true) => break,
                    Ok(false) | Err(mpsc::RecvTimeoutError::Disconnected) => bail!("操作已取消"),
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                }
            }
        }
        self.control.begin_writing()?;
        let _ = self.sender.send(Event::Writing);
        Ok(())
    }

    pub(crate) async fn network<T>(
        &self,
        future: impl std::future::Future<Output = Result<T>>,
    ) -> Result<T> {
        let mut future = std::pin::pin!(future);
        loop {
            self.control.check()?;
            if let Ok(result) = tokio::time::timeout(Duration::from_millis(100), &mut future).await
            {
                return result;
            }
        }
    }

    pub fn log(&self, message: impl AsRef<str>) {
        let message = message.as_ref();
        if let Ok(mut file) = self.file.lock() {
            let _ = writeln!(file, "{message}");
        }
        let _ = self.sender.send(Event::Log(message.to_owned()));
    }

    fn progress(&self, progress: f32, title: &str, detail: impl AsRef<str>) {
        self.log(format!("{title} · {}", detail.as_ref()));
        let _ = self.sender.send(Event::Progress(
            progress,
            title.to_owned(),
            detail.as_ref().to_owned(),
        ));
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Options {
    pub page: i32,
    pub target: String,
    pub zip: String,
    pub mode: i32,
    pub proxy: i32,
    pub mirror: bool,
    pub chaos: bool,
    pub chinese: bool,
    pub open_key: String,
    pub node: String,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            page: 0,
            target: String::new(),
            zip: String::new(),
            mode: 0,
            proxy: 0,
            mirror: true,
            chaos: false,
            chinese: true,
            open_key: String::new(),
            node: String::new(),
        }
    }
}

#[derive(Clone)]
pub struct Inspection {
    pub target: PathBuf,
    pub description: String,
    pub mode: Option<i32>,
    pub runtime_hint: String,
    pub runtime_recognized: bool,
    pub open_key: String,
}

#[derive(Deserialize)]
pub struct Release {
    pub tag_name: String,
    pub assets: Vec<Asset>,
}

#[derive(Deserialize)]
pub struct Asset {
    name: String,
    size: u64,
    browser_download_url: String,
    digest: Option<String>,
}

#[cfg(not(test))]
pub fn app_data() -> Result<PathBuf> {
    let base = std::env::var_os("LOCALAPPDATA").context("无法定位本机应用数据目录")?;
    Ok(PathBuf::from(base).join("MenyooDX12CnInstaller"))
}

#[cfg(test)]
pub fn app_data() -> Result<PathBuf> {
    thread_local! {
        static TEST_ROOT: tempfile::TempDir = tempfile::tempdir().expect("无法创建测试临时目录");
    }
    TEST_ROOT.with(|root| Ok(root.path().join("app-data")))
}

fn timestamp() -> String {
    let time = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    format!("{}-{}", time.as_nanos(), std::process::id())
}

fn client(timeout: Duration) -> Result<Client> {
    Ok(Client::builder()
        .user_agent(concat!(
            "Menyoo-DX12-Chinese-Installer/",
            env!("CARGO_PKG_VERSION")
        ))
        .connect_timeout(Duration::from_secs(15))
        .read_timeout(Duration::from_secs(20))
        .timeout(timeout)
        .build()?)
}

#[cfg(test)]
pub fn source_url(url: &str, mirror: bool) -> String {
    const MIRROR: &str = "https://gh-proxy.com/";
    if mirror {
        format!("{MIRROR}{url}")
    } else {
        url.to_owned()
    }
}

pub fn latest_release(mirror: bool, node: &str, report: &Reporter) -> Result<Release> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    runtime.block_on(latest_release_async(mirror, node, report))
}

async fn latest_release_async(mirror: bool, node: &str, report: &Reporter) -> Result<Release> {
    let client = client(Duration::from_secs(45))?;
    let urls = crate::proxy::ordered_urls(REPO, mirror, node);
    for url in urls.into_iter().take(12) {
        report.log(format!("检查官方版本：{url}"));
        let result = report
            .network(async {
                Ok(client
                    .get(&url)
                    .send()
                    .await?
                    .error_for_status()?
                    .json::<Release>()
                    .await?)
            })
            .await;
        report.control.check()?;
        match result {
            Ok(release) => {
                ensure!(!release.tag_name.is_empty(), "版本信息为空");
                return Ok(release);
            }
            Err(error) => report.log(format!("版本源连接失败，尝试下一加速节点：{error}")),
        }
    }
    bail!("无法获取官方版本。可切换下载源后重试，或选择本地官方 ZIP。")
}

fn official_asset(release: &Release) -> Result<&Asset> {
    release
        .assets
        .iter()
        .find(|asset| {
            asset.name.starts_with("Menyoo-DX12-") && asset.name.ends_with("-Windows-x64.zip")
        })
        .context("此版本未提供 Menyoo DX12 Windows x64 完整安装包")
}

fn digest_file(path: &Path) -> Result<String> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 128 * 1024];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(format!("{:x}", hasher.finalize()))
}

fn verify_asset(path: &Path, asset: &Asset) -> Result<()> {
    ensure!(
        fs::metadata(path)?.len() == asset.size,
        "下载文件大小与官方信息不一致"
    );
    if let Some(expected) = asset
        .digest
        .as_deref()
        .and_then(|d| d.strip_prefix("sha256:"))
    {
        ensure!(
            digest_file(path)?.eq_ignore_ascii_case(expected),
            "SHA-256 校验失败，请重新下载"
        );
    }
    Ok(())
}

fn download_release(
    release: &Release,
    mirror: bool,
    node: &str,
    report: &Reporter,
) -> Result<PathBuf> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    runtime.block_on(download_release_async(release, mirror, node, report))
}

async fn download_release_async(
    release: &Release,
    mirror: bool,
    node: &str,
    report: &Reporter,
) -> Result<PathBuf> {
    let asset = official_asset(release)?;
    ensure!(
        asset
            .browser_download_url
            .starts_with("https://github.com/joeplenty/menyoo-dx12/releases/download/"),
        "官方资产地址异常"
    );
    ensure!(
        Path::new(&asset.name)
            .file_name()
            .is_some_and(|n| n == asset.name.as_str()),
        "安装包文件名异常"
    );
    let cache = app_data()?.join("cache");
    fs::create_dir_all(&cache)?;
    let destination = cache.join(&asset.name);
    if destination.is_file() && verify_asset(&destination, asset).is_ok() {
        report.progress(0.48, "使用已校验的缓存", &asset.name);
        return Ok(destination);
    }
    let client = client(Duration::from_secs(900))?;
    let urls = crate::proxy::ordered_urls(&asset.browser_download_url, mirror, node);
    let mut last_error = None;
    for (attempt, url) in urls.into_iter().take(8).enumerate() {
        report.control.check()?;
        report.log(format!("下载尝试 {}，地址 {url}", attempt + 1));
        let mut partial = tempfile::NamedTempFile::new_in(&cache)?;
        let result = report
            .network(async {
                let mut response = client.get(&url).send().await?.error_for_status()?;
                let mut received = 0u64;
                let started = Instant::now();
                let mut last_update = Instant::now();
                while let Some(chunk) = response.chunk().await? {
                    report.control.check()?;
                    partial.write_all(&chunk)?;
                    received += chunk.len() as u64;
                    ensure!(received <= asset.size, "下载内容超出官方文件大小");
                    if last_update.elapsed() >= Duration::from_millis(350) {
                        let fraction = received as f32 / asset.size.max(1) as f32;
                        let speed = received as f64 / started.elapsed().as_secs_f64().max(0.001);
                        let remaining = asset.size.saturating_sub(received);
                        report.progress(
                            0.08 + fraction * 0.38,
                            "正在下载官方安装包",
                            format!(
                                "{:.1} / {:.1} MB · {:.2} MB/s · 剩余 {:.1} MB · 约 {:.0} 秒",
                                received as f64 / 1_048_576.0,
                                asset.size as f64 / 1_048_576.0,
                                speed / 1_048_576.0,
                                remaining as f64 / 1_048_576.0,
                                remaining as f64 / speed.max(1.0)
                            ),
                        );
                        last_update = Instant::now();
                    }
                }
                partial.flush()?;
                verify_asset(partial.path(), asset)?;
                Ok(())
            })
            .await;
        report.control.check()?;
        match result {
            Ok(()) => {
                partial.persist(&destination).map_err(|e| e.error)?;
                report.progress(
                    0.48,
                    "下载校验完成",
                    if asset.digest.is_some() {
                        "已核对官方文件大小与摘要"
                    } else {
                        "已核对官方文件大小"
                    },
                );
                return Ok(destination);
            }
            Err(error) => {
                report.log(format!("本次下载失败，将切换下载源重试：{error:#}"));
                if error.downcast_ref::<std::io::Error>().is_some() {
                    return Err(error.context("保存下载缓存失败"));
                }
                last_error = Some(error);
                if attempt < 7 {
                    report
                        .network(async {
                            tokio::time::sleep(Duration::from_secs(2)).await;
                            Ok(())
                        })
                        .await?;
                }
            }
        }
    }
    Err(last_error.unwrap_or_else(|| anyhow::anyhow!("下载未完成")))
        .context("下载失败。请检查网络，或手动下载官方 ZIP 后导入。")
}

fn extract_package(zip_path: &Path, stage: &Path, report: &Reporter) -> Result<PathBuf> {
    let mut archive = zip::ZipArchive::new(File::open(zip_path).context("无法打开本地 ZIP")?)
        .context("安装包无效，请选择官方 Windows x64 Release ZIP")?;
    ensure!(archive.len() < 100_000, "ZIP 文件数量异常");
    let mut total_size = 0u64;
    let mut seen = BTreeSet::new();
    for index in 0..archive.len() {
        report.control.check()?;
        let mut entry = archive.by_index(index)?;
        let path = entry.enclosed_name().context("ZIP 包含越界路径")?;
        ensure!(
            path.components().all(|part| match part {
                std::path::Component::Normal(name) => {
                    let name = name.to_string_lossy();
                    !name.contains(':') && !name.ends_with(['.', ' '])
                }
                _ => false,
            }),
            "ZIP 文件路径异常"
        );
        ensure!(
            entry
                .unix_mode()
                .is_none_or(|mode| mode & 0o170000 != 0o120000),
            "ZIP 包含符号链接"
        );
        ensure!(
            seen.insert(path.to_string_lossy().to_lowercase()),
            "ZIP 包含重复文件路径"
        );
        total_size = total_size
            .checked_add(entry.size())
            .context("ZIP 解压大小溢出")?;
        ensure!(
            total_size <= 2 * 1024 * 1024 * 1024,
            "ZIP 解压大小超出 2 GB"
        );
        let destination = stage.join(path);
        if entry.is_dir() {
            fs::create_dir_all(&destination)?;
        } else {
            fs::create_dir_all(destination.parent().context("ZIP 目录无效")?)?;
            std::io::copy(&mut entry, &mut File::create(&destination)?)?;
        }
    }
    let root = if stage.join("dxgi.dll").is_file() {
        stage.to_owned()
    } else {
        let candidates: Vec<_> = fs::read_dir(stage)?
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .filter(|p| p.is_dir() && p.join("dxgi.dll").is_file())
            .collect();
        ensure!(
            candidates.len() == 1,
            "未找到预编译 dxgi.dll，请选择官方 Release ZIP"
        );
        candidates[0].clone()
    };
    let dll = fs::read(root.join("dxgi.dll"))?;
    let pe = goblin::pe::PE::parse(&dll).context("安装包内 dxgi.dll 不是有效的 Windows DLL")?;
    ensure!(pe.is_64 && pe.is_lib, "请选择 Windows x64 安装包");
    ensure!(
        root.join("menyooStuff/languages/en-US.json").is_file(),
        "安装包缺少基础语言文件"
    );
    fs::create_dir_all(root.join("scripts"))?;
    fs::write(root.join("scripts/install.ps1"), OFFICIAL_SCRIPT)?;
    report.progress(0.62, "安装包准备完成", "使用内置官方安装脚本 v4.3.0");
    Ok(root)
}

fn normalize_directory(path: &str) -> Result<PathBuf> {
    let path = PathBuf::from(path.trim().trim_matches('"'));
    ensure!(path.is_dir(), "目录不存在，请选择运行程序所在目录");
    let canonical = fs::canonicalize(path)?;
    let text = canonical.to_string_lossy();
    if let Some(unc) = text.strip_prefix(r"\\?\UNC\") {
        Ok(PathBuf::from(format!(r"\\{unc}")))
    } else if let Some(local) = text.strip_prefix(r"\\?\") {
        Ok(PathBuf::from(local))
    } else {
        Ok(canonical)
    }
}

fn has_executable(path: &Path) -> bool {
    fs::read_dir(path)
        .into_iter()
        .flatten()
        .filter_map(|e| e.ok())
        .any(|entry| {
            entry
                .path()
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("exe"))
                && entry.path().is_file()
        })
}

fn imports_dx12(path: &Path) -> bool {
    let Ok(data) = fs::read(path) else {
        return false;
    };
    let Ok(pe) = goblin::pe::PE::parse(&data) else {
        return false;
    };
    pe.is_64
        && pe.libraries.iter().any(|name| {
            name.eq_ignore_ascii_case("dxgi.dll") || name.eq_ignore_ascii_case("d3d12.dll")
        })
}

fn is_dx12_directory(path: &Path) -> bool {
    if (path.join("D3D12/D3D12Core.dll").is_file() || path.join("D3D12Core.dll").is_file())
        && has_executable(path)
    {
        return true;
    }
    fs::read_dir(path)
        .into_iter()
        .flatten()
        .filter_map(|e| e.ok())
        .filter(|e| {
            e.path()
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
        })
        .any(|e| imports_dx12(&e.path()))
}

fn installed_mode(path: &Path) -> Option<i32> {
    match fs::read_to_string(path.join("menyooStuff/install_mode.txt"))
        .ok()?
        .trim()
    {
        "trainer" => Some(0),
        "online" => Some(1),
        "both" => Some(2),
        _ => None,
    }
}

fn is_menyoo(path: &Path) -> Result<bool> {
    if !path.is_file() {
        return Ok(false);
    }
    if fs::metadata(path)?.len() > 32 * 1024 * 1024 {
        return Ok(false);
    }
    let data = fs::read(path)
        .with_context(|| format!("无法读取 DLL，请先退出游戏：{}", path.display()))?;
    for marker in [
        "MenyooDX12ProxyMarker",
        "menyoo_proxy.log",
        "menyoo_dx12_proxy",
    ] {
        if data
            .windows(marker.len())
            .any(|window| window == marker.as_bytes())
        {
            return Ok(true);
        }
    }
    let marker: Vec<_> = "Menyoo DX12"
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    Ok(data.windows(marker.len()).any(|window| window == marker))
}

fn existing_proxy(path: &Path) -> Result<Option<&'static str>> {
    for (relative, key) in [
        ("version.dll", "version"),
        ("mods/MenyooDX12.dll", "mods"),
        ("mods/menyoo.dll", "mods"),
        ("dxgi.dll", "dxgi"),
    ] {
        if is_menyoo(&path.join(relative))? {
            return Ok(Some(key));
        }
    }
    if let Ok(value) = fs::read_to_string(path.join("menyooStuff/install_proxy.txt")) {
        let relative = value.trim().replace('\\', "/");
        if !path.join(&relative).exists() {
            return Ok(match relative.to_ascii_lowercase().as_str() {
                "dxgi.dll" => Some("dxgi"),
                "version.dll" => Some("version"),
                "mods/menyoodx12.dll" | "mods/menyoo.dll" => Some("mods"),
                _ => None,
            });
        }
    }
    Ok(None)
}

pub fn inspect(path: &str) -> Result<Inspection> {
    let original = normalize_directory(path)?;
    let mut target = original.clone();
    if !is_dx12_directory(&target) && existing_proxy(&target)?.is_none() {
        let mut candidates = Vec::new();
        for sub in [
            "bin",
            "bins",
            "bin/x64",
            "bins/x64",
            "Binaries/Win64",
            "engine",
        ] {
            let path = original.join(sub);
            if path.is_dir() && is_dx12_directory(&path) {
                candidates.push(path);
            }
        }
        let bins = original.join("bins");
        if bins.is_dir() {
            for entry in fs::read_dir(bins)?.take(30).flatten() {
                if entry.path().is_dir() && is_dx12_directory(&entry.path()) {
                    candidates.push(entry.path());
                }
            }
        }
        candidates.sort();
        candidates.dedup();
        if candidates.len() == 1 {
            target = candidates.remove(0);
        } else if candidates.len() > 1 {
            bail!(
                "检测到多个 DX12 运行目录，请通过“选择 EXE”指定：\n{}",
                candidates
                    .iter()
                    .map(|p| p.display().to_string())
                    .collect::<Vec<_>>()
                    .join("\n")
            );
        }
    }
    let mode = installed_mode(&target);
    let version = fs::read_to_string(target.join("menyooStuff/version.txt")).unwrap_or_default();
    let description = if !version.trim().is_empty() {
        format!(
            "已安装 {} · {}",
            version.trim(),
            mode.map(mode_label).unwrap_or("模式未知")
        )
    } else if is_dx12_directory(&target) {
        "已检测到 Windows x64 DX12 运行程序。".to_owned()
    } else if has_executable(&target) {
        "目录内存在 EXE，未检测到静态 DX12 导入，请确认这是实际运行程序目录。".to_owned()
    } else {
        "此目录未找到 EXE，请选择实际运行程序所在目录。".to_owned()
    };
    let conflict = if target.join("dxgi.dll").is_file() && !is_menyoo(&target.join("dxgi.dll"))? {
        " 检测到其他 dxgi.dll，将按官方逻辑处理共存与备份。"
    } else {
        ""
    };
    let stuff = target.join("menyooStuff");
    let language =
        crate::language::current_language(&stuff).unwrap_or_else(|_| "配置缺失或无法读取".into());
    let pack = match fs::read(stuff.join("languages/zh-CN.json")) {
        Ok(bytes) => match serde_json::from_slice::<serde_json::Value>(&bytes) {
            Ok(value)
                if value["code"] == "zh-CN"
                    && value["strings"]
                        .as_object()
                        .is_some_and(|map| !map.is_empty()) =>
            {
                "完整"
            }
            _ => "无效，需修复",
        },
        Err(_) => "缺失或无法读取",
    };
    let proxy = existing_proxy(&target)?.unwrap_or("未检测到");
    let running = crate::running::describe(&target);
    let open_key = crate::language::current_open_key(&stuff)
        .unwrap_or_else(|_| "默认 F7（安装后可修改）".into());
    let runtime = if is_dx12_directory(&target) {
        [("Vodka", "vodka.exe"), ("LARP", "larp.exe")]
            .into_iter()
            .find(|(_, executable)| target.join(executable).is_file())
    } else {
        None
    };
    let runtime_hint = match runtime {
        Some((name, executable)) => {
            let mut hint = format!(
                "目录正确 · {name}（{executable}）\nMenyoo 数据目录 {}",
                stuff.display()
            );
            if target != original {
                hint.push_str(&format!(
                    "\n已从所选目录 {} 自动定位到运行程序目录。",
                    original.display()
                ));
            }
            hint
        }
        None => format!("Menyoo 数据目录 {}", stuff.display()),
    };
    Ok(Inspection {
        target,
        description: format!(
            "{description}{conflict}\n加载方式 {proxy} · 菜单语言 {language} · 中文包 {pack} · 打开键 {open_key}\n{running}"
        ),
        mode,
        runtime_hint,
        runtime_recognized: runtime.is_some(),
        open_key,
    })
}

fn mode_key(index: i32) -> &'static str {
    match index {
        0 => "trainer",
        1 => "online",
        _ => "both",
    }
}

fn mode_label(index: i32) -> &'static str {
    match index {
        0 => "单机修改器",
        1 => "在线合作",
        _ => "完整安装",
    }
}

fn mode_dll(root: &Path, mode: i32) -> Option<PathBuf> {
    let bundled = root.join(format!("bins/{}/dxgi.dll", mode_key(mode)));
    if bundled.is_file() {
        Some(bundled)
    } else {
        let fallback = root.join("dxgi.dll");
        fallback.is_file().then_some(fallback)
    }
}

fn choose_proxy(path: &Path, index: i32) -> Result<&'static str> {
    let selected = match index {
        1 => "dxgi",
        2 => "version",
        3 => "mods",
        _ => {
            if let Some(existing) = existing_proxy(path)? {
                existing
            } else if path.join("dxgi.dll").exists() {
                if path.join("version.dll").exists() {
                    "dxgi"
                } else {
                    "version"
                }
            } else {
                "dxgi"
            }
        }
    };
    if selected == "version" {
        ensure!(
            !path.join("version.dll").exists() || is_menyoo(&path.join("version.dll"))?,
            "version.dll 已由其他模组使用，请选择其他加载方式"
        );
    }
    let mods_dll = path.join("mods/MenyooDX12.dll");
    if selected == "mods" {
        ensure!(
            !mods_dll.exists() || is_menyoo(&mods_dll)?,
            "mods\\MenyooDX12.dll 已被其他文件占用"
        );
    }
    let destination = path.join(match selected {
        "version" => "version.dll",
        "mods" => "mods/MenyooDX12.dll",
        _ => "dxgi.dll",
    });
    ensure!(
        !destination.exists() || destination.is_file(),
        "加载目标应为文件：{}",
        destination.display()
    );
    Ok(selected)
}

fn reject_reparse(path: &Path) -> Result<()> {
    use std::os::windows::fs::MetadataExt;
    if let Ok(metadata) = fs::symlink_metadata(path) {
        ensure!(
            metadata.file_attributes() & 0x400 == 0,
            "安装相关路径包含链接或目录联接，请选择实际目录：{}",
            path.display()
        );
    }
    Ok(())
}

fn collect_files(path: &Path, output: &mut BTreeSet<PathBuf>) -> Result<()> {
    reject_reparse(path)?;
    if path.is_file() {
        output.insert(path.to_owned());
    } else if path.is_dir() {
        for entry in fs::read_dir(path)? {
            collect_files(&entry?.path(), output)?;
        }
    }
    Ok(())
}

fn affected_files(target: &Path) -> Result<BTreeSet<PathBuf>> {
    let mut files = BTreeSet::new();
    for entry in fs::read_dir(target)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().to_lowercase();
        if name.contains(".dll")
            || name.ends_with(".ps1")
            || name.contains(".ps1.")
            || name.ends_with(".cmd")
            || name.ends_with(".bat")
        {
            reject_reparse(&entry.path())?;
            if entry.file_type()?.is_file() {
                files.insert(entry.path());
            }
        }
    }
    for relative in ["menyooStuff", "mods", "plugins", "ultrawide"] {
        let directory = target.join(relative);
        reject_reparse(&directory)?;
        if relative == "menyooStuff" {
            collect_files(&directory, &mut files)?;
        } else if directory.is_dir() {
            for entry in fs::read_dir(directory)? {
                let entry = entry?;
                let name = entry.file_name().to_string_lossy().to_lowercase();
                let relevant = match relative {
                    "mods" => {
                        name.ends_with(".dll")
                            || name.ends_with(".asi")
                            || name.contains(".dll.old")
                    }
                    _ => name.starts_with("dxgi.dll"),
                };
                if relevant {
                    reject_reparse(&entry.path())?;
                    if entry.file_type()?.is_file() {
                        files.insert(entry.path());
                    }
                }
            }
        }
    }
    if let Some(parent) = target.parent() {
        for entry in fs::read_dir(parent)? {
            let entry = entry?;
            let name = entry.file_name().to_string_lossy().to_lowercase();
            if name.ends_with(".ps1") || name.contains(".ps1.") {
                reject_reparse(&entry.path())?;
                if entry.file_type()?.is_file() {
                    files.insert(entry.path());
                }
            }
        }
    }
    #[cfg(not(test))]
    let upstream_data =
        PathBuf::from(std::env::var_os("LOCALAPPDATA").context("无法定位安装记录")?);
    #[cfg(test)]
    let upstream_data = app_data()?;
    let registry = upstream_data.join("MenyooDX12/installed_dirs.txt");
    if registry.is_file() {
        reject_reparse(&registry)?;
        files.insert(registry);
    }
    Ok(files)
}

struct Snapshot {
    directory: Option<tempfile::TempDir>,
    originals: Vec<PathBuf>,
    had_stuff: bool,
}

impl Snapshot {
    fn capture(target: &Path, report: &Reporter) -> Result<Self> {
        let backup_dir = app_data()?.join("backups");
        fs::create_dir_all(&backup_dir)?;
        let directory = tempfile::Builder::new()
            .prefix("recovery-")
            .tempdir_in(backup_dir)?;
        let originals: Vec<_> = affected_files(target)?.into_iter().collect();
        for (index, original) in originals.iter().enumerate() {
            fs::copy(original, directory.path().join(index.to_string()))
                .with_context(|| format!("备份失败：{}", original.display()))?;
        }
        fs::write(
            directory.path().join("files.json"),
            serde_json::to_vec_pretty(&originals)?,
        )?;
        report.log(format!(
            "操作前快照：{}（{} 个文件）",
            directory.path().display(),
            originals.len()
        ));
        Ok(Self {
            directory: Some(directory),
            originals,
            had_stuff: target.join("menyooStuff").exists(),
        })
    }

    fn preserve(mut self, report: &Reporter) -> Result<PathBuf> {
        let directory = self.directory.take().context("恢复快照不存在")?.keep();
        report.log(format!(
            "完整文件恢复副本已保留：{}，files.json 记录每个文件的原始位置。",
            directory.display()
        ));
        Ok(directory)
    }

    fn restore(mut self, target: &Path, report: &Reporter) -> Result<()> {
        let directory = self.directory.take().context("恢复快照不存在")?.keep();
        report.log(format!(
            "正在恢复文件，恢复副本保存在：{}",
            directory.display()
        ));
        let originals: BTreeSet<_> = self.originals.iter().cloned().collect();
        for created in affected_files(target)?.difference(&originals) {
            fs::remove_file(created)
                .with_context(|| format!("无法移除本次创建的文件：{}", created.display()))?;
        }
        for (index, original) in self.originals.iter().enumerate() {
            let backup = directory.join(index.to_string());
            if original.is_file() && digest_file(original)? == digest_file(&backup)? {
                continue;
            }
            fs::create_dir_all(original.parent().context("恢复路径无效")?)?;
            fs::copy(backup, original).with_context(|| {
                format!(
                    "恢复失败，请先退出游戏：{}。副本位于 {}",
                    original.display(),
                    directory.display()
                )
            })?;
        }
        if !self.had_stuff && target.join("menyooStuff").is_dir() {
            remove_empty_directories(&target.join("menyooStuff"))?;
        }
        report.log("已恢复操作前的安装相关文件，恢复副本已保留。 ");
        Ok(())
    }
}

fn remove_empty_directories(path: &Path) -> Result<()> {
    reject_reparse(path)?;
    for entry in fs::read_dir(path)? {
        let entry = entry?;
        if entry.file_type()?.is_dir() {
            remove_empty_directories(&entry.path())?;
        }
    }
    if fs::read_dir(path)?.next().is_none() {
        fs::remove_dir(path)?;
    }
    Ok(())
}

fn powershell() -> PathBuf {
    let system_root = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
    PathBuf::from(system_root).join("System32/WindowsPowerShell/v1.0/powershell.exe")
}

fn run_official(
    root: &Path,
    target: &Path,
    mode: i32,
    proxy: &str,
    options: &Options,
    report: &Reporter,
) -> Result<()> {
    let wrapper = root.join("run-chinese-installer.ps1");
    fs::write(
        &wrapper,
        r#"$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = New-Object System.Text.UTF8Encoding($false)
$OutputEncoding = [Console]::OutputEncoding
$arguments = @{ GameDir = $env:MENYOO_CN_TARGET; SkipBuild = $true }
if ($env:MENYOO_CN_ACTION -eq '2') {
    $arguments.Uninstall = $true
} else {
    $arguments.Mode = $env:MENYOO_CN_MODE
    $arguments.ProxyName = $env:MENYOO_CN_PROXY
    if ($env:MENYOO_CN_CHAOS -eq '1') { $arguments.WithChaosPack = $true }
}
& (Join-Path $PSScriptRoot 'scripts\install.ps1') @arguments
exit $LASTEXITCODE
"#,
    )?;
    let mut command = Command::new(powershell());
    #[cfg(test)]
    command.env("LOCALAPPDATA", app_data()?);
    let mut child = command
        .args([
            "-NoLogo",
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-File",
        ])
        .arg(&wrapper)
        .env("MENYOO_CN_TARGET", target)
        .env("MENYOO_CN_ACTION", options.page.to_string())
        .env("MENYOO_CN_MODE", mode_key(mode))
        .env("MENYOO_CN_PROXY", proxy)
        .env(
            "MENYOO_CN_CHAOS",
            if options.chaos && mode != 1 { "1" } else { "0" },
        )
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .context("无法启动 Windows PowerShell 安装引擎")?;
    let stderr = child.stderr.take().context("无法读取错误日志")?;
    let stderr_report = report.clone();
    let stderr_reader = std::thread::spawn(move || {
        let mut errors = String::new();
        for line in BufReader::new(stderr).lines() {
            match line {
                Ok(line) => {
                    stderr_report.log(&line);
                    if errors.len() < 16_000 {
                        errors.push_str(&line);
                        errors.push('\n');
                    }
                }
                Err(_) => break,
            }
        }
        errors
    });
    let stdout = child.stdout.take().context("无法读取安装日志")?;
    let mut recent_output = std::collections::VecDeque::new();
    for line in BufReader::new(stdout).lines() {
        match line {
            Ok(line) => {
                report.log(&line);
                recent_output.push_back(line);
                if recent_output.len() > 20 {
                    recent_output.pop_front();
                }
            }
            Err(error) => report.log(format!("日志读取错误：{error}")),
        }
    }
    let exit = child.wait()?;
    let errors = stderr_reader.join().unwrap_or_default();
    ensure!(
        exit.success(),
        "官方安装引擎执行失败（退出码 {:?}），请查看运行日志\n{}\n{}",
        exit.code(),
        errors,
        recent_output.into_iter().collect::<Vec<_>>().join("\n")
    );
    Ok(())
}

pub fn execute(mut options: Options, report: &Reporter) -> Result<String> {
    let data = app_data()?;
    fs::create_dir_all(&data)?;
    let _lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .share_mode(0)
        .open(data.join("operation.lock"))
        .context("另一个安装器正在执行操作，请等待其完成")?;
    report.progress(0.02, "正在检测安装目录", &options.target);
    let inspection = inspect(&options.target)?;
    let _ = report.sender.send(Event::Inspected(inspection.clone()));
    let target = &inspection.target;
    if let Some(system_root) = std::env::var_os("SystemRoot") {
        let system_root = normalize_directory(&system_root.to_string_lossy())?
            .to_string_lossy()
            .to_lowercase();
        let target_text = target.to_string_lossy().to_lowercase();
        ensure!(
            target_text != system_root && !target_text.starts_with(&format!("{system_root}\\")),
            "请选择游戏或运行程序目录，Windows 系统目录无法作为安装目标"
        );
    }
    report.log(format!("实际操作目录：{}", target.display()));
    report.log(&inspection.description);
    if options.page == 5 {
        ensure!(
            !options.open_key.is_empty(),
            "请选择 F4、F7 或 Insert 后再应用按键"
        );
        ensure!(
            crate::language::OPEN_KEYS.contains(&options.open_key.as_str()),
            "菜单打开按键选项无效"
        );
        report.confirm(format!("修改菜单打开按键\n\n配置文件 {}\n当前按键 {}\n新按键 {}\n\n将先保存 before-open-key 备份，再修改 [settings] open_key。\n\n{}\n退出游戏和启动器后修改，下次启动生效。", target.join("menyooStuff/menyooConfig.ini").display(), inspection.open_key, options.open_key, crate::running::describe(target)))?;
        configure_open_key(target, &options.open_key, report)?;
        if let Ok(inspection) = inspect(&target.to_string_lossy()) {
            let _ = report.sender.send(Event::Inspected(inspection));
        }
        report.progress(1.0, "菜单按键设置完成", "下次启动运行程序后生效");
        return Ok(format!(
            "菜单打开按键已设为 {}，下次启动运行程序后生效。",
            options.open_key
        ));
    }
    if options.page == 3 {
        report.confirm(format!("将菜单设为简体中文\n\n运行目录 {}\n配置文件 menyooStuff\\menyooConfig.ini\n将先保存 before-chinese 备份，再写入 [ui] language = zh-CN。\n\n{}\n\n游戏退出时可能回写配置，语言于下次启动生效。", target.display(), crate::running::describe(target)))?;
        report.progress(0.5, "正在设置简体中文", "检查语言包并备份菜单配置");
        configure_chinese(target, report)?;
        if let Ok(inspection) = inspect(&target.to_string_lossy()) {
            let _ = report.sender.send(Event::Inspected(inspection));
        }
        report.progress(1.0, "语言设置完成", "下次启动运行程序后生效");
        return Ok("菜单语言已设为简体中文，下次启动运行程序后生效。".to_owned());
    }
    if options.page == 4 {
        let source = PathBuf::from(&options.zip);
        let bytes = fs::read(&source).context("无法读取所选配置备份")?;
        crate::language::validate_backup(&bytes)?;
        let stuff = target.join("menyooStuff");
        reject_reparse(&stuff)?;
        reject_reparse(&stuff.join("menyooConfig.ini"))?;
        report.confirm(format!("恢复菜单配置备份\n\n备份来源 {}\n恢复到 {}\n\n将先保存当前配置为 before-restore 备份，再原样恢复所选配置。\n\n{}\n游戏退出时可能回写配置，请退出后恢复，下次启动生效。", source.display(), stuff.join("menyooConfig.ini").display(), crate::running::describe(target)))?;
        let backup = crate::language::restore_config(&stuff, &bytes)?;
        report.log(format!("恢复前配置备份 {}", backup.display()));
        if let Ok(inspection) = inspect(&target.to_string_lossy()) {
            let _ = report.sender.send(Event::Inspected(inspection));
        }
        report.progress(1.0, "配置恢复完成", "下次启动运行程序后生效");
        return Ok("所选菜单配置已恢复，恢复前的配置也已备份。".into());
    }
    let existing = existing_proxy(target)?;
    if options.page != 0 {
        ensure!(
            existing.is_some() || target.join("menyooStuff").is_dir(),
            "此目录未检测到 Menyoo 安装，请先选择已安装的运行目录"
        );
    } else {
        ensure!(
            has_executable(target),
            "此目录没有 EXE，请选择实际运行程序所在目录"
        );
    }
    let mode = if options.page == 1 || options.page == 2 {
        installed_mode(target).unwrap_or(2)
    } else {
        options.mode
    };
    if options.page == 1 {
        options.chaos = target
            .join("menyooStuff/plugins/menyoo_chaos_pack.dll")
            .is_file();
    }
    let proxy = if options.page == 1 {
        choose_proxy(target, 0)?
    } else if options.page == 2 {
        existing.unwrap_or("dxgi")
    } else {
        choose_proxy(target, options.proxy)?
    };
    let workspace = tempfile::Builder::new()
        .prefix("stage-")
        .tempdir_in(&data)?;
    let (root, version) = if options.page == 2 {
        fs::create_dir_all(workspace.path().join("scripts"))?;
        fs::write(
            workspace.path().join("scripts/install.ps1"),
            OFFICIAL_SCRIPT,
        )?;
        (
            workspace.path().to_owned(),
            fs::read_to_string(target.join("menyooStuff/version.txt"))
                .unwrap_or_default()
                .trim()
                .to_owned(),
        )
    } else {
        let (zip, version) = if options.zip.trim().is_empty() {
            report.progress(
                0.05,
                "正在获取官方版本",
                if options.mirror {
                    "使用 gh-proxy.com 加速"
                } else {
                    "使用 GitHub 官方直连"
                },
            );
            let release = latest_release(options.mirror, &options.node, report)?;
            let zip = download_release(&release, options.mirror, &options.node, report)?;
            (zip, release.tag_name)
        } else {
            report.progress(0.48, "正在读取本地安装包", "将校验 ZIP 结构和 x64 DLL");
            (
                PathBuf::from(options.zip.trim().trim_matches('"')),
                String::new(),
            )
        };
        let stage = workspace.path().join("package");
        let root = extract_package(&zip, &stage, report)?;
        let version = if version.is_empty() {
            fs::read_to_string(root.join("menyooStuff/version.txt"))
                .unwrap_or_default()
                .trim()
                .to_owned()
        } else {
            version
        };
        ensure!(
            mode_dll(&root, mode).is_some(),
            "安装包未包含有效 DLL，请下载当前完整 Windows x64 Release ZIP"
        );
        if options.chaos && mode != 1 {
            ensure!(
                root.join("addons/menyoo_chaos_pack.dll").is_file(),
                "此安装包缺少 Chaos 扩展文件"
            );
        }
        (root, version)
    };
    let backup_files = affected_files(target)?;
    let destination = match proxy {
        "version" => "version.dll",
        "mods" => "mods/MenyooDX12.dll",
        _ => "dxgi.dll",
    };
    let action = if options.page == 2 {
        "卸载"
    } else if options.page == 1 {
        "更新 / 修复"
    } else {
        "安装 / 切换模式"
    };
    let mut preview = format!(
        "确认{action}\n\n运行目录 {}\n版本 {}\n模式 {}\n加载文件 {}\n中文菜单 {}\n\n{}\n\n",
        target.display(),
        if version.is_empty() {
            "本机安装版本"
        } else {
            &version
        },
        mode_label(mode),
        target.join(destination).display(),
        if options.chinese && options.page != 2 {
            "设为 zh-CN，修改前备份配置"
        } else {
            "沿用当前设置"
        },
        crate::running::describe(target)
    );
    if options.page == 2 {
        preview.push_str("将由官方脚本备份用户数据，移除 Menyoo 组件并恢复共存 DLL。\n");
    } else {
        preview.push_str(&format!(
            "菜单打开按键 {}\n",
            if options.open_key.is_empty() {
                "保留当前配置，新安装使用官方默认 F7"
            } else {
                &options.open_key
            }
        ));
        preview.push_str(if options.chaos && mode != 1 {
            "Chaos 扩展 已选择\n"
        } else {
            "Chaos 扩展 本次未选择安装\n"
        });
        preview.push_str(&format!("将写入或替换 {destination}，刷新 menyooStuff 中的语言包、安装标记、版本、维护脚本及所选扩展。官方脚本按已安装内容判断语言包与附带数据的更新。\n现有菜单配置由官方脚本保留，勾选中文菜单时会修改语言项。\n"));
    }
    preview.push_str(&format!(
        "\n操作前将备份以下 {} 个现有文件，失败时用于恢复\n",
        backup_files.len()
    ));
    for file in &backup_files {
        preview.push_str(&format!("{}\n", file.display()));
    }
    preview.push_str("\n确认后开始备份与写入，请等待操作结束。完成后重新启动游戏。\n");
    report.confirm(preview)?;
    report.progress(0.68, "正在备份安装相关文件", "备份完成后开始写入");
    let snapshot = Snapshot::capture(target, report)?;
    report.progress(
        0.78,
        if options.page == 2 {
            "正在备份并卸载"
        } else {
            "正在安装组件"
        },
        format!("{} · 加载方式 {proxy}", mode_label(mode)),
    );
    let operation = (|| -> Result<()> {
        run_official(&root, target, mode, proxy, &options, report)?;
        report.progress(0.95, "正在检查操作结果", target.display().to_string());
        if options.page == 2 {
            ensure!(
                existing_proxy(target)?.is_none() && !target.join("menyooStuff").exists(),
                "卸载尚未完成，可能有文件被占用或用户数据备份失败"
            );
        } else {
            let dll = target.join(match proxy {
                "version" => "version.dll",
                "mods" => "mods/MenyooDX12.dll",
                _ => "dxgi.dll",
            });
            let source = mode_dll(&root, mode).context("安装包缺少可用于所选模式的 DLL")?;
            ensure!(
                digest_file(&dll)? == digest_file(&source)?,
                "安装后的 DLL 校验失败"
            );
            let legacy_alias = target.join("mods/menyoo.dll");
            if is_menyoo(&legacy_alias)? {
                fs::remove_file(&legacy_alias)?;
                report.log("已清理旧版 mods\\menyoo.dll，避免重复加载。");
            }
            ensure!(
                target.join("menyooStuff/languages/en-US.json").is_file(),
                "安装后缺少基础语言文件"
            );
            ensure!(installed_mode(target) == Some(mode), "安装模式写入失败");
            if !version.is_empty() {
                fs::write(target.join("menyooStuff/version.txt"), &version)?;
            }
            if options.chinese {
                configure_chinese(target, report)?;
            }
            if !options.open_key.is_empty() {
                configure_open_key(target, &options.open_key, report)?;
            }
        }
        Ok(())
    })();
    if let Err(error) = operation {
        report.log(format!("操作失败：{error:#}"));
        if let Err(recovery_error) = snapshot.restore(target, report) {
            bail!("{error:#}\n文件恢复未完成：{recovery_error:#}");
        }
        return Err(error.context("已尝试恢复操作前的安装相关文件"));
    }
    let message = if options.page == 2 {
        let recovery = snapshot.preserve(report)?;
        let has_backup = fs::read_dir(target)?.filter_map(|e| e.ok()).any(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .starts_with("Menyoo-Backup-")
        });
        let detail = if has_backup {
            "用户数据备份位于运行目录下的 Menyoo-Backup-* 文件夹。"
        } else {
            "没有需要备份的用户数据。"
        };
        format!(
            "卸载完成。{detail}\n{}\n完整文件恢复副本：{}",
            target.display(),
            recovery.display()
        )
    } else {
        format!(
            "{}完成 {}。重新启动后使用 {} 打开菜单。\n{}",
            if options.page == 1 {
                "更新 / 修复"
            } else {
                "安装"
            },
            version,
            crate::language::current_open_key(&target.join("menyooStuff"))
                .unwrap_or_else(|_| "配置中的菜单按键".into()),
            target.display()
        )
    };
    if let Ok(inspection) = inspect(&target.to_string_lossy()) {
        let _ = report.sender.send(Event::Inspected(inspection));
    }
    report.progress(1.0, "操作完成", "完整日志已保存到本机应用数据目录");
    Ok(message)
}

fn configure_chinese(target: &Path, report: &Reporter) -> Result<()> {
    let stuff = target.join("menyooStuff");
    reject_reparse(&stuff)?;
    reject_reparse(&stuff.join("menyooConfig.ini"))?;
    if let Some(backup) = crate::language::set_chinese(&stuff)? {
        report.log(format!("原菜单配置已备份：{}", backup.display()));
    }
    report.log("菜单语言已确认：[ui] language = zh-CN。");
    Ok(())
}

fn configure_open_key(target: &Path, key: &str, report: &Reporter) -> Result<()> {
    let stuff = target.join("menyooStuff");
    reject_reparse(&stuff)?;
    reject_reparse(&stuff.join("menyooConfig.ini"))?;
    if let Some(backup) = crate::language::set_open_key(&stuff, key)? {
        report.log(format!("原菜单配置已备份 {}", backup.display()));
    }
    report.log(format!("菜单打开按键已确认 [settings] open_key = {key}"));
    Ok(())
}

pub fn show_license() -> Result<()> {
    let directory = app_data()?.join("licenses");
    fs::create_dir_all(&directory)?;
    let path = directory.join("项目与许可.txt");
    let mut body = "Menyoo DX12 中文安装器\r\n\r\n界面：Rust + Slint\r\n安装器源码使用 GPL-3.0-only 许可。Slint 使用其 GPLv3 许可选项。\r\nhttps://www.gnu.org/licenses/gpl-3.0.html\r\n\r\n上游项目：https://github.com/joeplenty/menyoo-dx12\r\n上游安装脚本：scripts/install.ps1，内置版本 v4.3.0，MIT 许可。\r\n核心 DLL 由用户从官方发布下载或导入，适用上游的个人、非商业使用许可。\r\n\r\n上游完整许可\r\n\r\n".as_bytes().to_vec();
    body.extend_from_slice(OFFICIAL_LICENSE);
    fs::write(&path, body)?;
    Command::new("notepad.exe").arg(path).spawn()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mode_dll_uses_root_release_fallback_and_prefers_mode_specific_dll() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let root_dll = directory.path().join("dxgi.dll");
        fs::write(&root_dll, b"root release dll")?;
        assert_eq!(mode_dll(directory.path(), 2), Some(root_dll.clone()));

        let both_dll = directory.path().join("bins/both/dxgi.dll");
        fs::create_dir_all(both_dll.parent().context("missing parent")?)?;
        fs::write(&both_dll, b"mode-specific dll")?;
        assert_eq!(mode_dll(directory.path(), 2), Some(both_dll));
        Ok(())
    }

    #[test]
    fn open_key_action_works_without_package_or_language_pack() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let stuff = directory.path().join("menyooStuff");
        fs::create_dir(&stuff)?;
        let original = b"[settings]\nopen_key=118\n[ui]\nlanguage=zh-CN\n";
        fs::write(stuff.join("menyooConfig.ini"), original)?;
        let (sender, _) = mpsc::channel();
        let reporter = Reporter::new(sender)?;
        let options = Options {
            page: 5,
            target: directory.path().display().to_string(),
            zip: "missing.zip".into(),
            open_key: "F4".into(),
            ..Options::default()
        };
        let message = execute(options.clone(), &reporter)?;
        assert!(message.contains("F4"));
        assert_eq!(crate::language::current_open_key(&stuff)?, "F4");
        assert_eq!(crate::language::current_language(&stuff)?, "zh-CN");
        execute(options, &reporter)?;
        let backups: Vec<_> = fs::read_dir(&stuff)?
            .filter_map(|entry| entry.ok())
            .filter(|entry| {
                entry
                    .file_name()
                    .to_string_lossy()
                    .contains("before-open-key")
            })
            .collect();
        assert_eq!(backups.len(), 1);
        assert_eq!(fs::read(backups[0].path())?, original);
        Ok(())
    }

    #[test]
    fn identifies_vodka_and_resolves_larp_bin_with_stuff_hint() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let vodka = directory.path().join("Vodka 中文目录");
        let larp = directory.path().join("LARP 中文目录");
        let larp_bin = larp.join("bin");
        for (target, executable, name) in [
            (&vodka, "vodka.exe", "Vodka"),
            (&larp_bin, "larp.exe", "LARP"),
        ] {
            fs::create_dir_all(target.join("D3D12"))?;
            fs::write(target.join(executable), b"MZ test runner")?;
            fs::write(target.join("D3D12/D3D12Core.dll"), b"test DX12 marker")?;
            let inspection = inspect(&target.display().to_string())?;
            let expected = normalize_directory(&target.display().to_string())?;
            assert!(inspection.runtime_recognized);
            assert!(
                inspection
                    .runtime_hint
                    .contains(&format!("目录正确 · {name}"))
            );
            assert!(inspection.runtime_hint.contains(executable));
            assert!(
                inspection
                    .runtime_hint
                    .contains(&expected.join("menyooStuff").display().to_string())
            );
            assert_eq!(inspection.target, expected);
        }
        let inspection = inspect(&larp.display().to_string())?;
        let expected_bin = normalize_directory(&larp_bin.display().to_string())?;
        let expected_root = normalize_directory(&larp.display().to_string())?;
        assert_eq!(inspection.target, expected_bin);
        assert!(inspection.runtime_recognized);
        assert!(inspection.runtime_hint.contains("自动定位"));
        assert!(
            inspection
                .runtime_hint
                .contains(&expected_root.display().to_string())
        );
        assert!(!larp.join("menyooStuff").exists());
        Ok(())
    }

    #[test]
    fn runtime_confirmation_requires_runner_and_dx12_features() -> Result<()> {
        let directory = tempfile::tempdir()?;
        fs::write(directory.path().join("vodka-launcher.exe"), b"MZ launcher")?;
        fs::create_dir(directory.path().join("D3D12"))?;
        fs::write(
            directory.path().join("D3D12/D3D12Core.dll"),
            b"test DX12 marker",
        )?;
        assert!(!inspect(&directory.path().display().to_string())?.runtime_recognized);
        fs::remove_file(directory.path().join("D3D12/D3D12Core.dll"))?;
        fs::write(directory.path().join("vodka.exe"), b"MZ test runner")?;
        assert!(!inspect(&directory.path().display().to_string())?.runtime_recognized);
        Ok(())
    }

    #[test]
    fn stalled_network_future_can_be_cancelled() -> Result<()> {
        let (sender, _) = mpsc::channel();
        let control = Control::default();
        let report = Reporter::interactive(sender, control.clone())?;
        let cancelling = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(150));
            control.cancel();
        });
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        let start = Instant::now();
        let result = runtime.block_on(report.network(std::future::pending::<Result<()>>()));
        cancelling.join().unwrap();
        assert!(result.unwrap_err().to_string().contains("已取消"));
        assert!(start.elapsed() < Duration::from_secs(2));
        Ok(())
    }

    #[test]
    fn restore_preview_waits_for_confirmation_and_cancel_preserves_files() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let stuff = directory.path().join("menyooStuff");
        fs::create_dir(&stuff)?;
        let config = stuff.join("menyooConfig.ini");
        let original = b"[ui]\nlanguage=zh-CN\n";
        fs::write(&config, original)?;
        let backup = directory.path().join("selected.bak");
        fs::write(&backup, b"[ui]\nlanguage=en-US\n")?;
        for accept in [false, true] {
            let (sender, receiver) = mpsc::channel();
            let control = Control::default();
            let reporter = Reporter::interactive(sender, control)?;
            let options = Options {
                page: 4,
                target: directory.path().display().to_string(),
                zip: backup.display().to_string(),
                ..Options::default()
            };
            let worker = std::thread::spawn(move || execute(options, &reporter));
            loop {
                if let Event::Preview(text, confirmation) =
                    receiver.recv_timeout(Duration::from_secs(10))?
                {
                    assert!(text.contains("恢复菜单配置备份"));
                    assert_eq!(fs::read(&config)?, original);
                    assert_eq!(fs::read_dir(&stuff)?.count(), 1);
                    confirmation.send(accept)?;
                    break;
                }
            }
            let result = worker.join().unwrap();
            if accept {
                result?;
                assert_eq!(fs::read(&config)?, fs::read(&backup)?);
                assert_eq!(fs::read_dir(&stuff)?.count(), 2);
            } else {
                assert!(result.unwrap_err().to_string().contains("已取消"));
                assert_eq!(fs::read(&config)?, original);
            }
        }
        Ok(())
    }

    #[test]
    fn proxy_url_preserves_the_official_url() {
        assert_eq!(
            source_url("https://raw.githubusercontent.com/test/script.ps1", true),
            "https://gh-proxy.com/https://raw.githubusercontent.com/test/script.ps1"
        );
    }

    #[test]
    fn existing_version_proxy_is_preserved() -> Result<()> {
        let dir = tempfile::tempdir()?;
        fs::write(dir.path().join("version.dll"), b"MenyooDX12ProxyMarker")?;
        assert_eq!(choose_proxy(dir.path(), 0)?, "version");
        Ok(())
    }

    #[test]
    fn third_party_dxgi_selects_coexistence() -> Result<()> {
        let dir = tempfile::tempdir()?;
        fs::write(dir.path().join("dxgi.dll"), b"another mod")?;
        assert_eq!(choose_proxy(dir.path(), 0)?, "version");
        fs::write(dir.path().join("version.dll"), b"another proxy")?;
        assert_eq!(choose_proxy(dir.path(), 0)?, "dxgi");
        assert!(choose_proxy(dir.path(), 2).is_err());
        Ok(())
    }

    #[test]
    fn rejects_zip_path_traversal() -> Result<()> {
        use zip::write::SimpleFileOptions;
        let dir = tempfile::tempdir()?;
        let zip_path = dir.path().join("unsafe.zip");
        let mut writer = zip::ZipWriter::new(File::create(&zip_path)?);
        writer.start_file("../outside.dll", SimpleFileOptions::default())?;
        writer.write_all(b"test")?;
        writer.finish()?;
        let (sender, _) = std::sync::mpsc::channel();
        let reporter = Reporter::new(sender)?;
        assert!(extract_package(&zip_path, &dir.path().join("stage"), &reporter).is_err());
        assert!(!dir.path().join("outside.dll").exists());
        Ok(())
    }

    #[test]
    fn snapshot_restores_previous_files() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let target = directory.path().join("runner");
        fs::create_dir_all(target.join("menyooStuff/Vehicles"))?;
        fs::write(target.join("version.dll"), b"previous DLL")?;
        fs::write(
            target.join("menyooStuff/Vehicles/saved.xml"),
            b"saved vehicle",
        )?;
        let (sender, _) = std::sync::mpsc::channel();
        let reporter = Reporter::new(sender)?;
        let snapshot = Snapshot::capture(&target, &reporter)?;
        let backup = snapshot.directory.as_ref().unwrap().path().to_owned();
        fs::write(target.join("version.dll"), b"changed DLL")?;
        fs::write(target.join("dxgi.dll"), b"created DLL")?;
        fs::remove_file(target.join("menyooStuff/Vehicles/saved.xml"))?;
        snapshot.restore(&target, &reporter)?;
        assert_eq!(fs::read(target.join("version.dll"))?, b"previous DLL");
        assert_eq!(
            fs::read(target.join("menyooStuff/Vehicles/saved.xml"))?,
            b"saved vehicle"
        );
        assert!(!target.join("dxgi.dll").exists());
        for entry in fs::read_dir(&backup)? {
            fs::remove_file(entry?.path())?;
        }
        fs::remove_dir(backup)?;
        Ok(())
    }

    #[test]
    fn language_only_action_uses_existing_installation() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let target = directory.path();
        let stuff = target.join("menyooStuff");
        fs::create_dir_all(stuff.join("languages"))?;
        fs::write(
            stuff.join("languages/zh-CN.json"),
            br#"{"code":"zh-CN","strings":{"Settings":"test"}}"#,
        )?;
        fs::write(
            stuff.join("menyooConfig.ini"),
            b"[settings]\nopen_key=F4\n[ui]\nlanguage=en-US\n",
        )?;
        fs::write(target.join("dxgi.dll"), b"existing third party DLL")?;
        let (sender, _) = std::sync::mpsc::channel();
        let reporter = Reporter::new(sender)?;
        let options = Options {
            page: 3,
            target: target.display().to_string(),
            zip: "missing.zip".to_owned(),
            mode: 0,
            proxy: 0,
            mirror: true,
            chaos: false,
            chinese: true,
            open_key: String::new(),
            node: String::new(),
        };
        execute(options.clone(), &reporter)?;
        execute(options, &reporter)?;
        assert_eq!(
            fs::read(stuff.join("menyooConfig.ini"))?,
            b"[settings]\nopen_key=F4\n[ui]\nlanguage=zh-CN\n"
        );
        assert_eq!(
            fs::read(target.join("dxgi.dll"))?,
            b"existing third party DLL"
        );
        let backups = fs::read_dir(stuff)?
            .filter_map(|entry| entry.ok())
            .filter(|entry| {
                entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with("menyooConfig.ini.before-chinese-")
            })
            .count();
        assert_eq!(backups, 1);
        Ok(())
    }

    #[test]
    #[ignore = "需要 MENYOO_TEST_ZIP 指向官方 ZIP，仅操作临时测试目录"]
    fn official_install_update_uninstall() -> Result<()> {
        let zip = std::env::var("MENYOO_TEST_ZIP").context("请设置 MENYOO_TEST_ZIP")?;
        let base = tempfile::tempdir()?;
        let target = base.path().join("中文 路径 [测试]");
        fs::create_dir(&target)?;
        fs::write(target.join("runner.exe"), b"MZ test runner")?;
        fs::write(target.join("dxgi.dll"), b"third-party dxgi - preserve")?;
        let (sender, _) = std::sync::mpsc::channel();
        let reporter = Reporter::new(sender)?;
        let options = Options {
            page: 0,
            target: target.display().to_string(),
            zip,
            mode: 0,
            proxy: 0,
            mirror: true,
            chaos: false,
            chinese: false,
            open_key: String::new(),
            node: String::new(),
        };
        execute(options.clone(), &reporter)?;
        assert!(is_menyoo(&target.join("version.dll"))?);
        assert_eq!(
            fs::read(target.join("dxgi.dll"))?,
            b"third-party dxgi - preserve"
        );
        let saved = target.join("menyooStuff/Vehicles/自定义.xml");
        fs::write(&saved, b"saved vehicle")?;
        let config = target.join("menyooStuff/menyooConfig.ini");
        fs::write(&config, b"[settings]\r\nopen_key=F4\r\n")?;
        fs::create_dir_all(target.join("mods"))?;
        fs::copy(target.join("version.dll"), target.join("mods/menyoo.dll"))?;
        execute(
            Options {
                page: 1,
                mode: 2,
                ..options.clone()
            },
            &reporter,
        )?;
        assert_eq!(fs::read(&saved)?, b"saved vehicle");
        assert_eq!(fs::read(&config)?, b"[settings]\r\nopen_key=F4\r\n");
        assert_eq!(installed_mode(&target), Some(0));
        assert!(!target.join("mods/menyoo.dll").exists());
        execute(Options { page: 2, ..options }, &reporter)?;
        assert!(!target.join("version.dll").exists());
        assert_eq!(
            fs::read(target.join("dxgi.dll"))?,
            b"third-party dxgi - preserve"
        );
        assert!(!target.join("menyooStuff").exists());
        let backups: Vec<_> = fs::read_dir(&target)?
            .filter_map(|e| e.ok())
            .filter(|e| {
                e.file_name()
                    .to_string_lossy()
                    .starts_with("Menyoo-Backup-")
            })
            .collect();
        assert!(!backups.is_empty());
        assert_eq!(
            fs::read(backups[0].path().join("Vehicles/自定义.xml"))?,
            b"saved vehicle"
        );
        for (mode, proxy) in [(1, 1), (2, 3)] {
            let target = base.path().join(format!("模式-{mode}"));
            fs::create_dir(&target)?;
            fs::write(target.join("runner.exe"), b"MZ test runner")?;
            fs::write(target.join("dxgi.dll"), b"third-party dxgi - preserve")?;
            let options = Options {
                page: 0,
                target: target.display().to_string(),
                zip: std::env::var("MENYOO_TEST_ZIP")?,
                mode,
                proxy,
                mirror: true,
                chaos: mode == 2,
                chinese: true,
                open_key: "Insert".into(),
                node: String::new(),
            };
            execute(options.clone(), &reporter)?;
            assert_eq!(installed_mode(&target), Some(mode));
            assert_eq!(
                crate::language::current_open_key(&target.join("menyooStuff"))?,
                "Insert"
            );
            let message = execute(
                Options {
                    page: 1,
                    open_key: "F4".into(),
                    ..options.clone()
                },
                &reporter,
            )?;
            assert!(message.contains("F4"));
            assert_eq!(
                crate::language::current_open_key(&target.join("menyooStuff"))?,
                "F4"
            );
            assert!(
                fs::read_to_string(target.join("menyooStuff/menyooConfig.ini"))?
                    .contains("language = zh-CN")
            );
            if mode == 2 {
                assert!(
                    target
                        .join("menyooStuff/plugins/menyoo_chaos_pack.dll")
                        .is_file()
                );
                assert_eq!(
                    fs::read(target.join("dxgi.dll"))?,
                    b"third-party dxgi - preserve"
                );
            }
            execute(Options { page: 2, ..options }, &reporter)?;
            assert_eq!(
                fs::read(target.join("dxgi.dll"))?,
                b"third-party dxgi - preserve"
            );
        }
        Ok(())
    }
}
