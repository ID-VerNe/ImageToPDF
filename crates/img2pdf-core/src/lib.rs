//! 图片转 PDF 内核。
//!
//! 设计目标：不依赖原版 `Image2PDF.dll` / `pdflib.dll`，用纯 Rust 复刻原版
//! 「宁格思-图片转PDF」的主要能力（页面尺寸、边距、DPI、JPEG/PNG 编码策略、
//! 元信息、书签、文字水印），并保持 JPEG 直通（不二次压缩）。

pub mod engine;
pub mod font;
pub mod options;
pub mod pdf;
pub mod scan;

pub use engine::{convert, Error, Report};
pub use options::{
    ImageEncode, ImageWatermark, InputItem, Options, PageSize, TextWatermark,
};

use std::path::PathBuf;

/// 只读图片头，拿像素尺寸（用于列表展示，不解码整张图）。
pub fn image_size(path: &std::path::Path) -> Option<(u32, u32)> {
    image::ImageReader::open(path)
        .ok()?
        .with_guessed_format()
        .ok()?
        .into_dimensions()
        .ok()
}

/// 便捷入口：收集输入 → 转换。
pub fn convert_paths(
    inputs: &[PathBuf],
    opts: &Options,
    out: &std::path::Path,
) -> Result<(Report, Vec<PathBuf>), Error> {
    let files = scan::collect(inputs);
    let report = convert(&files, opts, out)?;
    Ok((report, files))
}
