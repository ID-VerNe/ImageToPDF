use std::path::PathBuf;

/// 页面尺寸，取值与原版设置里的“页面大小”一致。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageSize {
    /// 页面大小 = 图片大小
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
    /// 11×17 英寸
    Tabloid11x17,
}

impl PageSize {
    /// 纵向页面尺寸，单位毫米。
    pub fn mm(self) -> Option<(f32, f32)> {
        Some(match self {
            PageSize::Image => return None,
            PageSize::A1 => (594.0, 841.0),
            PageSize::A2 => (420.0, 594.0),
            PageSize::A3 => (297.0, 420.0),
            PageSize::A4 => (210.0, 297.0),
            PageSize::A5 => (148.0, 210.0),
            PageSize::A6 => (105.0, 148.0),
            PageSize::B5 => (176.0, 250.0),
            PageSize::Letter => (215.9, 279.4),
            PageSize::Legal => (215.9, 355.6),
            PageSize::Ledger => (279.4, 431.8),
            PageSize::Tabloid11x17 => (279.4, 431.8),
        })
    }

    pub fn label(self) -> &'static str {
        match self {
            PageSize::Image => "图片大小",
            PageSize::A1 => "A1",
            PageSize::A2 => "A2",
            PageSize::A3 => "A3",
            PageSize::A4 => "A4",
            PageSize::A5 => "A5",
            PageSize::A6 => "A6",
            PageSize::B5 => "B5",
            PageSize::Letter => "Letter",
            PageSize::Legal => "Legal",
            PageSize::Ledger => "Ledger",
            PageSize::Tabloid11x17 => "11×17",
        }
    }

    /// 原版注册表 `PageSize` 的取值顺序。
    pub fn from_registry_index(index: u32) -> PageSize {
        match index {
            1 => PageSize::A1,
            2 => PageSize::A2,
            3 => PageSize::A3,
            4 => PageSize::A4,
            5 => PageSize::A5,
            6 => PageSize::A6,
            7 => PageSize::B5,
            8 => PageSize::Letter,
            9 => PageSize::Legal,
            10 => PageSize::Ledger,
            11 => PageSize::Tabloid11x17,
            _ => PageSize::Image,
        }
    }

    pub fn all() -> &'static [PageSize] {
        &[
            PageSize::Image,
            PageSize::A1,
            PageSize::A2,
            PageSize::A3,
            PageSize::A4,
            PageSize::A5,
            PageSize::A6,
            PageSize::B5,
            PageSize::Letter,
            PageSize::Legal,
            PageSize::Ledger,
            PageSize::Tabloid11x17,
        ]
    }
}

/// 图片编码策略，对应原版“图片编码 / 默认编码”。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageEncode {
    /// 不更改图片编码（能直通就直通）
    Keep,
    Jpeg,
    JpegGray,
    Png,
    Gif,
    Tiff,
}

impl ImageEncode {
    pub fn label(self) -> &'static str {
        match self {
            ImageEncode::Keep => "不更改图片编码",
            ImageEncode::Jpeg => "JPEG",
            ImageEncode::JpegGray => "JPEG(灰度)",
            ImageEncode::Png => "PNG",
            ImageEncode::Gif => "GIF",
            ImageEncode::Tiff => "TIFF",
        }
    }

    /// 原版 `ImageEncode` 注册表取值。
    pub fn from_registry_index(index: u32) -> ImageEncode {
        match index {
            1 => ImageEncode::Jpeg,
            2 => ImageEncode::JpegGray,
            3 => ImageEncode::Png,
            4 => ImageEncode::Gif,
            5 => ImageEncode::Tiff,
            _ => ImageEncode::Keep,
        }
    }
}

#[derive(Debug, Clone)]
pub struct TextWatermark {
    pub text: String,
    /// 字号（磅）
    pub font_size: f32,
    /// 颜色 0-255
    pub color: (u8, u8, u8),
    /// 左下角起点，毫米
    pub x_mm: f32,
    pub y_mm: f32,
    /// 0.0-1.0
    pub opacity: f32,
    /// 逆时针旋转角度
    pub rotate_deg: f32,
    /// 是否使用 %FILENAME% / %NUMBER% 变量
    pub expand_variables: bool,
    /// 嵌入水印用的字体文件；None 表示自动挑选系统中文字体
    pub font_path: Option<String>,
}

impl Default for TextWatermark {
    fn default() -> Self {
        Self {
            text: "%FILENAME%".into(),
            font_size: 20.0,
            color: (0x80, 0x80, 0x80),
            x_mm: 10.0,
            y_mm: 10.0,
            opacity: 0.5,
            rotate_deg: 0.0,
            expand_variables: true,
            font_path: None,
        }
    }
}

/// 图片水印：一张 logo 图，可单次放置或平铺整页。
#[derive(Debug, Clone)]
pub struct ImageWatermark {
    /// 图片路径（PNG/JPG，带 alpha 的 PNG 会保留透明）
    pub path: String,
    /// 水印宽度（毫米），0 表示按页面宽度的 20% 自动
    pub width_mm: f32,
    /// 0.0-1.0
    pub opacity: f32,
    /// 左下角位置（毫米）
    pub x_mm: f32,
    pub y_mm: f32,
    /// 逆时针旋转角度
    pub rotate_deg: f32,
    /// 平铺整页
    pub tile: bool,
    /// 平铺间距（毫米）
    pub gap_mm: f32,
}

impl Default for ImageWatermark {
    fn default() -> Self {
        Self {
            path: String::new(),
            width_mm: 40.0,
            opacity: 0.3,
            x_mm: 10.0,
            y_mm: 10.0,
            rotate_deg: 0.0,
            tile: false,
            gap_mm: 10.0,
        }
    }
}

/// 转换参数，字段与原版 `dlg_settings.xml` 一一对应。
#[derive(Debug, Clone)]
pub struct Options {
    pub page_size: PageSize,
    /// 横板页面
    pub landscape: bool,
    /// 双页页面
    pub double_page: bool,
    /// 图片适合页面
    pub fit_image: bool,
    /// 图片自动旋转
    pub auto_rotate: bool,
    /// 垂直边距（上下），毫米
    pub margin_vertical_mm: f32,
    /// 水平边距（左右），毫米
    pub margin_horizontal_mm: f32,
    /// DPI，0 表示自动
    pub dpi: u32,
    /// JPEG 压缩比率 1-100
    pub jpeg_quality: u8,
    pub encode: ImageEncode,
    /// 最大宽度（像素），0 表示不限制
    pub max_width: u32,
    pub max_height: u32,

    pub title: String,
    pub subject: String,
    pub author: String,
    pub creator: String,
    pub keywords: String,

    /// 为 PDF 添加书签
    pub bookmark: bool,
    pub watermark: Option<TextWatermark>,
    pub image_watermark: Option<ImageWatermark>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            page_size: PageSize::Image,
            landscape: false,
            double_page: false,
            fit_image: true,
            auto_rotate: true,
            margin_vertical_mm: 0.0,
            margin_horizontal_mm: 0.0,
            dpi: 0,
            jpeg_quality: 90,
            encode: ImageEncode::Keep,
            max_width: 0,
            max_height: 0,
            title: String::new(),
            subject: String::new(),
            author: String::new(),
            creator: "img2pdf (Rust)".into(),
            keywords: String::new(),
            bookmark: true,
            watermark: None,
            image_watermark: None,
        }
    }
}

/// 一个待转换的输入项。
#[derive(Debug, Clone)]
pub struct InputItem {
    pub path: PathBuf,
}

