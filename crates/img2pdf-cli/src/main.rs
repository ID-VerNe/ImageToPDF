use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, ValueEnum};
use img2pdf_core::options::{ImageEncode, ImageWatermark, PageSize, TextWatermark};
use img2pdf_core::{convert_paths, Options};

#[derive(Parser, Debug)]
#[command(
    name = "img2pdf",
    version,
    about = "把图片合成 PDF（Rust 重制版，支持批处理/脚本调用）",
    after_help = "示例：img2pdf -o 相册.pdf --page a4 --margin-v 10 *.jpg"
)]
struct Cli {
    /// 输入图片或目录（目录会递归）
    #[arg(required = true, value_name = "INPUT")]
    inputs: Vec<PathBuf>,

    /// 输出 PDF；省略时用第一张图片的名字
    #[arg(short, long, value_name = "FILE")]
    output: Option<PathBuf>,

    #[arg(long, value_enum, default_value_t = PageArg::Image)]
    page: PageArg,

    /// 横板页面
    #[arg(long)]
    landscape: bool,

    /// 双页页面（每页两张）
    #[arg(long)]
    double: bool,

    /// 不缩放图片，按 DPI 原始尺寸摆放
    #[arg(long)]
    no_fit: bool,

    /// 关闭图片自动旋转
    #[arg(long)]
    no_rotate: bool,

    /// 垂直边距（上下），毫米
    #[arg(long, default_value_t = 0.0)]
    margin_v: f32,

    /// 水平边距（左右），毫米
    #[arg(long, default_value_t = 0.0)]
    margin_h: f32,

    /// DPI，0 表示自动（96）
    #[arg(long, default_value_t = 0)]
    dpi: u32,

    /// JPEG 压缩比率 1-100
    #[arg(long, default_value_t = 90)]
    quality: u8,

    #[arg(long, value_enum, default_value_t = EncodeArg::Keep)]
    encode: EncodeArg,

    /// 最大宽度（像素），0 不限制
    #[arg(long, default_value_t = 0)]
    max_width: u32,

    /// 最大高度（像素），0 不限制
    #[arg(long, default_value_t = 0)]
    max_height: u32,

    #[arg(long, default_value = "")]
    title: String,
    #[arg(long, default_value = "")]
    subject: String,
    #[arg(long, default_value = "")]
    author: String,
    #[arg(long, default_value = "img2pdf (Rust)")]
    creator: String,
    #[arg(long, default_value = "")]
    keywords: String,

    /// 不添加书签
    #[arg(long)]
    no_bookmark: bool,

    /// 文字水印；支持 %FileName% / %Number%
    #[arg(long, value_name = "TEXT")]
    watermark: Option<String>,

    #[arg(long, default_value_t = 20.0)]
    watermark_size: f32,

    /// 水印颜色 #RRGGBB
    #[arg(long, default_value = "#808080")]
    watermark_color: String,

    /// 水印左下角位置：X（毫米，默认 10）
    #[arg(long, default_value_t = 10.0)]
    watermark_x: f32,

    /// 水印左下角位置：Y（毫米，默认 10）
    #[arg(long, default_value_t = 10.0)]
    watermark_y: f32,

    #[arg(long, default_value_t = 0.5)]
    watermark_opacity: f32,

    /// 水印字体文件（.ttf/.ttc）；默认自动选系统中文字体
    #[arg(long, value_name = "PATH")]
    watermark_font: Option<String>,

    /// 图片水印：logo 路径（PNG/JPG，PNG 透明通道会保留）
    #[arg(long, value_name = "PATH")]
    image_watermark: Option<String>,

    /// 图片水印宽度（毫米），0 = 40mm
    #[arg(long, default_value_t = 40.0)]
    image_watermark_width: f32,

    #[arg(long, default_value_t = 0.3)]
    image_watermark_opacity: f32,

    #[arg(long, default_value_t = 10.0)]
    image_watermark_x: f32,

    #[arg(long, default_value_t = 10.0)]
    image_watermark_y: f32,

    /// 图片水印旋转角度（逆时针）
    #[arg(long, default_value_t = 0.0)]
    image_watermark_rotate: f32,

    /// 平铺整页
    #[arg(long)]
    image_watermark_tile: bool,

    /// 平铺间距（毫米）
    #[arg(long, default_value_t = 10.0)]
    image_watermark_gap: f32,

    /// 输出 JSON 摘要
    #[arg(long)]
    json: bool,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, ValueEnum)]
enum PageArg {
    Image,
    A1,
    A2,
    A3,
    A4,
    A5,
    A6,
    B5,
    Letter,
    Legal,
    Ledger,
    #[value(name = "11x17")]
    Tabloid11x17,
}

impl From<PageArg> for PageSize {
    fn from(v: PageArg) -> Self {
        match v {
            PageArg::Image => PageSize::Image,
            PageArg::A1 => PageSize::A1,
            PageArg::A2 => PageSize::A2,
            PageArg::A3 => PageSize::A3,
            PageArg::A4 => PageSize::A4,
            PageArg::A5 => PageSize::A5,
            PageArg::A6 => PageSize::A6,
            PageArg::B5 => PageSize::B5,
            PageArg::Letter => PageSize::Letter,
            PageArg::Legal => PageSize::Legal,
            PageArg::Ledger => PageSize::Ledger,
            PageArg::Tabloid11x17 => PageSize::Tabloid11x17,
        }
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, ValueEnum)]
enum EncodeArg {
    Keep,
    Jpeg,
    #[value(name = "jpeg-gray")]
    JpegGray,
    Png,
}

impl From<EncodeArg> for ImageEncode {
    fn from(v: EncodeArg) -> Self {
        match v {
            EncodeArg::Keep => ImageEncode::Keep,
            EncodeArg::Jpeg => ImageEncode::Jpeg,
            EncodeArg::JpegGray => ImageEncode::JpegGray,
            EncodeArg::Png => ImageEncode::Png,
        }
    }
}

fn parse_color(s: &str) -> (u8, u8, u8) {
    let hex = s.trim_start_matches('#');
    if hex.len() == 6 {
        if let (Ok(r), Ok(g), Ok(b)) = (
            u8::from_str_radix(&hex[0..2], 16),
            u8::from_str_radix(&hex[2..4], 16),
            u8::from_str_radix(&hex[4..6], 16),
        ) {
            return (r, g, b);
        }
    }
    (0x80, 0x80, 0x80)
}

fn main() -> ExitCode {
    let cli = Cli::parse();

    let out = cli.output.clone().unwrap_or_else(|| {
        let first = &cli.inputs[0];
        let stem = if first.is_dir() {
            first
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("output")
                .to_string()
        } else {
            first
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("output")
                .to_string()
        };
        first
            .parent()
            .unwrap_or_else(|| std::path::Path::new("."))
            .join(format!("{stem}.pdf"))
    });

    let mut opts = Options {
        page_size: cli.page.into(),
        landscape: cli.landscape,
        double_page: cli.double,
        fit_image: !cli.no_fit,
        auto_rotate: !cli.no_rotate,
        margin_vertical_mm: cli.margin_v,
        margin_horizontal_mm: cli.margin_h,
        dpi: cli.dpi,
        jpeg_quality: cli.quality,
        encode: cli.encode.into(),
        max_width: cli.max_width,
        max_height: cli.max_height,
        title: cli.title,
        subject: cli.subject,
        author: cli.author,
        creator: cli.creator,
        keywords: cli.keywords,
        bookmark: !cli.no_bookmark,
        watermark: None,
        image_watermark: None,
    };

    if let Some(text) = cli.watermark {
        opts.watermark = Some(TextWatermark {
            text,
            font_size: cli.watermark_size,
            color: parse_color(&cli.watermark_color),
            x_mm: cli.watermark_x,
            y_mm: cli.watermark_y,
            opacity: cli.watermark_opacity,
            rotate_deg: 0.0,
            expand_variables: true,
            font_path: cli.watermark_font,
        });
    }

    if let Some(path) = cli.image_watermark {
        opts.image_watermark = Some(ImageWatermark {
            path,
            width_mm: cli.image_watermark_width,
            opacity: cli.image_watermark_opacity,
            x_mm: cli.image_watermark_x,
            y_mm: cli.image_watermark_y,
            rotate_deg: cli.image_watermark_rotate,
            tile: cli.image_watermark_tile,
            gap_mm: cli.image_watermark_gap,
        });
    }

    match convert_paths(&cli.inputs, &opts, &out) {
        Ok((report, files)) => {
            if cli.json {
                println!(
                    "{{\"output\":{},\"pages\":{},\"images\":{},\"bytes\":{},\"warnings\":{}}}",
                    json_string(&out.display().to_string()),
                    report.pages,
                    report.images,
                    report.bytes,
                    json_array(&report.warnings)
                );
            } else {
                eprintln!(
                    "完成：{} 页 / {} 张图片 -> {}（{}）",
                    report.pages,
                    report.images,
                    out.display(),
                    human_size(report.bytes)
                );
                for w in &report.warnings {
                    eprintln!("  跳过：{w}");
                }
                if files.is_empty() {
                    eprintln!("没有找到任何支持的图片");
                    return ExitCode::FAILURE;
                }
            }
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("失败：{e}");
            ExitCode::FAILURE
        }
    }
}

fn human_size(bytes: u64) -> String {
    if bytes >= 1024 * 1024 {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    } else if bytes >= 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else {
        format!("{bytes} B")
    }
}

fn json_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn json_array(items: &[String]) -> String {
    let parts: Vec<String> = items.iter().map(|s| json_string(s)).collect();
    format!("[{}]", parts.join(","))
}
