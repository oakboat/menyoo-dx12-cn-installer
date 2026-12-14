#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod engine;
mod language;

use engine::{Event, Options, Reporter};
use slint::ComponentHandle;
use std::{fs, os::windows::process::CommandExt, process::Command, sync::mpsc, time::Duration};

slint::include_modules!();

fn append_log(ui: &AppWindow, message: &str) {
    let mut log = ui.get_log_text().to_string();
    log.push_str(message);
    log.push('\n');
    if log.len() > 120_000 {
        let mut start = log.len() - 100_000;
        while !log.is_char_boundary(start) {
            start += 1;
        }
        log = log[start..].to_owned();
    }
    ui.set_log_text(log.into());
}

fn show_error(ui: &AppWindow, message: impl AsRef<str>) {
    ui.set_failed(true);
    ui.set_status("操作未完成".into());
    ui.set_detail("请查看日志，调整设置后重试。".into());
    append_log(ui, message.as_ref());
}

fn start_action(ui: &AppWindow, sender: mpsc::Sender<Event>, page: i32) {
    if ui.get_busy() {
        return;
    }
    let options = Options {
        page,
        target: ui.get_target_path().to_string(),
        zip: ui.get_zip_path().to_string(),
        mode: ui.get_mode_index(),
        proxy: ui.get_proxy_index(),
        mirror: ui.get_use_mirror(),
        chaos: ui.get_chaos_pack(),
        chinese: ui.get_chinese_menu(),
    };
    if options.target.trim().is_empty() {
        show_error(ui, "请先选择运行程序所在目录。");
        return;
    }
    if page == 2 {
        let confirmed = rfd::MessageDialog::new()
            .set_title("确认备份并卸载")
            .set_description(format!(
                "将在下列目录备份用户数据并卸载 Menyoo DX12：\n\n{}\n\n请先退出游戏和启动器。",
                options.target
            ))
            .set_buttons(rfd::MessageButtons::YesNo)
            .set_level(rfd::MessageLevel::Warning)
            .show();
        if confirmed != rfd::MessageDialogResult::Yes {
            return;
        }
    }
    ui.set_busy(true);
    ui.set_failed(false);
    ui.set_progress(0.0);
    ui.set_status("正在准备".into());
    ui.set_detail(
        if page == 3 {
            "正在检查菜单配置与中文语言包。"
        } else {
            "正在检查目录与安装包。"
        }
        .into(),
    );
    std::thread::spawn(move || {
        let result = (|| -> anyhow::Result<String> {
            let reporter = Reporter::new(sender.clone())?;
            engine::execute(options, &reporter)
        })();
        let _ = sender.send(Event::Finished(
            result.map_err(|error| format!("{error:#}")),
        ));
    });
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    slint::BackendSelector::new()
        .backend_name("winit".into())
        .renderer_name("software".into())
        .select()?;
    let ui = AppWindow::new()?;
    let (sender, receiver) = mpsc::channel::<Event>();

    let weak = ui.as_weak();
    ui.on_browse_folder(move || {
        if let Some(ui) = weak.upgrade() {
            if let Some(path) = rfd::FileDialog::new()
                .set_title("选择 DX12 运行程序所在目录")
                .pick_folder()
            {
                ui.set_target_path(path.display().to_string().into());
                ui.invoke_inspect_target();
            }
        }
    });

    let weak = ui.as_weak();
    ui.on_browse_exe(move || {
        if let Some(ui) = weak.upgrade() {
            if let Some(path) = rfd::FileDialog::new()
                .set_title("选择实际运行的 EXE")
                .add_filter("Windows 运行程序", &["exe"])
                .pick_file()
            {
                if let Some(parent) = path.parent() {
                    ui.set_target_path(parent.display().to_string().into());
                    ui.invoke_inspect_target();
                }
            }
        }
    });

    let weak = ui.as_weak();
    ui.on_browse_zip(move || {
        if let Some(ui) = weak.upgrade() {
            if let Some(path) = rfd::FileDialog::new()
                .set_title("选择官方 Menyoo DX12 Windows x64 ZIP")
                .add_filter("官方安装包", &["zip"])
                .pick_file()
            {
                ui.set_zip_path(path.display().to_string().into());
            }
        }
    });

    let weak = ui.as_weak();
    let inspect_sender = sender.clone();
    ui.on_inspect_target(move || {
        let Some(ui) = weak.upgrade() else {
            return;
        };
        if ui.get_busy() {
            return;
        }
        let path = ui.get_target_path().to_string();
        if path.trim().is_empty() {
            show_error(&ui, "请先选择运行程序所在目录。");
            return;
        }
        ui.set_busy(true);
        ui.set_failed(false);
        ui.set_status("正在检测目录".into());
        let sender = inspect_sender.clone();
        std::thread::spawn(move || match engine::inspect(&path) {
            Ok(inspection) => {
                let _ = sender.send(Event::Inspected(inspection));
                let _ = sender.send(Event::Finished(Ok("目录检测完成。".to_owned())));
            }
            Err(error) => {
                let _ = sender.send(Event::Finished(Err(format!("{error:#}"))));
            }
        });
    });

    let weak = ui.as_weak();
    let release_sender = sender.clone();
    ui.on_check_release(move || {
        let Some(ui) = weak.upgrade() else {
            return;
        };
        if ui.get_busy() {
            return;
        }
        ui.set_busy(true);
        ui.set_failed(false);
        ui.set_status("正在检查版本".into());
        let mirror = ui.get_use_mirror();
        let sender = release_sender.clone();
        std::thread::spawn(move || {
            let result = (|| -> anyhow::Result<String> {
                let reporter = Reporter::new(sender.clone())?;
                let release = engine::latest_release(mirror, &reporter)?;
                let _ = sender.send(Event::Release(release.tag_name.clone()));
                Ok(format!("最新官方版本：{}", release.tag_name))
            })();
            let _ = sender.send(Event::Finished(
                result.map_err(|error| format!("{error:#}")),
            ));
        });
    });

    let weak = ui.as_weak();
    let action_sender = sender.clone();
    ui.on_start_action(move || {
        let Some(ui) = weak.upgrade() else {
            return;
        };
        start_action(&ui, action_sender.clone(), ui.get_page());
    });

    let weak = ui.as_weak();
    let language_sender = sender.clone();
    ui.on_set_chinese(move || {
        if let Some(ui) = weak.upgrade() {
            start_action(&ui, language_sender.clone(), 3);
        }
    });

    let weak = ui.as_weak();
    ui.on_open_target(move || {
        if let Some(ui) = weak.upgrade() {
            let path = ui.get_target_path().to_string();
            if std::path::Path::new(&path).is_dir() {
                if let Err(error) = Command::new("explorer.exe")
                    .arg(path)
                    .creation_flags(0x0800_0000)
                    .spawn()
                {
                    show_error(&ui, format!("无法打开目录：{error}"));
                }
            } else {
                show_error(&ui, "目录不存在。");
            }
        }
    });

    let weak = ui.as_weak();
    ui.on_open_license(move || {
        if let Some(ui) = weak.upgrade() {
            if let Err(error) = engine::show_license() {
                show_error(&ui, format!("{error:#}"));
            }
        }
    });

    let weak = ui.as_weak();
    ui.on_save_log(move || {
        if let Some(ui) = weak.upgrade() {
            if let Some(path) = rfd::FileDialog::new()
                .set_title("保存运行日志")
                .set_file_name("Menyoo-安装日志.txt")
                .add_filter("文本文件", &["txt"])
                .save_file()
            {
                match fs::write(&path, ui.get_log_text().as_bytes()) {
                    Ok(()) => append_log(&ui, &format!("已保存界面日志：{}", path.display())),
                    Err(error) => show_error(&ui, format!("保存日志失败：{error}")),
                }
            }
        }
    });

    let weak = ui.as_weak();
    ui.window().on_close_requested(move || {
        if let Some(ui) = weak.upgrade() {
            if ui.get_busy() {
                append_log(&ui, "正在执行任务，请等待完成后关闭窗口。");
                return slint::CloseRequestResponse::KeepWindowShown;
            }
        }
        slint::CloseRequestResponse::HideWindow
    });

    let weak = ui.as_weak();
    let timer = slint::Timer::default();
    timer.start(
        slint::TimerMode::Repeated,
        Duration::from_millis(100),
        move || {
            let Some(ui) = weak.upgrade() else {
                return;
            };
            ui.set_download_label(
                if ui.get_use_mirror() {
                    "下载源 · gh-proxy.com（连接失败自动尝试官方直连）"
                } else {
                    "下载源 · GitHub 官方直连（连接失败自动尝试加速）"
                }
                .into(),
            );
            for event in receiver.try_iter() {
                match event {
                    Event::Log(message) => append_log(&ui, &message),
                    Event::Progress(progress, status, detail) => {
                        ui.set_progress(progress);
                        ui.set_status(status.into());
                        ui.set_detail(detail.into());
                    }
                    Event::Inspected(inspection) => {
                        ui.set_target_path(inspection.target.display().to_string().into());
                        ui.set_inspection(inspection.description.clone().into());
                        if let Some(mode) = inspection.mode {
                            ui.set_mode_index(mode);
                        }
                        append_log(&ui, &inspection.description);
                    }
                    Event::Release(version) => {
                        ui.set_version_label(format!("最新版本 {version}").into())
                    }
                    Event::Finished(result) => {
                        ui.set_busy(false);
                        match result {
                            Ok(message) => {
                                ui.set_failed(false);
                                ui.set_status(
                                    if ui.get_progress() >= 1.0 {
                                        "操作完成"
                                    } else {
                                        "准备就绪"
                                    }
                                    .into(),
                                );
                                ui.set_detail(message.lines().next().unwrap_or_default().into());
                                append_log(&ui, &message);
                            }
                            Err(message) => show_error(&ui, message),
                        }
                    }
                }
            }
        },
    );
    ui.run()?;
    Ok(())
}
