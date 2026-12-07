use super::sample;
use crate::{device::Model, raster};
use base64::{engine::general_purpose::STANDARD, Engine};
use clap::{Args, Subcommand};
use std::path::PathBuf;
#[derive(Args)]
pub struct QualityArgs {
    #[command(subcommand)]
    action: Action,
    #[arg(
        long,
        global = true,
        default_value = "40x30",
        help = "宽x走纸长度（mm）或规格 UUID"
    )]
    media: String,
    #[arg(long, global = true, default_value_t = 1, help = "从 1 开始的样张页码")]
    sheet: usize,
}
#[derive(Subcommand)]
enum Action {
    /// 导出当前样张 PNG
    Preview { output: PathBuf },
    /// 仅打印指定的一张
    Print {
        #[arg(value_enum)]
        transport: crate::cli::Transport,
    },
}
impl QualityArgs {
    pub fn run(self) -> Result<(), String> {
        let m = crate::service::media_list()?
            .into_iter()
            .find(|m| {
                Model::P2.offers(m)
                    && (m.id.to_string() == self.media
                        || format!("{}x{}", m.width_mm, m.length_mm) == self.media)
            })
            .ok_or("请选择 P2 标签规格")?;
        let plan = sample::Layout::build(&m)?;
        let page = plan.render(&m, self.sheet.checked_sub(1).ok_or("页码从 1 开始")?)?;
        println!("第 {} / {} 张", self.sheet, plan.count());
        match self.action {
            Action::Preview { output } => {
                let png = raster::head_preview(&page, &m, Model::P2)?;
                std::fs::write(
                    output,
                    STANDARD
                        .decode(png.strip_prefix("data:image/png;base64,").unwrap())
                        .map_err(|e| e.to_string())?,
                )
                .map_err(|e| e.to_string())
            }
            Action::Print { transport } => tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .map_err(|e| e.to_string())?
                .block_on(async {
                    let mut d = Model::P2
                        .connect(matches!(transport, crate::cli::Transport::Usb))
                        .await?;
                    let result = d.print_stock(&page, &m).await;
                    result.and(d.disconnect().await)
                }),
        }
    }
}
