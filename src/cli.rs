use crate::{
    core::{self, Row},
    device::Model,
    storage,
};
use base64::{engine::general_purpose::STANDARD, Engine};
use clap::{Args, Parser, Subcommand, ValueEnum};
use std::path::PathBuf;

impl ValueEnum for Model {
    fn value_variants<'a>() -> &'a [Self] {
        &[Self::P2, Self::P0]
    }
    fn to_possible_value(&self) -> Option<clap::builder::PossibleValue> {
        Some(clap::builder::PossibleValue::new(match self {
            Self::P2 => "p2",
            Self::P0 => "p0",
        }))
    }
}

#[derive(Parser)]
#[command(name = "label-printer", version, about = "标签排版、点阵预览和打印")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// 多设备 MQTT 打印中心
    Service(crate::service::Args),
    /// P2 打印质量校准
    Quality(crate::quality::command::QualityArgs),
    /// 列出内置耗材规格
    Media,
    /// 列出桌面端保存的本机模板
    Templates,
    /// 生成单张标签的点阵 PNG
    Preview {
        #[arg(value_enum, ignore_case = true)]
        model: Model,
        output: PathBuf,
        #[command(flatten)]
        content: Content,
    },
    /// 向指定机型发送一张标签
    Print {
        #[arg(value_enum, ignore_case = true)]
        model: Model,
        #[arg(value_enum)]
        transport: Transport,
        /// P2 打印浓度（1～15，默认 1）
        #[arg(long, value_parser = clap::value_parser!(u8).range(1..=15))]
        density: Option<u8>,
        #[command(flatten)]
        content: Content,
    },
}

#[derive(Clone, Copy, ValueEnum)]
pub(crate) enum Transport {
    Usb,
    Ble,
}

#[derive(Args)]
#[command(group(clap::ArgGroup::new("source").required(true).args(["template","saved"])))]
pub(crate) struct Content {
    /// 指定阅读方向上的打印范围，例如 full、left=18 或 x,y,width,height（毫米）
    #[arg(long)]
    area: Option<crate::area::PrintArea>,
    /// 读取桌面端导出的 JSON 模板
    #[arg(long)]
    template: Option<PathBuf>,
    /// 按名称读取本机模板
    #[arg(long)]
    saved: Option<String>,
    /// 填写模板变量，可重复使用
    #[arg(long, value_name = "字段=值", value_parser = parse_binding)]
    set: Vec<(String, String)>,
    /// 设置本张模板序号，默认 0001
    #[arg(long)]
    seq: Option<String>,
}

fn parse_binding(pair: &str) -> Result<(String, String), String> {
    let (key, value) = pair.split_once('=').ok_or("--set 需要 字段=值。")?;
    if key.is_empty() || key == "seq" {
        return Err("请使用非空字段名，序号用 --seq 指定。".into());
    }
    Ok((key.into(), value.into()))
}

impl Content {
    pub(crate) fn render(
        self,
        model: Model,
    ) -> Result<(String, core::Media, crate::area::PrintArea), String> {
        let Self {
            area,
            template: template_path,
            saved: saved_name,
            set,
            seq,
        } = self;
        let mut row = Row::new();
        for (key, value) in set {
            if row.insert(key.clone(), value).is_some() {
                return Err(format!("字段 {key} 重复。"));
            }
        }
        let mut template = match (template_path, saved_name) {
            (Some(path), None) => storage::import_template(&path)?,
            (None, Some(name)) => {
                if let Some(t) = storage::templates()?.into_iter().find(|t| t.name == name) {
                    t
                } else if let Some(p) = storage::presets().iter().find(|p| p.template.name == name)
                {
                    p.template.clone()
                } else {
                    return Err(format!("找不到模板 {name}。"));
                }
            }
            _ => return Err("请选择 --template 或 --saved。".into()),
        };
        if let Some(region) = area {
            template.set_print_area(region, model)?;
        }
        if !model.supports(&template.media) {
            return Err("模板的标签规格与机型不匹配。".into());
        }
        let svg = core::render_svg(&template, &row, seq.as_deref().unwrap_or("0001"))?;
        Ok((svg, template.media, template.area))
    }
}

pub fn run() -> Result<(), String> {
    match Cli::parse().command {
        Command::Service(args) => args.execute()?,
        Command::Quality(args) => args.run()?,
        Command::Media => {
            for (model, stock, _) in core::builtin_media() {
                println!(
                    "{}\t{}x{}\t{}",
                    model.name(),
                    stock.width_mm,
                    stock.length_mm,
                    stock.name
                );
            }
        }
        Command::Templates => {
            let mut entries = storage::templates()?;
            for p in storage::presets() {
                if !entries.iter().any(|t| t.name == p.template.name) {
                    entries.push(p.template.clone());
                }
            }
            for t in entries {
                println!(
                    "{}\t{}x{} mm\t{} 个元素",
                    t.name,
                    t.media.width_mm,
                    t.media.length_mm,
                    t.elements.len()
                );
            }
        }
        Command::Preview {
            model,
            output,
            content,
        } => {
            let (svg, media, area) = content.render(model)?;
            let (url, _) =
                crate::raster::reading_preview(model.preview_in_area(&svg, &media, area)?, model)?;
            let png = STANDARD
                .decode(
                    url.strip_prefix("data:image/png;base64,")
                        .ok_or("无法生成 PNG。")?,
                )
                .map_err(|e| e.to_string())?;
            std::fs::write(output, png).map_err(|e| e.to_string())?;
        }
        Command::Print {
            model,
            transport,
            density,
            content,
        } => {
            let (svg, media, area) = content.render(model)?;
            if density.is_some() && model != Model::P2 {
                return Err("--density 仅适用于 P2。".into());
            }
            let page = model.rasterize_in_area(&svg, &media, area)?;
            let level = density.unwrap_or(crate::p2::DEFAULT_DENSITY);
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .map_err(|e| e.to_string())?
                .block_on(async {
                    use crate::service::{self, db, manual};
                    service::ensure()?;
                    let id=uuid::Uuid::new_v4();
                    let request:service::Request=serde_json::from_value(serde_json::json!({
                        "job_id":id,"model":model,"transport":if matches!(transport,Transport::Usb){"usb"}else{"ble"},
                        "media":media.id,"area":area,"raster":page,"density":level
                    })).map_err(|e| e.to_string())?;
                    db::submit(&mut db::open()?,&request)?;
                    println!("已入队 {id}");
                    let mut previous=String::new();
                    loop {
                        let (phase,done,total,reason)=manual::progress(&id.to_string())?;
                        let status=format!("{phase} {done}/{total} {reason}");
                        if status!=previous {println!("{status}");previous=status;}
                        match phase.as_str() {
                            "finished"=>break Ok::<(),String>(()),
                            "uncertain"|"held"=>break Err(reason),
                            _=>tokio::time::sleep(std::time::Duration::from_millis(180)).await,
                        }
                    }
                })?;
        }
    }
    Ok(())
}
