//! 极简 PDF 1.7 写入器：只做本工具需要的事情（页面、图像 XObject、文字、书签、元信息）。

/// PDF 数字格式化（固定三位小数，避免科学计数法与本地化差异）。
pub fn num(v: f32) -> String {
    let mut s = format!("{:.3}", v);
    if s.contains('.') {
        while s.ends_with('0') {
            s.pop();
        }
        if s.ends_with('.') {
            s.pop();
        }
    }
    if s.is_empty() {
        s.push('0');
    }
    s
}

/// PDF 文本串：纯 ASCII 用字面量，含非 ASCII 用 UTF-16BE 十六进制串（PDF 1.7 允许）。
pub fn text_string(s: &str) -> String {
    if s.is_ascii() {
        format!("({})", escape_text(s))
    } else {
        let mut out = String::from("<FEFF");
        for c in s.chars() {
            let u = c as u32;
            if u <= 0xFFFF {
                out.push_str(&format!("{:04X}", u));
            } else {
                // 基本多文种平面之外：拆成代理对
                let v = u - 0x10000;
                let hi = 0xD800 + (v >> 10);
                let lo = 0xDC00 + (v & 0x3FF);
                out.push_str(&format!("{:04X}{:04X}", hi, lo));
            }
        }
        out.push('>');
        out
    }
}

/// 转义 PDF 字面字符串里的 `\`、`(`、`)` 与非 ASCII。
pub fn escape_text(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '(' | ')' | '\\' => {
                out.push('\\');
                out.push(c);
            }
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            c if (c as u32) < 32 => out.push(' '),
            c if c.is_ascii() => out.push(c),
            // Type1 内置字体不含中文，这里退化成问号，避免生成非法 PDF。
            _ => out.push('?'),
        }
    }
    out
}

pub struct Pdf {
    objects: Vec<Option<Vec<u8>>>,
}

impl Default for Pdf {
    fn default() -> Self {
        Self::new()
    }
}

impl Pdf {
    pub fn new() -> Self {
        Self {
            objects: Vec::new(),
        }
    }

    /// 预留一个对象号，稍后再填充内容。
    pub fn reserve(&mut self) -> u32 {
        self.objects.push(None);
        self.objects.len() as u32
    }

    pub fn set(&mut self, id: u32, body: Vec<u8>) {
        self.objects[(id - 1) as usize] = Some(body);
    }

    pub fn add(&mut self, body: Vec<u8>) -> u32 {
        let id = self.reserve();
        self.set(id, body);
        id
    }

    /// 普通字典对象。
    pub fn dict(&mut self, body: &str) -> u32 {
        self.add(format!("<< {} >>", body).into_bytes())
    }

    /// 流对象；`extra` 是附加在字典里的键值对。
    pub fn stream(&mut self, extra: &str, data: &[u8]) -> u32 {
        let mut body = Vec::new();
        body.extend_from_slice(
            format!("<< /Length {} {}>>\nstream\n", data.len(), extra).as_bytes(),
        );
        body.extend_from_slice(data);
        body.extend_from_slice(b"\nendstream");
        self.add(body)
    }

    /// 输出完整文件。`root` 必须是 Catalog 对象号。
    pub fn finish(self, root: u32, info: Option<u32>) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(b"%PDF-1.7\n%\xE2\xE3\xCF\xD3\n");

        let mut offsets = Vec::with_capacity(self.objects.len());
        for (i, obj) in self.objects.iter().enumerate() {
            offsets.push(out.len() as u64);
            let body = obj
                .as_ref()
                .expect("PDF 对象未填充：预留号必须在使用前 set()");
            out.extend_from_slice(format!("{} 0 obj\n", i + 1).as_bytes());
            out.extend_from_slice(body);
            out.extend_from_slice(b"\nendobj\n");
        }

        let xref_pos = out.len() as u64;
        out.extend_from_slice(format!("xref\n0 {}\n", self.objects.len() + 1).as_bytes());
        out.extend_from_slice(b"0000000000 65535 f \n");
        for off in &offsets {
            out.extend_from_slice(format!("{:010} 00000 n \n", off).as_bytes());
        }

        let info_part = match info {
            Some(id) => format!(" /Info {} 0 R", id),
            None => String::new(),
        };
        out.extend_from_slice(
            format!(
                "trailer\n<< /Size {} /Root {} 0 R{} >>\nstartxref\n{}\n%%EOF\n",
                self.objects.len() + 1,
                root,
                info_part,
                xref_pos
            )
            .as_bytes(),
        );
        out
    }
}

/// `/Filter` 选择。
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Filter {
    Dct,
    Flate,
}

impl Filter {
    fn name(self) -> &'static str {
        match self {
            Filter::Dct => "/DCTDecode",
            Filter::Flate => "/FlateDecode",
        }
    }
}

/// 写入一个图像 XObject，返回对象号。
pub fn image_xobject(
    pdf: &mut Pdf,
    width: u32,
    height: u32,
    gray: bool,
    filter: Filter,
    data: &[u8],
) -> u32 {
    let cs = if gray { "/DeviceGray" } else { "/DeviceRGB" };
    let extra = format!(
        "/Type /XObject /Subtype /Image /Width {} /Height {} /ColorSpace {} /BitsPerComponent 8 /Filter {} ",
        width,
        height,
        cs,
        filter.name()
    );
    pdf.stream(&extra, data)
}

/// 写入一个带可选 alpha 通道的 RGB 图像 XObject（alpha 走 `/SMask`），返回对象号。
/// `rgb` 与 `alpha` 必须是未压缩的 8bit 数据，这里负责 Flate 压缩。
pub fn image_xobject_rgba(
    pdf: &mut Pdf,
    width: u32,
    height: u32,
    rgb: &[u8],
    alpha: Option<&[u8]>,
) -> u32 {
    let smask_id = alpha.map(|a| {
        let extra = format!(
            "/Type /XObject /Subtype /Image /Width {} /Height {} /ColorSpace /DeviceGray /BitsPerComponent 8 /Filter /FlateDecode",
            width, height
        );
        let data = deflate(a);
        pdf.stream(&extra, &data)
    });
    let mut extra = format!(
        "/Type /XObject /Subtype /Image /Width {} /Height {} /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /FlateDecode",
        width, height
    );
    if let Some(id) = smask_id {
        extra.push_str(&format!(" /SMask {} 0 R", id));
    }
    let data = deflate(rgb);
    pdf.stream(&extra, &data)
}

/// zlib 压缩（PDF 的 FlateDecode 要求 zlib 包装）。
pub fn deflate(data: &[u8]) -> Vec<u8> {
    use flate2::write::ZlibEncoder;
    use flate2::Compression;
    use std::io::Write;
    let mut out = Vec::with_capacity(data.len() / 2 + 16);
    let mut enc = ZlibEncoder::new(&mut out, Compression::new(6));
    enc.write_all(data).ok();
    enc.finish().ok();
    out
}

/// 构造一页的 Content 流：把图像按 `cm` 变换后绘制，可选叠加文字水印。
pub struct PageContent {
    pub ops: Vec<u8>,
}

impl PageContent {
    pub fn new() -> Self {
        Self { ops: Vec::new() }
    }

    /// 以 (cx, cy) 为中心绘制图像；`w/h` 是旋转前的尺寸，`rotate` 为逆时针角度。
    pub fn draw_image(
        &mut self,
        name: &str,
        cx: f32,
        cy: f32,
        w: f32,
        h: f32,
        rotate: f32,
    ) {
        let rad = rotate.to_radians();
        let (sin, cos) = (rad.sin(), rad.cos());
        let (a, b, c, d) = (w * cos, w * sin, -h * sin, h * cos);
        // 平移量：把旋转后的矩形中心对齐到 (cx, cy)。
        let e = cx - (a + c) / 2.0;
        let f = cy - (b + d) / 2.0;
        self.ops.extend_from_slice(
            format!(
                "q\n{} {} {} {} {} {} cm\n/{} Do\nQ\n",
                num(a),
                num(b),
                num(c),
                num(d),
                num(e),
                num(f),
                name
            )
            .as_bytes(),
        );
    }

    /// 带透明度的图像绘制（水印用）：`gs` 是 ExtGState 资源名。
    pub fn draw_image_gs(
        &mut self,
        gs: &str,
        name: &str,
        cx: f32,
        cy: f32,
        w: f32,
        h: f32,
        rotate: f32,
    ) {
        let rad = rotate.to_radians();
        let (sin, cos) = (rad.sin(), rad.cos());
        let (a, b, c, d) = (w * cos, w * sin, -h * sin, h * cos);
        let e = cx - (a + c) / 2.0;
        let f = cy - (b + d) / 2.0;
        self.ops.extend_from_slice(
            format!(
                "q\n/{} gs\n{} {} {} {} {} {} cm\n/{} Do\nQ\n",
                gs,
                num(a),
                num(b),
                num(c),
                num(d),
                num(e),
                num(f),
                name
            )
            .as_bytes(),
        );
    }

    /// 文字水印（Helvetica，仅 ASCII；坐标单位磅，原点左下角）。
    pub fn draw_text(
        &mut self,
        font: &str,
        text: &str,
        size: f32,
        color: (u8, u8, u8),
        x: f32,
        y: f32,
        opacity: f32,
        rotate: f32,
    ) {
        let r = color.0 as f32 / 255.0;
        let g = color.1 as f32 / 255.0;
        let b = color.2 as f32 / 255.0;
        let rad = rotate.to_radians();
        let (sin, cos) = (rad.sin(), rad.cos());
        self.ops.extend_from_slice(
            format!(
                "q\n/GS1 gs\nBT\n/{} {} Tf\n{} {} {} rg\n{} {} {} {} {} {} Tm\n({}) Tj\nET\nQ\n",
                font,
                num(size),
                num(r),
                num(g),
                num(b),
                num(cos),
                num(sin),
                num(-sin),
                num(cos),
                num(x),
                num(y),
                escape_text(text),
            )
            .as_bytes(),
        );
        let _ = opacity;
    }

    pub fn bytes(&self) -> &[u8] {
        &self.ops
    }
}

/// 用嵌入的 Type0 字体（Identity-H）绘制一行文字；`hex` 已经是 `<...>` 形式的 CID 串。
pub fn draw_text_cid(
    ops: &mut Vec<u8>,
    font: &str,
    hex: &str,
    size: f32,
    color: (u8, u8, u8),
    x: f32,
    y: f32,
    rotate: f32,
) {
    let (r, g, b) = (
        color.0 as f32 / 255.0,
        color.1 as f32 / 255.0,
        color.2 as f32 / 255.0,
    );
    let rad = rotate.to_radians();
    let (sin, cos) = (rad.sin(), rad.cos());
    ops.extend_from_slice(
        format!(
            "q\n/GS1 gs\nBT\n/{} {} Tf\n{} {} {} rg\n{} {} {} {} {} {} Tm\n{} Tj\nET\nQ\n",
            font,
            num(size),
            num(r),
            num(g),
            num(b),
            num(cos),
            num(sin),
            num(-sin),
            num(cos),
            num(x),
            num(y),
            hex,
        )
        .as_bytes(),
    );
}

impl Default for PageContent {
    fn default() -> Self {
        Self::new()
    }
}
