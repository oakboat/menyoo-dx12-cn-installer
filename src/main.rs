#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod control;
mod diagnostics;
mod engine;
mod language;
mod proxy;
mod running;
mod settings;

use engine::{Event, Options, Reporter};
use slint::ComponentHandle;
use std::{
    cell::RefCell,
    fs,
    os::windows::process::CommandExt,
    process::Command,
    rc::Rc,
    sync::mpsc,
    time::{Duration, Instant},
};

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
    let (title, solution) = diagnostics::explain(message.as_ref());
    ui.set_failed(!message.as_ref().contains("操作已取消"));
    ui.set_status(title.into());
    ui.set_detail(solution.into());
    append_log(ui, message.as_ref());
}

#[derive(Default)]
struct ActionState {
    control: Option<control::Control>,
    previous: Option<Options>,
    confirmation: Option<mpsc::Sender<bool>>,
}

type SharedState = Rc<RefCell<ActionState>>;

fn read_options(ui: &AppWindow, page: i32) -> Options {
    Options {
        page,
        target: ui.get_target_path().to_string(),
        zip: ui.get_zip_path().to_string(),
        mode: ui.get_mode_index(),
        proxy: ui.get_proxy_index(),
        mirror: ui.get_use_mirror(),
        chaos: ui.get_chaos_pack(),
        chinese: ui.get_chinese_menu(),
        node: if ui.get_node_index() <= 0 {
            String::new()
        } else {
            proxy::EMBEDDED_NODES
                .get(ui.get_node_index() as usize - 1)
                .unwrap_or(&"")
                .to_string()
        },
        open_key: language::OPEN_KEYS
            .get(ui.get_open_key_index() as usize)
            .unwrap_or(&"")
            .to_string(),
    }
}

fn start_action(
    ui: &AppWindow,
    sender: mpsc::Sender<Event>,
    state: &SharedState,
    options: Options,
) {
    if ui.get_busy() {
        return;
    }
    if options.target.trim().is_empty() {
        show_error(ui, "请先选择运行程序所在目录。");
        return;
    }
    let page = options.page;
    let control = control::Control::default();
    state.borrow_mut().control = Some(control.clone());
    state.borrow_mut().previous = Some(options.clone());
    ui.set_busy(true);
    ui.set_cancellable(true);
    ui.set_can_retry(false);
    ui.set_failed(false);
    ui.set_progress(0.0);
    ui.set_status("正在准备".into());
    ui.set_detail(
        if page == 5 {
            "正在检查菜单按键配置。"
        } else if page == 3 {
            "正在检查菜单配置与中文语言包。"
        } else {
            "正在检查目录与安装包。"
        }
        .into(),
    );
    std::thread::spawn(move || {
        let result = (|| -> anyhow::Result<String> {
            let reporter = Reporter::interactive(sender.clone(), control)?;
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
    let node_options = proxy::node_choices()
        .into_iter()
        .map(Into::into)
        .collect::<Vec<slint::SharedString>>();
    ui.set_node_options(node_options.as_slice().into());
    let (sender, receiver) = mpsc::channel::<Event>();
    let state = SharedState::default();
    ui.set_app_version(format!("Rust + Slint  /  v{}", env!("CARGO_PKG_VERSION")).into());
    match settings::load() {
        Ok(options) => {
            ui.set_page(options.page);
            ui.set_target_path(options.target.into());
            ui.set_zip_path(options.zip.into());
            ui.set_mode_index(options.mode);
            ui.set_proxy_index(options.proxy);
            ui.set_use_mirror(options.mirror);
            ui.set_chaos_pack(options.chaos);
            ui.set_chinese_menu(options.chinese);
            ui.set_node_index(
                options
                    .node
                    .as_str()
                    .is_empty()
                    .then_some(0)
                    .or_else(|| {
                        proxy::EMBEDDED_NODES
                            .iter()
                            .position(|node| *node == options.node)
                            .map(|index| index as i32 + 1)
                    })
                    .unwrap_or(0),
            );
            ui.set_open_key_index(
                language::OPEN_KEYS
                    .iter()
                    .position(|key| key.eq_ignore_ascii_case(&options.open_key))
                    .unwrap_or(0) as i32,
            );
        }
        Err(error) => append_log(&ui, &format!("读取上次设置失败，已使用默认值。{error:#}")),
    }

    let weak = ui.as_weak();
    let cancel_state = state.clone();
    ui.on_cancel_action(move || {
        let mut state = cancel_state.borrow_mut();
        if let Some(control) = &state.control
            && !control.cancel()
        {
            if let Some(ui) = weak.upgrade() {
                ui.set_cancellable(false);
            }
            return;
        }
        if let Some(sender) = state.confirmation.take() {
            let _ = sender.send(false);
        }
        if let Some(ui) = weak.upgrade() {
            ui.set_preview_visible(false);
            ui.set_cancellable(false);
            ui.set_status("正在取消，请稍候".into());
        }
    });

    let weak = ui.as_weak();
    let confirm_state = state.clone();
    ui.on_confirm_action(move || {
        if let Some(sender) = confirm_state.borrow_mut().confirmation.take() {
            let _ = sender.send(true);
        }
        if let Some(ui) = weak.upgrade() {
            ui.set_preview_visible(false);
        }
    });

    let weak = ui.as_weak();
    let restore_sender = sender.clone();
    let restore_state = state.clone();
    ui.on_restore_config(move || {
        let Some(ui) = weak.upgrade() else {
            return;
        };
        if ui.get_busy() {
            return;
        }
        if let Some(path) = rfd::FileDialog::new()
            .set_title("选择 menyooConfig.ini 备份")
            .set_directory(std::path::Path::new(ui.get_target_path().as_str()).join("menyooStuff"))
            .add_filter("菜单配置备份", &["bak", "ini"])
            .pick_file()
        {
            let mut options = read_options(&ui, 4);
            options.zip = path.display().to_string();
            start_action(&ui, restore_sender.clone(), &restore_state, options);
        }
    });

    let weak = ui.as_weak();
    let retry_sender = sender.clone();
    let retry_state = state.clone();
    ui.on_retry_action(move || {
        let Some(ui) = weak.upgrade() else {
            return;
        };
        let previous = retry_state.borrow().previous.clone();
        if let Some(previous) = previous {
            let mut options = read_options(&ui, previous.page);
            if previous.page == 4 {
                options.zip = previous.zip;
            }
            start_action(&ui, retry_sender.clone(), &retry_state, options);
        }
    });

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
    let inspect_state = state.clone();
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
        ui.set_cancellable(false);
        ui.set_can_retry(false);
        inspect_state.borrow_mut().previous = None;
        ui.set_failed(false);
        ui.set_status("正在检测目录".into());
        ui.set_runtime_recognized(false);
        ui.set_runtime_hint("正在识别 Vodka / LARP 运行目录…".into());
        ui.set_current_open_key("尚未检测".into());
        ui.set_progress(0.0);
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
    let release_state = state.clone();
    ui.on_check_release(move || {
        let Some(ui) = weak.upgrade() else {
            return;
        };
        if ui.get_busy() {
            return;
        }
        ui.set_busy(true);
        let control = control::Control::default();
        release_state.borrow_mut().control = Some(control.clone());
        release_state.borrow_mut().previous = None;
        ui.set_cancellable(true);
        ui.set_can_retry(false);
        ui.set_failed(false);
        ui.set_status("正在检查版本".into());
        ui.set_progress(0.0);
        let mirror = ui.get_use_mirror();
        let node = if ui.get_node_index() <= 0 {
            String::new()
        } else {
            proxy::EMBEDDED_NODES
                .get(ui.get_node_index() as usize - 1)
                .unwrap_or(&"")
                .to_string()
        };
        let sender = release_sender.clone();
        std::thread::spawn(move || {
            let result = (|| -> anyhow::Result<String> {
                let reporter = Reporter::interactive(sender.clone(), control)?;
                let release = engine::latest_release(mirror, &node, &reporter)?;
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
    let action_state = state.clone();
    ui.on_start_action(move || {
        let Some(ui) = weak.upgrade() else {
            return;
        };
        let action_page = if ui.get_page() == 4 { 5 } else { ui.get_page() };
        start_action(
            &ui,
            action_sender.clone(),
            &action_state,
            read_options(&ui, action_page),
        );
    });

    let weak = ui.as_weak();
    let language_sender = sender.clone();
    let language_state = state.clone();
    ui.on_set_chinese(move || {
        if let Some(ui) = weak.upgrade() {
            start_action(
                &ui,
                language_sender.clone(),
                &language_state,
                read_options(&ui, 3),
            );
        }
    });

    let weak = ui.as_weak();
    let key_sender = sender.clone();
    let key_state = state.clone();
    ui.on_set_open_key(move || {
        if let Some(ui) = weak.upgrade() {
            start_action(&ui, key_sender.clone(), &key_state, read_options(&ui, 5));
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
            if let Err(error) = settings::save(&read_options(&ui, ui.get_page())) {
                append_log(&ui, &format!("保存设置失败 {error:#}"));
            }
        }
        slint::CloseRequestResponse::HideWindow
    });

    let weak = ui.as_weak();
    let timer = slint::Timer::default();
    let mut saved_options = read_options(&ui, ui.get_page());
    let mut pending_options = saved_options.clone();
    let mut changed_at = Instant::now();
    timer.start(
        slint::TimerMode::Repeated,
        Duration::from_millis(100),
        move || {
            let Some(ui) = weak.upgrade() else {
                return;
            };
            let options = read_options(&ui, ui.get_page());
            if options != pending_options {
                pending_options = options;
                changed_at = Instant::now();
            }
            if saved_options != pending_options
                && changed_at.elapsed() >= Duration::from_millis(500)
            {
                if let Err(error) = settings::save(&pending_options) {
                    append_log(&ui, &format!("保存设置失败 {error:#}"));
                }
                saved_options = pending_options.clone();
            }
            ui.set_download_label(
                if ui.get_use_mirror() {
                    "下载源 · 公开节点列表（失败自动切换并回退官方直连）"
                } else {
                    "下载源 · GitHub 官方直连（失败自动切换公开节点）"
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
                        ui.set_runtime_hint(inspection.runtime_hint.clone().into());
                        ui.set_runtime_recognized(inspection.runtime_recognized);
                        ui.set_current_open_key(inspection.open_key.into());
                        if let Some(mode) = inspection.mode {
                            ui.set_mode_index(mode);
                        }
                        append_log(&ui, &inspection.description);
                        append_log(&ui, &inspection.runtime_hint);
                    }
                    Event::Release(version) => {
                        ui.set_version_label(format!("最新版本 {version}").into())
                    }
                    Event::Preview(description, confirmation) => {
                        ui.set_preview_text(description.into());
                        ui.set_preview_visible(true);
                        ui.set_status("等待确认操作预览".into());
                        state.borrow_mut().confirmation = Some(confirmation);
                    }
                    Event::Writing => ui.set_cancellable(false),
                    Event::Finished(result) => {
                        ui.set_busy(false);
                        ui.set_cancellable(false);
                        ui.set_preview_visible(false);
                        state.borrow_mut().confirmation = None;
                        state.borrow_mut().control = None;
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
                            Err(message) => {
                                if ui.get_runtime_hint() == "正在识别 Vodka / LARP 运行目录…" {
                                    ui.set_runtime_hint("请选择 vodka.exe 或 bin\\larp.exe 所在目录，也可以通过选择 EXE 定位。".into());
                                }
                                ui.set_can_retry(state.borrow().previous.is_some());
                                show_error(&ui, message);
                            }
                        }
                    }
                }
            }
        },
    );
    if !ui.get_target_path().is_empty() {
        ui.invoke_inspect_target();
    }
    ui.run()?;
    Ok(())
}
