use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};

use flate2::write::ZlibEncoder;
use flate2::Compression;
use image::{DynamicImage, GenericImageView, ImageReader};

use crate::options::{ImageEncode, Options, TextWatermark};
use crate::pdf::{self, Filter, PageContent, Pdf};
use crate::font;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("读取图片失败 {path}：{source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("无法识别图片 {0}")]
    Unsupported(PathBuf),
    #[error("图片解码失败 {path}：{source}")]
    Decode {
        path: PathBuf,
        #[source]
        source: image::ImageError,
    },
    #[error("写出 PDF 失败：{0}")]
    Write(#[from] std::io::Error),
    #[error("{0}")]
    Other(String),
}

#[derive(Debug, Default)]
pub struct Report {
    pub pages: usize,
    pub images: usize,
    pub bytes: u64,
    pub warnings: Vec<String>,
}

/// 已编码、可直接塞进 PDF 的图像数据。
enum Payload {
    Jpeg { data: Vec<u8>, gray: bool },
    Raw { data: Vec<u8>, gray: bool },
}

struct LoadedImage {
    path: PathBuf,
    px_w: u32,
    px_h: u32,
    payload: Payload,
}

/// 已嵌入的图片水印（同一个 XObject 在所有页面复用）。
struct LoadedWatermark {
    id: u32,
    name: &'static str,
    /// 水印尺寸（磅）
    w_pt: f32,
    h_pt: f32,
    opacity: f32,
    x_pt: f32,
    y_pt: f32,
    rotate: f32,
    tile: bool,
    gap_pt: f32,
}

pub fn convert(items: &[PathBuf], opts: &Options, out: &Path) -> Result<Report, Error> {
    if items.is_empty() {
        return Err(Error::Other("没有输入图片".into()));
    }

    let mut report = Report::default();
    let dpi = if opts.dpi > 0 { opts.dpi as f32 } else { 96.0 };

    // 1. 预加载：一次性拿到尺寸与编码结果，避免重复 IO。
    let mut loaded = Vec::with_capacity(items.len());
    for path in items {
        match load_image(path, opts) {
            Ok(img) => loaded.push(img),
            Err(e) => report.warnings.push(format!("{e}")),
        }
    }
    if loaded.is_empty() {
        return Err(Error::Other("所有图片都无法读取".into()));
    }
    report.images = loaded.len();

    // 2. 按“单页 / 双页”切分为页面组。
    let per_page = if opts.double_page { 2 } else { 1 };
    let groups: Vec<&[LoadedImage]> = loaded.chunks(per_page).collect();

    // 3. 逐个页面计算尺寸与内容。
    let mut pdf = Pdf::new();
    let catalog = pdf.reserve();
    let pages_id = pdf.reserve();

    // 水印文本按页预展开：字体子集必须一次性收集所有页面用到的字符。
    let wm_texts: Vec<String> = match &opts.watermark {
        Some(wm) => groups
            .iter()
            .enumerate()
            .map(|(i, g)| expand_watermark(wm, &g[0].path, i + 1))
            .collect(),
        None => Vec::new(),
    };

    // 嵌入 CJK 字体（Type0 / Identity-H），一次嵌入供所有页面复用。
    let wm_font = match (&opts.watermark, wm_texts.iter().any(|t| !t.is_empty())) {
        (Some(wm), true) => {
            let all: String = wm_texts.concat();
            let embedded = match wm.font_path.as_deref() {
                Some(path) if !path.is_empty() => {
                    let p = Path::new(path);
                    if !p.is_file() {
                        return Err(Error::Other(format!("字体文件不存在：{path}")));
                    }
                    font::build(&all, p, 0)
                }
                _ => {
                    let p = font::find_default_font().ok_or_else(|| {
                        Error::Other("找不到可用的中文字体，请用 --watermark-font 指定 .ttf/.ttc".into())
                    })?;
                    font::build(&all, &p, 0)
                }
            }
            .map_err(|e| Error::Other(e.to_string()))?;
            Some((font::embed(&mut pdf, &embedded), embedded))
        }
        _ => None,
    };

    let gs_id = if opts.watermark.is_some() {
        let opacity = opts
            .watermark
            .as_ref()
            .map(|w| w.opacity.clamp(0.0, 1.0))
            .unwrap_or(1.0);
        Some(pdf.dict(&format!(
            "/Type /ExtGState /ca {} /CA {}",
            pdf::num(opacity),
            pdf::num(opacity)
        )))
    } else {
        None
    };

    // 图片水印：解码一次、嵌入一个 XObject（含 alpha 的走 SMask），所有页面复用。
    let wm_image = match &opts.image_watermark {
        Some(iw) if !iw.path.trim().is_empty() => {
            let path = Path::new(iw.path.trim());
            if !path.is_file() {
                return Err(Error::Other(format!("水印图片不存在：{}", iw.path)));
            }
            let data = std::fs::read(path).map_err(|e| Error::Io {
                path: path.to_path_buf(),
                source: e,
            })?;
            let img = ImageReader::new(std::io::Cursor::new(&data))
                .with_guessed_format()
                .map_err(|e| Error::Io {
                    path: path.to_path_buf(),
                    source: e,
                })?
                .decode()
                .map_err(|e| Error::Decode {
                    path: path.to_path_buf(),
                    source: e,
                })?;
            let rgba = img.to_rgba8();
            let (w_px, h_px) = (rgba.width(), rgba.height());
            let mut rgb = Vec::with_capacity((w_px * h_px * 3) as usize);
            let mut alpha = Vec::with_capacity((w_px * h_px) as usize);
            let mut has_alpha = false;
            for p in rgba.pixels() {
                rgb.extend_from_slice(&p.0[0..3]);
                alpha.push(p.0[3]);
                if p.0[3] != 255 {
                    has_alpha = true;
                }
            }
            let id = pdf::image_xobject_rgba(
                &mut pdf,
                w_px,
                h_px,
                &rgb,
                if has_alpha { Some(&alpha) } else { None },
            );
            let w_pt = mm_to_pt(if iw.width_mm > 0.0 { iw.width_mm } else { 40.0 });
            let h_pt = w_pt * h_px as f32 / w_px as f32;
            Some(LoadedWatermark {
                id,
                name: "Wm1",
                w_pt,
                h_pt,
                opacity: iw.opacity.clamp(0.0, 1.0),
                x_pt: mm_to_pt(iw.x_mm.max(0.0)),
                y_pt: mm_to_pt(iw.y_mm.max(0.0)),
                rotate: iw.rotate_deg,
                tile: iw.tile,
                gap_pt: mm_to_pt(iw.gap_mm.max(1.0)),
            })
        }
        _ => None,
    };

    let gs_img_id = wm_image.as_ref().map(|w| {
        pdf.dict(&format!(
            "/Type /ExtGState /ca {} /CA {}",
            pdf::num(w.opacity),
            pdf::num(w.opacity)
        ))
    });

    let mut page_ids = Vec::with_capacity(groups.len());
    let mut page_titles: Vec<String> = Vec::with_capacity(groups.len());

    for group in &groups {
        // 页面尺寸
        let (page_w, page_h) = page_size_for(group, opts, dpi);

        // 边距（毫米 → 磅）
        let margin_h = mm_to_pt(opts.margin_horizontal_mm.max(0.0));
        let margin_v = mm_to_pt(opts.margin_vertical_mm.max(0.0));
        let avail_w = (page_w - margin_h * 2.0).max(1.0);
        let avail_h = (page_h - margin_v * 2.0).max(1.0);

        // 每张图的绘制矩形
        let slots = group.len() as f32;
        let mut contents = PageContent::new();
        let mut xobjects: Vec<(String, u32)> = Vec::new();

        for (slot, img) in group.iter().enumerate() {
            let slot_w = avail_w / slots;
            let slot_x = margin_h + slot_w * slot as f32;

            let mut draw_w = img.px_w as f32 / dpi * 72.0;
            let mut draw_h = img.px_h as f32 / dpi * 72.0;

            // 自动旋转：图片方向与可用区域方向不一致时转 90°。
            let rotate = if opts.fit_image && opts.auto_rotate {
                let img_landscape = draw_w > draw_h;
                let box_landscape = slot_w > avail_h;
                if img_landscape != box_landscape {
                    90.0
                } else {
                    0.0
                }
            } else {
                0.0
            };

            // 旋转后占据的外接框
            let (box_w, box_h) = if rotate > 0.0 {
                (draw_h, draw_w)
            } else {
                (draw_w, draw_h)
            };

            let scale = if opts.fit_image {
                (slot_w / box_w).min(avail_h / box_h)
            } else {
                1.0
            };
            draw_w *= scale;
            draw_h *= scale;

            let name = format!("Im{}", slot);
            let id = add_image(&mut pdf, img);
            let cx = slot_x + slot_w / 2.0;
            let cy = margin_v + avail_h / 2.0;
            contents.draw_image(&name, cx, cy, draw_w, draw_h, rotate);
            xobjects.push((name, id));
        }

        if let (Some(wm), Some((_, ef))) = (&opts.watermark, &wm_font) {
            let text = &wm_texts[page_ids.len()];
            let (hex, missing) = ef.encode(text);
            if !missing.is_empty() && report.warnings.len() < 8 {
                let chars: String = missing.iter().collect();
                report
                    .warnings
                    .push(format!("水印字符在字体中缺失，已按方框输出：{chars}"));
            }
            pdf::draw_text_cid(
                &mut contents.ops,
                "Fw1",
                &hex,
                wm.font_size,
                wm.color,
                mm_to_pt(wm.x_mm),
                mm_to_pt(wm.y_mm),
                wm.rotate_deg,
            );
        }

        // 图片水印：单次放置或按间距平铺
        if let Some(wm) = &wm_image {
            xobjects.push((wm.name.to_string(), wm.id));
            let mut y = wm.y_pt;
            'rows: loop {
                let mut x = wm.x_pt;
                loop {
                    let cx = x + wm.w_pt / 2.0;
                    let cy = y + wm.h_pt / 2.0;
                    contents.draw_image_gs("GS2", wm.name, cx, cy, wm.w_pt, wm.h_pt, wm.rotate);
                    if !wm.tile {
                        break;
                    }
                    x += wm.w_pt + wm.gap_pt;
                    if x + wm.w_pt > page_w {
                        break;
                    }
                }
                if !wm.tile {
                    break;
                }
                y += wm.h_pt + wm.gap_pt;
                if y + wm.h_pt > page_h {
                    break 'rows;
                }
            }
        }

        let content_id = pdf.stream("", contents.bytes());
        let mut res = String::from("/XObject << ");
        for (name, id) in &xobjects {
            res.push_str(&format!("/{} {} 0 R ", name, id));
        }
        res.push_str(">>");
        if let Some((id, _)) = &wm_font {
            res.push_str(&format!(" /Font << /Fw1 {} 0 R >>", id));
        }
        let mut gs_entries = String::new();
        if let Some(gs) = gs_id {
            gs_entries.push_str(&format!("/GS1 {} 0 R ", gs));
        }
        if let Some(gs) = gs_img_id {
            gs_entries.push_str(&format!("/GS2 {} 0 R ", gs));
        }
        if !gs_entries.is_empty() {
            res.push_str(&format!(" /ExtGState << {}>>", gs_entries));
        }

        let page_id = pdf.add(
            format!(
                "<< /Type /Page /Parent {} 0 R /MediaBox [0 0 {} {}] /Resources << {} >> /Contents {} 0 R >>",
                pages_id,
                pdf::num(page_w),
                pdf::num(page_h),
                res,
                content_id
            )
            .into_bytes(),
        );
        page_ids.push(page_id);
        page_titles.push(
            group[0]
                .path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("page")
                .to_string(),
        );
    }

    let kids = page_ids
        .iter()
        .map(|id| format!("{} 0 R", id))
        .collect::<Vec<_>>()
        .join(" ");
    pdf.set(
        pages_id,
        format!(
            "<< /Type /Pages /Kids [{}] /Count {} >>",
            kids,
            page_ids.len()
        )
        .into_bytes(),
    );

    // 书签：每页一条，先预留全部对象号再回填 /Prev /Next。
    let outline_id = if opts.bookmark && page_ids.len() > 1 {
        let root_id = pdf.reserve();
        let items: Vec<u32> = (0..page_ids.len()).map(|_| pdf.reserve()).collect();
        for i in 0..items.len() {
            let prev = if i == 0 {
                String::new()
            } else {
                format!(" /Prev {} 0 R", items[i - 1])
            };
            let next = if i + 1 < items.len() {
                format!(" /Next {} 0 R", items[i + 1])
            } else {
                String::new()
            };
            pdf.set(
                items[i],
                format!(
                    "<< /Title {} /Parent {} 0 R /Dest [{} 0 R /Fit]{}{} >>",
                    pdf::text_string(&page_titles[i]),
                    root_id,
                    page_ids[i],
                    prev,
                    next
                )
                .into_bytes(),
            );
        }
        pdf.set(
            root_id,
            format!(
                "<< /Type /Outlines /First {} 0 R /Last {} 0 R /Count {} >>",
                items[0],
                items[items.len() - 1],
                items.len()
            )
            .into_bytes(),
        );
        Some(root_id)
    } else {
        None
    };

    let mut info_body = String::new();
    for (key, value) in [
        ("Title", &opts.title),
        ("Subject", &opts.subject),
        ("Author", &opts.author),
        ("Creator", &opts.creator),
        ("Keywords", &opts.keywords),
    ] {
        if !value.is_empty() {
            info_body.push_str(&format!("/{} {} ", key, pdf::text_string(value)));
        }
    }
    info_body.push_str("/Producer (img2pdf-rust)");
    let info_id = pdf.dict(&info_body);

    let mut catalog_body = format!("<< /Type /Catalog /Pages {} 0 R", pages_id);
    if let Some(o) = outline_id {
        catalog_body.push_str(&format!(" /Outlines {} 0 R /PageMode /UseOutlines", o));
    }
    catalog_body.push_str(" >>");
    pdf.set(catalog, catalog_body.into_bytes());

    let bytes = pdf.finish(catalog, Some(info_id));
    write_file(out, &bytes)?;
    report.pages = page_ids.len();
    report.bytes = bytes.len() as u64;
    Ok(report)
}

fn write_file(out: &Path, bytes: &[u8]) -> Result<(), Error> {
    if let Some(parent) = out.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    let mut f = BufWriter::new(File::create(out)?);
    f.write_all(bytes)?;
    f.flush()?;
    Ok(())
}

fn add_image(pdf: &mut Pdf, img: &LoadedImage) -> u32 {
    match &img.payload {
        Payload::Jpeg { data, gray } => {
            pdf::image_xobject(pdf, img.px_w, img.px_h, *gray, Filter::Dct, data)
        }
        Payload::Raw { data, gray } => {
            pdf::image_xobject(pdf, img.px_w, img.px_h, *gray, Filter::Flate, data)
        }
    }
}

fn page_size_for(group: &[LoadedImage], opts: &Options, dpi: f32) -> (f32, f32) {
    let (mut w, mut h) = match opts.page_size.mm() {
        Some((w_mm, h_mm)) => (mm_to_pt(w_mm), mm_to_pt(h_mm)),
        None => {
            // 图片大小：以第一张图为基准
            let first = &group[0];
            (
                first.px_w as f32 / dpi * 72.0,
                first.px_h as f32 / dpi * 72.0,
            )
        }
    };
    if opts.landscape {
        std::mem::swap(&mut w, &mut h);
    }
    if opts.double_page {
        w *= 2.0;
    }
    // 兜底，避免 0 尺寸页面
    (w.max(1.0), h.max(1.0))
}

fn mm_to_pt(mm: f32) -> f32 {
    mm * 72.0 / 25.4
}

fn expand_watermark(wm: &TextWatermark, path: &Path, page_no: usize) -> String {
    if !wm.expand_variables {
        return wm.text.clone();
    }
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("");
    let mut s = wm.text.clone();
    for pat in ["%FileName%", "%FILENAME%", "%filename%", "%File%", "%FILE%", "%file%"] {
        s = s.replace(pat, stem);
    }
    let no = page_no.to_string();
    for pat in ["%Number%", "%NUMBER%", "%number%", "%Page%", "%PAGE%", "%page%"] {
        s = s.replace(pat, &no);
    }
    s
}

fn load_image(path: &Path, opts: &Options) -> Result<LoadedImage, Error> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();

    let want_resize = opts.max_width > 0 || opts.max_height > 0;
    let is_jpeg = matches!(ext.as_str(), "jpg" | "jpeg" | "jpe");

    // 一次读入字节：JPEG 直通和 EXIF 方向都要用到。
    let data = std::fs::read(path).map_err(|e| Error::Io {
        path: path.to_path_buf(),
        source: e,
    })?;
    let orientation = exif_orientation(&data);

    // JPEG 直通：不解码，直接把原始扫描数据写进 /DCTDecode。
    // 注意：带 EXIF 旋转的照片不能直通，否则图片在 PDF 里是躺着的。
    if is_jpeg && opts.encode == ImageEncode::Keep && !want_resize && orientation <= 1 {
        if let Some((w, h, comps)) = jpeg_info(&data) {
            return Ok(LoadedImage {
                path: path.to_path_buf(),
                px_w: w,
                px_h: h,
                payload: Payload::Jpeg {
                    data,
                    gray: comps == 1,
                },
            });
        }
    }

    let img = ImageReader::new(std::io::Cursor::new(&data))
        .with_guessed_format()
        .map_err(|e| Error::Io {
            path: path.to_path_buf(),
            source: e,
        })?
        .decode()
        .map_err(|e| Error::Decode {
            path: path.to_path_buf(),
            source: e,
        })?;

    let img = orient(img, orientation);
    let img = maybe_resize(img, opts);
    encode(img, path, &ext, opts)
}

/// 读取 EXIF 的 Orientation 标签（1-8）；读不到就当 1。
fn exif_orientation(data: &[u8]) -> u8 {
    let reader = exif::Reader::new();
    let exif = match reader.read_from_container(&mut std::io::Cursor::new(data)) {
        Ok(e) => e,
        Err(_) => return 1,
    };
    let field = match exif.get_field(exif::Tag::Orientation, exif::In::PRIMARY) {
        Some(f) => f,
        None => return 1,
    };
    match field.value {
        exif::Value::Short(ref v) if !v.is_empty() => v[0] as u8,
        exif::Value::Long(ref v) if !v.is_empty() => v[0] as u8,
        _ => 1,
    }
}

/// 按 EXIF Orientation 旋正/镜像图片，返回显示方向正确的图。
///
/// 1 原样、2 水平镜像、3 旋转 180°、4 垂直镜像、5 转置、6 顺时针 90°、
/// 7 反转置、8 逆时针 90°。4-8 会交换宽高。
fn orient(img: DynamicImage, o: u8) -> DynamicImage {
    if !(2..=8).contains(&o) {
        return img;
    }
    let src = img.to_rgba8();
    let (w, h) = src.dimensions();
    let swap = o >= 5;
    let (nw, nh) = if swap { (h, w) } else { (w, h) };
    let mut out = image::RgbaImage::new(nw, nh);
    for y in 0..nh {
        for x in 0..nw {
            let (sx, sy) = match o {
                2 => (w - 1 - x, y),
                3 => (w - 1 - x, h - 1 - y),
                4 => (x, h - 1 - y),
                5 => (y, x),
                6 => (y, h - 1 - x),
                7 => (w - 1 - y, h - 1 - x),
                8 => (w - 1 - y, x),
                _ => (x, y),
            };
            out.put_pixel(x, y, *src.get_pixel(sx, sy));
        }
    }
    DynamicImage::ImageRgba8(out)
}

fn maybe_resize(img: DynamicImage, opts: &Options) -> DynamicImage {
    if opts.max_width == 0 && opts.max_height == 0 {
        return img;
    }
    let (w, h) = img.dimensions();
    let max_w = if opts.max_width > 0 {
        opts.max_width as f32
    } else {
        f32::MAX
    };
    let max_h = if opts.max_height > 0 {
        opts.max_height as f32
    } else {
        f32::MAX
    };
    if w as f32 <= max_w && h as f32 <= max_h {
        return img;
    }
    let scale = (max_w / w as f32).min(max_h / h as f32);
    let nw = ((w as f32 * scale).round() as u32).max(1);
    let nh = ((h as f32 * scale).round() as u32).max(1);
    img.resize_exact(nw, nh, image::imageops::FilterType::Lanczos3)
}

fn encode(img: DynamicImage, path: &Path, ext: &str, opts: &Options) -> Result<LoadedImage, Error> {
    let (w, h) = img.dimensions();
    let encode = if opts.encode == ImageEncode::Keep {
        ImageEncode::Keep
    } else {
        opts.encode
    };

    // Keep 模式下按原扩展名决定如何落盘：JPEG → 重新压 JPEG，其余 → 无损 RGB。
    let use_jpeg = match encode {
        ImageEncode::Jpeg | ImageEncode::JpegGray => true,
        ImageEncode::Keep => matches!(ext, "jpg" | "jpeg" | "jpe"),
        _ => false,
    };

    if use_jpeg {
        let gray = encode == ImageEncode::JpegGray
            || (encode == ImageEncode::Keep && img.color().has_alpha() == false && is_gray(&img));
        let quality = opts.jpeg_quality.clamp(1, 100);
        let mut out = Vec::new();
        let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, quality);
        if gray {
            let luma = img.to_luma8();
            enc.encode(
                luma.as_raw(),
                luma.width(),
                luma.height(),
                image::ExtendedColorType::L8,
            )
            .map_err(|e| Error::Decode {
                path: path.to_path_buf(),
                source: e,
            })?;
            return Ok(LoadedImage {
                path: path.to_path_buf(),
                px_w: w,
                px_h: h,
                payload: Payload::Jpeg {
                    data: out,
                    gray: true,
                },
            });
        }
        let rgb = flatten_white(img).into_rgb8();
        enc.encode(
            rgb.as_raw(),
            rgb.width(),
            rgb.height(),
            image::ExtendedColorType::Rgb8,
        )
        .map_err(|e| Error::Decode {
            path: path.to_path_buf(),
            source: e,
        })?;
        return Ok(LoadedImage {
            path: path.to_path_buf(),
            px_w: w,
            px_h: h,
            payload: Payload::Jpeg {
                data: out,
                gray: false,
            },
        });
    }

    // 其余统一成 8bit RGB / Gray 原始像素，Flate 压缩。
    let gray = is_gray(&img);
    let mut out = Vec::new();
    let mut enc = ZlibEncoder::new(&mut out, Compression::new(6));
    if gray {
        let luma = img.to_luma8();
        enc.write_all(luma.as_raw())?;
    } else {
        let rgb = flatten_white(img).into_rgb8();
        enc.write_all(rgb.as_raw())?;
    }
    enc.finish()?;

    Ok(LoadedImage {
        path: path.to_path_buf(),
        px_w: w,
        px_h: h,
        payload: Payload::Raw {
            data: out,
            gray,
        },
    })
}

fn is_gray(img: &DynamicImage) -> bool {
    matches!(
        img.color(),
        image::ColorType::L8 | image::ColorType::L16 | image::ColorType::La8
    )
}

/// 有 alpha 时铺白底，避免 PDF 里出现“黑洞”。
fn flatten_white(img: DynamicImage) -> DynamicImage {
    if !img.color().has_alpha() {
        return img;
    }
    let rgba = img.to_rgba8();
    let (w, h) = rgba.dimensions();
    let mut rgb = image::RgbImage::new(w, h);
    for (x, y, p) in rgba.enumerate_pixels() {
        let a = p[3] as f32 / 255.0;
        let r = (p[0] as f32 * a + 255.0 * (1.0 - a)) as u8;
        let g = (p[1] as f32 * a + 255.0 * (1.0 - a)) as u8;
        let b = (p[2] as f32 * a + 255.0 * (1.0 - a)) as u8;
        rgb.put_pixel(x, y, image::Rgb([r, g, b]));
    }
    DynamicImage::ImageRgb8(rgb)
}

/// 轻量 JPEG 头解析：返回 (宽, 高, 分量数)。
fn jpeg_info(data: &[u8]) -> Option<(u32, u32, u8)> {
    if data.len() < 4 || data[0] != 0xFF || data[1] != 0xD8 {
        return None;
    }
    let mut i = 2;
    while i + 4 <= data.len() {
        if data[i] != 0xFF {
            i += 1;
            continue;
        }
        let marker = data[i + 1];
        i += 2;
        if marker == 0xD8 || marker == 0x01 || (0xD0..=0xD7).contains(&marker) {
            continue;
        }
        if i + 2 > data.len() {
            return None;
        }
        let len = u16::from_be_bytes([data[i], data[i + 1]]) as usize;
        let is_sof = matches!(marker, 0xC0..=0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF);
        if is_sof {
            if i + 7 > data.len() {
                return None;
            }
            let h = u16::from_be_bytes([data[i + 3], data[i + 4]]) as u32;
            let w = u16::from_be_bytes([data[i + 5], data[i + 6]]) as u32;
            let comps = data[i + 7];
            return Some((w, h, comps));
        }
        if len < 2 {
            return None;
        }
        i += len;
    }
    None
}
