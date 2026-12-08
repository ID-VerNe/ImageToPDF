#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::{Path, PathBuf};

use eframe::egui;
use img2pdf_core::options::{ImageEncode, ImageWatermark, PageSize, TextWatermark};
use img2pdf_core::{convert, scan, Options};

fn main() -> eframe::Result<()> {
    enable_dpi_awareness();
    // 支持 `img2pdf-gui.exe [--watermark 文本] [--watermark-font 路径] 图片/目录 ...`
    // 直接把文件带进界面（也方便“打开方式”）。
    let startup = parse_startup();
    let mut viewport = egui::ViewportBuilder::default()
        .with_inner_size([980.0, 660.0])
        .with_min_inner_size([760.0, 520.0])
        .with_title("图片转 PDF");
    if let Some(icon) = window_icon() {
        viewport = viewport.with_icon(icon);
    }
    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };
    eframe::run_native(
        "图片转 PDF",
        options,
        Box::new(move |cc| {
            setup_fonts(&cc.egui_ctx);
            Ok(Box::new(App::new(startup)))
        }),
    )
}

/// 解析启动参数：把 `--watermark/--watermark-font` 之外的都当作图片或目录。
fn parse_startup() -> Startup {
    let mut startup = Startup::default();
    let mut args = std::env::args_os().skip(1);
    while let Some(arg) = args.next() {
        let s = arg.to_string_lossy().to_string();
        match s.as_str() {
            "--watermark" | "-w" => {
                if let Some(v) = args.next() {
                    startup.watermark = Some(v.to_string_lossy().into_owned());
                }
            }
            "--watermark-font" => {
                if let Some(v) = args.next() {
                    startup.watermark_font = Some(v.to_string_lossy().into_owned());
                }
            }
            "--image-watermark" => {
                if let Some(v) = args.next() {
                    startup.image_watermark = Some(v.to_string_lossy().into_owned());
                }
            }
            _ if s.starts_with("--") => {}
            _ => startup.files.push(PathBuf::from(arg)),
        }
    }
    startup
}

/// 让进程按显示器 DPI 感知：否则 Windows 会把 125%/150% 缩放的窗口做位图拉伸，
/// 界面会按逻辑尺寸排版却画进更小的像素缓冲，右边被裁掉。
#[cfg(windows)]
fn enable_dpi_awareness() {
    #[link(name = "user32")]
    extern "system" {
        fn SetProcessDpiAwarenessContext(ctx: isize) -> i32;
    }
    // DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2
    const PER_MONITOR_V2: isize = -4;
    unsafe {
        SetProcessDpiAwarenessContext(PER_MONITOR_V2);
    }
}

#[cfg(not(windows))]
fn enable_dpi_awareness() {}

/// 窗口/任务栏图标：编译期嵌入 256px PNG，运行时解码成 egui 的 RGBA。
fn window_icon() -> Option<egui::IconData> {
    let bytes = include_bytes!("../../../assets/icon_256.png");
    let img = image::load_from_memory(bytes).ok()?.to_rgba8();
    Some(egui::IconData {
        rgba: img.as_raw().clone(),
        width: img.width(),
        height: img.height(),
    })
}

/// 中文字体：egui 自带字体不含 CJK，这里从系统字体目录挑一个 TTF。
fn setup_fonts(ctx: &egui::Context) {
    const CANDIDATES: &[&str] = &[
        r"C:\Windows\Fonts\Deng.ttf",
        r"C:\Windows\Fonts\simhei.ttf",
        r"C:\Windows\Fonts\simkai.ttf",
        r"C:\Windows\Fonts\simfang.ttf",
        r"C:\Windows\Fonts\msyh.ttf",
    ];
    for path in CANDIDATES {
        if let Ok(bytes) = std::fs::read(path) {
            let mut fonts = egui::FontDefinitions::default();
            fonts.font_data.insert(
                "cjk".to_owned(),
                egui::FontData::from_owned(bytes),
            );
            fonts
                .families
                .entry(egui::FontFamily::Proportional)
                .or_default()
                .insert(0, "cjk".to_owned());
            fonts
                .families
                .entry(egui::FontFamily::Monospace)
                .or_default()
                .push("cjk".to_owned());
            ctx.set_fonts(fonts);
            return;
        }
    }
    eprintln!("未找到可用的中文字体，界面可能显示为方块");
}

struct Item {
    path: PathBuf,
    size: Option<(u32, u32)>,
}

struct App {
    items: Vec<Item>,
    out: String,
    opts: Options,
    page_index: usize,
    encode_index: usize,
    watermark_on: bool,
    watermark: TextWatermark,
    wm_image_on: bool,
    wm_image: ImageWatermark,
    status: String,
    status_bad: bool,
}

/// 启动参数：图片/目录 + 可选的水印预置。
#[derive(Default)]
struct Startup {
    files: Vec<PathBuf>,
    watermark: Option<String>,
    watermark_font: Option<String>,
    image_watermark: Option<String>,
}

impl Default for App {
    fn default() -> Self {
        Self::new(Startup::default())
    }
}

impl App {
    fn new(startup: Startup) -> Self {
        let mut app = Self {
            items: Vec::new(),
            out: String::new(),
            opts: Options::default(),
            page_index: 0,
            encode_index: 0,
            watermark_on: false,
            watermark: TextWatermark::default(),
            wm_image_on: false,
            wm_image: ImageWatermark::default(),
            status: "把图片拖进来，或者点「添加图片」".into(),
            status_bad: false,
        };
        if let Some(text) = startup.watermark {
            app.watermark_on = true;
            app.watermark.text = text;
        }
        if let Some(font) = startup.watermark_font {
            app.watermark.font_path = Some(font);
        }
        if let Some(img) = startup.image_watermark {
            app.wm_image_on = true;
            app.wm_image.path = img;
        }
        if !startup.files.is_empty() {
            app.add_paths(startup.files);
        }
        app
    }
}

impl App {
    fn add_paths(&mut self, paths: Vec<PathBuf>) {
        for p in paths {
            if p.is_dir() {
                for f in scan::collect(&[p]) {
                    self.push_file(f);
                }
            } else {
                self.push_file(p);
            }
        }
        if self.out.is_empty() {
            if let Some(first) = self.items.first() {
                let stem = first
                    .path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("output");
                let parent = first.path.parent().unwrap_or(Path::new("."));
                self.out = parent.join(format!("{stem}.pdf")).display().to_string();
            }
        }
        self.status = format!("已加入 {} 张图片", self.items.len());
        self.status_bad = false;
    }

    fn push_file(&mut self, path: PathBuf) {
        if !scan::is_supported(&path) {
            return;
        }
        if self.items.iter().any(|i| i.path == path) {
            return;
        }
        let size = img2pdf_core::image_size(&path);
        self.items.push(Item { path, size });
    }

    fn build_options(&self) -> Options {
        let mut opts = self.opts.clone();
        opts.page_size = PageSize::all()[self.page_index];
        opts.encode = match self.encode_index {
            1 => ImageEncode::Jpeg,
            2 => ImageEncode::JpegGray,
            3 => ImageEncode::Png,
            4 => ImageEncode::Gif,
            5 => ImageEncode::Tiff,
            _ => ImageEncode::Keep,
        };
        opts.watermark = if self.watermark_on {
            Some(self.watermark.clone())
        } else {
            None
        };
        opts.image_watermark = if self.wm_image_on && !self.wm_image.path.trim().is_empty() {
            Some(self.wm_image.clone())
        } else {
            None
        };
        opts
    }

    fn convert(&mut self) {
        if self.items.is_empty() {
            self.status = "还没有添加图片".into();
            self.status_bad = true;
            return;
        }
        let out = PathBuf::from(self.out.trim());
        if out.as_os_str().is_empty() {
            self.status = "请先指定输出文件".into();
            self.status_bad = true;
            return;
        }
        let paths: Vec<PathBuf> = self.items.iter().map(|i| i.path.clone()).collect();
        let opts = self.build_options();
        match convert(&paths, &opts, &out) {
            Ok(r) => {
                self.status = format!(
                    "完成：{} 页，{} 张图片，{:.1} MB -> {}",
                    r.pages,
                    r.images,
                    r.bytes as f64 / 1024.0 / 1024.0,
                    out.display()
                );
                self.status_bad = false;
            }
            Err(e) => {
                self.status = format!("失败：{e}");
                self.status_bad = true;
            }
        }
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // 拖拽入窗
        let dropped: Vec<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .filter_map(|f| f.path.clone())
                .collect()
        });
        if !dropped.is_empty() {
            self.add_paths(dropped);
        }
        // Ctrl+Enter 直接开始转换
        if ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::Enter)) {
            self.convert();
        }

        egui::TopBottomPanel::top("toolbar").show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.heading("图片转 PDF");
                ui.separator();
                if ui.button("添加图片").clicked() {
                    if let Some(files) = rfd::FileDialog::new()
                        .add_filter(
                            "图片",
                            &["jpg", "jpeg", "png", "bmp", "gif", "tif", "tiff", "webp"],
                        )
                        .pick_files()
                    {
                        self.add_paths(files);
                    }
                }
                if ui.button("添加文件夹").clicked() {
                    if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                        self.add_paths(vec![dir]);
                    }
                }
                if ui.button("清空").clicked() {
                    self.items.clear();
                    self.status = "已清空".into();
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(format!("{} 张", self.items.len()));
                });
            });
        });

        egui::SidePanel::right("settings")
            .exact_width(380.0)
            .show(ctx, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    ui.add_space(4.0);
                    ui.label(egui::RichText::new("页面").strong());

                    ui.label("页面大小");
                    let full = (ui.available_width() - 8.0).max(120.0);
                    egui::ComboBox::from_id_salt("page_size")
                        .width(full)
                        .selected_text(PageSize::all()[self.page_index].label())
                        .show_ui(ui, |ui| {
                            for (i, p) in PageSize::all().iter().enumerate() {
                                ui.selectable_value(&mut self.page_index, i, p.label());
                            }
                        });

                    ui.checkbox(&mut self.opts.landscape, "横板页面");
                    ui.checkbox(&mut self.opts.double_page, "双页页面");
                    ui.checkbox(&mut self.opts.fit_image, "图片适合页面");
                    ui.checkbox(&mut self.opts.auto_rotate, "图片自动旋转");

                    ui.horizontal(|ui| {
                        ui.label("垂直边距 (mm)");
                        ui.add(egui::DragValue::new(&mut self.opts.margin_vertical_mm).speed(0.5));
                    });
                    ui.horizontal(|ui| {
                        ui.label("水平边距 (mm)");
                        ui.add(egui::DragValue::new(&mut self.opts.margin_horizontal_mm).speed(0.5));
                    });
                    ui.horizontal(|ui| {
                        ui.label("DPI (0=自动)");
                        ui.add(egui::DragValue::new(&mut self.opts.dpi).range(0..=1200));
                    });

                    ui.add_space(8.0);
                    ui.separator();
                    ui.label(egui::RichText::new("图片").strong());

                    ui.label("图片编码");
                    egui::ComboBox::from_id_salt("encode")
                        .width(full)
                        .selected_text(match self.encode_index {
                            1 => "JPEG",
                            2 => "JPEG(灰度)",
                            3 => "PNG",
                            4 => "GIF",
                            5 => "TIFF",
                            _ => "不更改图片编码",
                        })
                        .show_ui(ui, |ui| {
                            for (i, label) in [
                                "不更改图片编码",
                                "JPEG",
                                "JPEG(灰度)",
                                "PNG",
                                "GIF",
                                "TIFF",
                            ]
                            .iter()
                            .enumerate()
                            {
                                ui.selectable_value(&mut self.encode_index, i, *label);
                            }
                        });

                    ui.horizontal(|ui| {
                        ui.label("JPEG 压缩比率");
                        ui.add(egui::DragValue::new(&mut self.opts.jpeg_quality).range(1..=100));
                    });
                    ui.horizontal(|ui| {
                        ui.label("最大宽度");
                        ui.add(egui::DragValue::new(&mut self.opts.max_width).range(0..=20000));
                    });
                    ui.horizontal(|ui| {
                        ui.label("最大高度");
                        ui.add(egui::DragValue::new(&mut self.opts.max_height).range(0..=20000));
                    });

                    ui.add_space(8.0);
                    ui.separator();
                    ui.label(egui::RichText::new("PDF 属性").strong());
                    for (label, value) in [
                        ("标题", &mut self.opts.title),
                        ("主题", &mut self.opts.subject),
                        ("作者", &mut self.opts.author),
                        ("创作者", &mut self.opts.creator),
                        ("关键字", &mut self.opts.keywords),
                    ] {
                        ui.horizontal(|ui| {
                            ui.label(label);
                            ui.add(
                                egui::TextEdit::singleline(value).desired_width(150.0),
                            );
                        });
                    }

                    ui.add_space(8.0);
                    ui.separator();
                    ui.checkbox(&mut self.watermark_on, "文字水印");
                    if self.watermark_on {
                        ui.horizontal(|ui| {
                            ui.label("文本");
                            ui.add(
                                egui::TextEdit::singleline(&mut self.watermark.text)
                                    .desired_width(150.0),
                            );
                        });
                        ui.horizontal(|ui| {
                            ui.label("字号");
                            ui.add(
                                egui::DragValue::new(&mut self.watermark.font_size)
                                    .range(4.0..=200.0),
                            );
                        });
                        ui.horizontal(|ui| {
                            ui.label("字体");
                            let mut path = self.watermark.font_path.clone().unwrap_or_default();
                            let resp = ui.add(
                                egui::TextEdit::singleline(&mut path)
                                    .hint_text("自动")
                                    .desired_width(150.0),
                            );
                            if resp.changed() {
                                self.watermark.font_path = if path.trim().is_empty() {
                                    None
                                } else {
                                    Some(path)
                                };
                            }
                            if ui.button("…").clicked() {
                                if let Some(p) = rfd::FileDialog::new()
                                    .add_filter("字体", &["ttf", "ttc", "otf"])
                                    .pick_file()
                                {
                                    self.watermark.font_path =
                                        Some(p.to_string_lossy().into_owned());
                                }
                            }
                        });

                        ui.horizontal(|ui| {
                            ui.label("颜色");
                            let mut rgb = [
                                self.watermark.color.0 as f32 / 255.0,
                                self.watermark.color.1 as f32 / 255.0,
                                self.watermark.color.2 as f32 / 255.0,
                            ];
                            if ui.color_edit_button_rgb(&mut rgb).changed() {
                                self.watermark.color = (
                                    (rgb[0] * 255.0) as u8,
                                    (rgb[1] * 255.0) as u8,
                                    (rgb[2] * 255.0) as u8,
                                );
                            }
                        });
                        ui.horizontal(|ui| {
                            ui.label("不透明度");
                            ui.add(
                                egui::Slider::new(&mut self.watermark.opacity, 0.05..=1.0)
                                    .fixed_decimals(2),
                            );
                        });
                        ui.horizontal(|ui| {
                            ui.label("X (mm)");
                            ui.add(egui::DragValue::new(&mut self.watermark.x_mm).speed(0.5));
                            ui.label("Y (mm)");
                            ui.add(egui::DragValue::new(&mut self.watermark.y_mm).speed(0.5));
                        });
                        ui.label(
                            egui::RichText::new("中文会用系统字体嵌入子集，可复制可搜索")
                                .small()
                                .weak(),
                        );
                    }

                    ui.add_space(8.0);
                    ui.separator();
                    ui.checkbox(&mut self.wm_image_on, "图片水印");
                    if self.wm_image_on {
                        ui.horizontal(|ui| {
                            ui.label("图片");
                            let mut path = self.wm_image.path.clone();
                            let resp = ui.add(
                                egui::TextEdit::singleline(&mut path)
                                    .hint_text("logo.png")
                                    .desired_width(150.0),
                            );
                            if resp.changed() {
                                self.wm_image.path = path;
                            }
                            if ui.button("…").clicked() {
                                if let Some(p) = rfd::FileDialog::new()
                                    .add_filter("图片", &["png", "jpg", "jpeg", "bmp", "webp"])
                                    .pick_file()
                                {
                                    self.wm_image.path = p.to_string_lossy().into_owned();
                                }
                            }
                        });
                        ui.horizontal(|ui| {
                            ui.label("宽度 (mm)");
                            ui.add(
                                egui::DragValue::new(&mut self.wm_image.width_mm)
                                    .range(2.0..=400.0)
                                    .speed(0.5),
                            );
                            ui.label("旋转");
                            ui.add(
                                egui::DragValue::new(&mut self.wm_image.rotate_deg)
                                    .range(-180.0..=180.0)
                                    .speed(1.0),
                            );
                        });
                        ui.horizontal(|ui| {
                            ui.label("不透明度");
                            ui.add(
                                egui::Slider::new(&mut self.wm_image.opacity, 0.02..=1.0)
                                    .fixed_decimals(2),
                            );
                        });
                        ui.horizontal(|ui| {
                            ui.label("X (mm)");
                            ui.add(egui::DragValue::new(&mut self.wm_image.x_mm).speed(0.5));
                            ui.label("Y (mm)");
                            ui.add(egui::DragValue::new(&mut self.wm_image.y_mm).speed(0.5));
                        });
                        ui.horizontal(|ui| {
                            ui.checkbox(&mut self.wm_image.tile, "平铺整页");
                            if self.wm_image.tile {
                                ui.label("间距");
                                ui.add(
                                    egui::DragValue::new(&mut self.wm_image.gap_mm)
                                        .range(1.0..=200.0)
                                        .speed(0.5),
                                );
                            }
                        });
                    }

                    ui.add_space(8.0);
                    ui.separator();
                    ui.checkbox(&mut self.opts.bookmark, "生成书签（每页一条）");
                });
            });

        egui::TopBottomPanel::bottom("footer").show(ctx, |ui| {
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label("输出");
                ui.add(
                    egui::TextEdit::singleline(&mut self.out)
                        .desired_width(f32::INFINITY),
                );
                if ui.button("浏览…").clicked() {
                    if let Some(p) = rfd::FileDialog::new()
                        .add_filter("PDF", &["pdf"])
                        .save_file()
                    {
                        self.out = p.display().to_string();
                    }
                }
            });
            ui.horizontal(|ui| {
                if ui.button("开始转换").clicked() {
                    self.convert();
                }
                let color = if self.status_bad {
                    egui::Color32::from_rgb(0xC0, 0x39, 0x2B)
                } else {
                    egui::Color32::from_rgb(0x27, 0xAE, 0x60)
                };
                ui.colored_label(color, &self.status);
            });
            ui.add_space(4.0);
        });

        egui::CentralPanel::default().show(ctx, |ui| {
            if self.items.is_empty() {
                ui.centered_and_justified(|ui| {
                    ui.label("拖入图片，或使用顶部按钮添加");
                });
                return;
            }
            egui::ScrollArea::vertical().show(ui, |ui| {
                let mut remove: Option<usize> = None;
                let mut move_up: Option<usize> = None;
                let mut move_down: Option<usize> = None;

                for i in 0..self.items.len() {
                    let item = &self.items[i];
                    let name = item
                        .path
                        .file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or("?");
                    let dims = item
                        .size
                        .map(|(w, h)| format!("{w} × {h}"))
                        .unwrap_or_else(|| "读取失败".into());

                    ui.horizontal(|ui| {
                        ui.label(format!("{:>3}.", i + 1));
                        ui.label(name);
                        ui.add_space(8.0);
                        ui.label(egui::RichText::new(dims).weak().small());
                        ui.with_layout(
                            egui::Layout::right_to_left(egui::Align::Center),
                            |ui| {
                                if ui.small_button("✕").clicked() {
                                    remove = Some(i);
                                }
                                if ui.small_button("↓").clicked() && i + 1 < self.items.len() {
                                    move_down = Some(i);
                                }
                                if ui.small_button("↑").clicked() && i > 0 {
                                    move_up = Some(i);
                                }
                            },
                        );
                    });
                    ui.separator();
                }

                if let Some(i) = remove {
                    self.items.remove(i);
                }
                if let Some(i) = move_up {
                    self.items.swap(i, i - 1);
                }
                if let Some(i) = move_down {
                    self.items.swap(i, i + 1);
                }
            });
        });
    }
}




