use crate::service::{self, db, web};
use std::time::{Duration, Instant};
use tao::event_loop::{ControlFlow, EventLoopBuilder};
use tao::platform::run_return::EventLoopExtRunReturn;
use tray_icon::{
    menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem},
    Icon, TrayIconBuilder,
};
fn printer() -> Icon {
    let mut rgba = vec![0u8; 36 * 36 * 4];
    for y in 0..36 {
        for x in 0..36 {
            let rect = |l, t, r, b| x >= l && x < r && y >= t && y < b;
            let black = rect(8, 3, 28, 12) && !rect(11, 6, 25, 10)
                || rect(2, 10, 34, 26) && !rect(7, 19, 29, 26) && !rect(26, 13, 30, 16)
                || rect(8, 20, 28, 33) && !rect(11, 23, 25, 30);
            if black {
                rgba[(y * 36 + x) * 4 + 3] = 255
            }
        }
    }
    Icon::from_rgba(rgba, 36, 36).unwrap()
}

pub fn run() -> Result<(), String> {
    let Some(host) = service::start_background()? else {
        return Ok(());
    };
    let mut event_loop = EventLoopBuilder::new().build();
    #[cfg(target_os = "macos")]
    {
        use tao::platform::macos::{ActivationPolicy, EventLoopExtMacOS};
        event_loop.set_activation_policy(ActivationPolicy::Accessory);
    }

    let menu = Menu::new();
    let address = web::address();
    let status = MenuItem::new("正在扫描设备…", false, None);
    menu.append_items(&[
        &status,
        &MenuItem::new(&address, false, None),
        &PredefinedMenuItem::separator(),
        &MenuItem::with_id("open", "打开管理页面", true, None),
        &MenuItem::with_id("copy", "复制访问地址", true, None),
        #[cfg(target_os = "macos")]
        &MenuItem::with_id("port", "端口设置…", true, None),
        &PredefinedMenuItem::separator(),
        &MenuItem::with_id("quit", "退出 LabelPrinter", true, None),
    ])
    .map_err(|e| e.to_string())?;
    let _tray = TrayIconBuilder::new()
        .with_menu(Box::new(menu))
        .with_icon(printer())
        .with_icon_as_template(true)
        .with_tooltip("LabelPrinter")
        .with_menu_on_left_click(true)
        .build()
        .map_err(|e| e.to_string())?;
    let mut next = Instant::now();
    event_loop.run_return(|_, _, flow| {
        if host.finished() {
            *flow = ControlFlow::Exit;
            return;
        }
        *flow = ControlFlow::WaitUntil(Instant::now() + Duration::from_millis(200));
        while let Ok(event) = MenuEvent::receiver().try_recv() {
            match event.id.as_ref() {
                "open" => {
                    if webbrowser::open(&web::local_address()).is_err() {
                        status.set_text("无法打开浏览器，请复制访问地址");
                        next = Instant::now() + Duration::from_secs(2);
                    }
                }
                "copy" => {
                    status.set_text(match copy_address(&address) {
                        Ok(()) => "地址已复制".to_string(),
                        Err(e) => e,
                    });
                    next = Instant::now() + Duration::from_secs(2);
                }
                #[cfg(target_os = "macos")]
                "port" => {
                    match edit_port() {
                        Ok(false) => continue,
                        Ok(true) => status.set_text("已保存，重启 LabelPrinter 后生效"),
                        Err(e) => {
                            rfd::MessageDialog::new().set_title("端口设置失败").set_description(e)
                                .set_level(rfd::MessageLevel::Error).show();
                        }
                    }
                    next = Instant::now() + Duration::from_secs(2);
                }
                "quit" => {
                    *flow = ControlFlow::Exit;
                    return;
                }
                _ => {}
            }
        }
        if Instant::now() >= next {
            next = Instant::now() + Duration::from_secs(2);
            let counts = db::open().and_then(|c| {
                let n = db::machines(&c)?.iter().filter(|m| m.online).count();
                let pending: i64 = c
                    .query_row(
                        "select count(*) from jobs where phase in ('uncertain','held','queued','ready','sending')",
                        [],
                        |r| r.get(0),
                    )
                    .map_err(|e| e.to_string())?;
                Ok(format!("在线设备 {n}    待处理任务 {pending}"))
            });
            let label = counts.unwrap_or_else(|_| "暂时无法读取队列".into());
            if status.text() != label {
                status.set_text(label)
            }
        }
    });
    Ok(())
}
fn copy_address(address: &str) -> Result<(), String> {
    use std::io::Write;
    use std::process::{Command, Stdio};
    let mut cmd = Command::new(if cfg!(target_os = "macos") {
        "pbcopy"
    } else if cfg!(windows) {
        "clip.exe"
    } else {
        "wl-copy"
    });
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    let mut child = cmd
        .stdin(Stdio::piped())
        .spawn()
        .map_err(|_| "无法打开剪贴板")?;
    child
        .stdin
        .take()
        .ok_or("剪贴板不可用")?
        .write_all(address.as_bytes())
        .map_err(|_| "复制失败")?;
    if !child.wait().map_err(|_| "复制失败")?.success() {
        return Err("复制失败".into());
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn edit_port() -> Result<bool, String> {
    use objc2_app_kit::{NSAlert, NSAlertFirstButtonReturn, NSTextField};
    use objc2_foundation::{MainThreadMarker, NSSize, NSString};
    let mtm = MainThreadMarker::new().ok_or("请在主线程打开端口设置")?;
    let active = web::active_port();
    let mut value = web::configured_port()?
        .map(|port| port.to_string())
        .unwrap_or_default();
    let mut hint = "重启后生效。端口被占用时自动改用 10000 以上的可用端口。";
    loop {
        let dialog = NSAlert::new(mtm);
        dialog.setMessageText(&NSString::from_str("端口设置"));
        dialog.setInformativeText(&NSString::from_str(&format!(
            "当前端口 {active}。{hint}\n\n下次启动端口（1～65535）"
        )));
        let field = NSTextField::textFieldWithString(&NSString::from_str(&value), mtm);
        field.setFrameSize(NSSize::new(300., 24.));
        dialog.setAccessoryView(Some(&field));
        dialog.window().setInitialFirstResponder(Some(&field));
        dialog.addButtonWithTitle(&NSString::from_str("保存"));
        dialog.addButtonWithTitle(&NSString::from_str("取消"));
        if dialog.runModal() != NSAlertFirstButtonReturn {
            return Ok(false);
        }
        value = field.stringValue().to_string();
        if let Ok(port) = value.trim().parse() {
            web::save_port(port)?;
            return Ok(true);
        }
        hint = "请输入 1～65535 之间的整数。";
    }
}
