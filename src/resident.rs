use crate::service::{self, db, web};
use std::time::{Duration, Instant};
use tao::event_loop::{ControlFlow, EventLoopBuilder};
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
    if !service::start_background()? {
        return Ok(());
    }
    let mut event_loop = EventLoopBuilder::new().build();
    #[cfg(target_os = "macos")]
    {
        use tao::platform::macos::{ActivationPolicy, EventLoopExtMacOS};
        event_loop.set_activation_policy(ActivationPolicy::Accessory);
    }

    let menu = Menu::new();
    let status = MenuItem::new("正在扫描设备…", false, None);
    menu.append_items(&[
        &MenuItem::with_id("open", "打开管理页面", true, None),
        &MenuItem::with_id("copy", "复制访问地址", true, None),
        &PredefinedMenuItem::separator(),
        &status,
        &PredefinedMenuItem::separator(),
        &MenuItem::with_id("quit", "退出", true, None),
    ])
    .map_err(|e| e.to_string())?;
    let tray = TrayIconBuilder::new()
        .with_menu(Box::new(menu))
        .with_icon(printer())
        .with_icon_as_template(true)
        .with_tooltip("LabelPrinter")
        .with_menu_on_left_click(true)
        .build()
        .map_err(|e| e.to_string())?;
    let mut next = Instant::now();
    event_loop.run(move |_, _, flow| {
        let _keep = &tray;
        *flow = ControlFlow::WaitUntil(Instant::now() + Duration::from_millis(200));
        while let Ok(event) = MenuEvent::receiver().try_recv() {
            match event.id.as_ref() {
                "open" => {
                    if webbrowser::open(&format!("http://localhost:{}/", web::PORT)).is_err() {
                        status.set_text("无法打开浏览器，请复制访问地址")
                    }
                }
                "copy" => {
                    if let Err(e) = copy_address() {
                        status.set_text(e)
                    }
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
    })
}
fn copy_address() -> Result<(), String> {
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
        .write_all(web::address().as_bytes())
        .map_err(|_| "复制失败")?;
    if !child.wait().map_err(|_| "复制失败")?.success() {
        return Err("复制失败".into());
    }
    Ok(())
}
