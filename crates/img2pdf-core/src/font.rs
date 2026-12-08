//! TrueType 字体嵌入：为文字水印提供中文（及任意 Unicode）支持。
//!
//! 思路：用 `ttf-parser` 读字符 → 字形映射与度量，用 `subsetter` 只保留实际
//! 用到的字形（输出体积通常几百 KB），再以 PDF `Type0 / Identity-H` +
//! `CIDFontType2`（CIDToGIDMap = Identity）的形式嵌入，并写 `ToUnicode` 便于复制检索。

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use subsetter::GlyphRemapper;
use ttf_parser::Face;

#[derive(Debug, thiserror::Error)]
pub enum FontError {
    #[error("读取字体失败 {path}：{source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("无法解析字体 {path}：{msg}")]
    Parse { path: PathBuf, msg: String },
    #[error("字体裁剪失败 {path}：{msg}")]
    Subset { path: PathBuf, msg: String },
    #[error("找不到可用的中文字体，请用 --watermark-font 指定 .ttf/.ttc")]
    NotFound,
}

/// 候选字体：优先无衬线中文字体，按“体积小、字形清楚”排序。
const CANDIDATES: &[&str] = &[
    r"C:\Windows\Fonts\Deng.ttf",
    r"C:\Windows\Fonts\simhei.ttf",
    r"C:\Windows\Fonts\msyh.ttc",
    r"C:\Windows\Fonts\simsun.ttc",
    r"C:\Windows\Fonts\simkai.ttf",
];

/// 找一个系统里能用的中文字体。
pub fn find_default_font() -> Option<PathBuf> {
    CANDIDATES
        .iter()
        .map(PathBuf::from)
        .find(|p| p.is_file())
}

/// 已嵌入 PDF 的字体：包含裁剪后的字体数据与字符→CID 映射。
pub struct EmbeddedFont {
    /// PostScript 名（ASCII，不含子集前缀）
    pub name: String,
    /// 子集前缀（6 个大写字母）
    pub subset_tag: String,
    /// 裁剪后的 TTF（若裁剪失败则为原始字体）
    pub data: Vec<u8>,
    /// 字符 → CID
    pub char_to_cid: HashMap<char, u16>,
    /// CID → Unicode（写 ToUnicode 用）
    pub cid_to_char: Vec<(u16, char)>,
    /// CID → 字宽（千分之一 em）
    pub widths: Vec<(u16, u16)>,
    pub units_per_em: u16,
    pub bbox: [f32; 4],
    pub ascent: f32,
    pub descent: f32,
    pub cap_height: f32,
    /// 是否裁剪过（未裁剪时 CID 仍是原字形 ID，同样可用 Identity）
    pub subsetted: bool,
}

impl EmbeddedFont {
    /// 把一段文本编码成 Identity-H 的十六进制串；缺字的字符落到 .notdef。
    pub fn encode(&self, text: &str) -> (String, Vec<char>) {
        let mut hex = String::with_capacity(text.len() * 4 + 2);
        let mut missing = Vec::new();
        for c in text.chars() {
            let cid = match self.char_to_cid.get(&c) {
                Some(cid) => *cid,
                None => {
                    missing.push(c);
                    0
                }
            };
            hex.push_str(&format!("{:04X}", cid));
        }
        (format!("<{}>", hex), missing)
    }

    /// `/W` 数组：`[ cid [w] cid [w] ... ]`
    fn w_array(&self) -> String {
        let mut s = String::from("[");
        for (cid, w) in &self.widths {
            s.push_str(&format!("{} [{}] ", cid, w));
        }
        s.push(']');
        s
    }

    /// 字体描述符里的 `/FontBBox`
    fn bbox_array(&self) -> String {
        format!(
            "[{} {} {} {}]",
            round(self.bbox[0]),
            round(self.bbox[1]),
            round(self.bbox[2]),
            round(self.bbox[3])
        )
    }

    fn full_name(&self) -> String {
        format!("{}+{}", self.subset_tag, self.name)
    }
}

fn round(v: f32) -> String {
    format!("{}", v.round() as i64)
}

/// 用 `ttf-parser` 的 Face 提取度量并裁剪字形。
pub fn build(text: &str, path: &Path, index: u32) -> Result<EmbeddedFont, FontError> {
    let data = std::fs::read(path).map_err(|e| FontError::Io {
        path: path.to_path_buf(),
        source: e,
    })?;
    let face = Face::parse(&data, index).map_err(|e| FontError::Parse {
        path: path.to_path_buf(),
        msg: format!("{e:?}"),
    })?;

    let upem = face.units_per_em().max(1) as f32;
    let scale = 1000.0 / upem;

    // 1. 收集需要保留的字形：0=notdef，加上文本里出现的所有字符。
    let mut chars: BTreeSet<char> = BTreeSet::new();
    for c in text.chars() {
        if !c.is_control() {
            chars.insert(c);
        }
    }

    let mut gid_of: Vec<(char, u16)> = Vec::new();
    let mut gids: BTreeSet<u16> = BTreeSet::new();
    gids.insert(0);
    for c in &chars {
        if let Some(gid) = face.glyph_index(*c) {
            let g = gid.0;
            gids.insert(g);
            gid_of.push((*c, g));
        }
    }

    // 2. 裁剪：按原字形 ID 升序重排，保证输出稳定。
    let mut mapper = GlyphRemapper::new();
    for g in gids.iter().copied() {
        mapper.remap(g);
    }
    let (subset_data, subsetted) = match subsetter::subset(&data, index, &mapper) {
        Ok(d) => (d, true),
        Err(e) => {
            // 裁剪失败时退回整字体：CID 仍等于原字形 ID，Identity 映射依然成立。
            let _ = e;
            (data.clone(), false)
        }
    };

    // 3. 字符 → CID（新字形号）
    let mut char_to_cid = HashMap::new();
    let mut cid_to_char: Vec<(u16, char)> = Vec::new();
    for (c, old_gid) in &gid_of {
        let cid = if subsetted {
            mapper.get(*old_gid).unwrap_or(0)
        } else {
            *old_gid
        };
        char_to_cid.insert(*c, cid);
        cid_to_char.push((cid, *c));
    }
    cid_to_char.sort_by_key(|(cid, _)| *cid);

    // 4. 字宽表（按 CID 排序去重）
    let mut widths: Vec<(u16, u16)> = Vec::new();
    for (c, old_gid) in &gid_of {
        let cid = *char_to_cid.get(c).unwrap_or(&0);
        let adv = face.glyph_hor_advance(ttf_parser::GlyphId(*old_gid)).unwrap_or(0) as f32;
        widths.push((cid, (adv * scale).round() as u16));
    }
    widths.sort();
    widths.dedup_by_key(|(cid, _)| *cid);

    // 5. 度量
    let rect = face.global_bounding_box();
    let bbox = [
        rect.x_min as f32 * scale,
        rect.y_min as f32 * scale,
        rect.x_max as f32 * scale,
        rect.y_max as f32 * scale,
    ];
    let ascent = face.ascender() as f32 * scale;
    let descent = face.descender() as f32 * scale;
    let cap_height = face
        .capital_height()
        .map(|v| v as f32 * scale)
        .unwrap_or(ascent * 0.7);

    // 6. PostScript 名：取 name 表 nameID=6，取不到就用文件名
    let name = postscript_name(&face).unwrap_or_else(|| {
        path.file_stem()
            .and_then(|s| s.to_str())
            .map(sanitize_name)
            .unwrap_or_else(|| "CJKFont".into())
    });

    let subset_tag = subset_tag(&name, text, &chars);

    Ok(EmbeddedFont {
        name,
        subset_tag,
        data: subset_data,
        char_to_cid,
        cid_to_char,
        widths,
        units_per_em: face.units_per_em(),
        bbox,
        ascent,
        descent,
        cap_height,
        subsetted,
    })
}

fn postscript_name(face: &Face) -> Option<String> {
    for name in face.names() {
        if name.name_id == ttf_parser::name_id::POST_SCRIPT_NAME {
            let raw = name.name;
            let s = if name.is_unicode() {
                decode_utf16be(raw)
            } else {
                String::from_utf8_lossy(raw).into_owned()
            };
            let s = sanitize_name(&s);
            if !s.is_empty() {
                return Some(s);
            }
        }
    }
    None
}

fn decode_utf16be(bytes: &[u8]) -> String {
    let mut out = String::new();
    let mut i = 0;
    while i + 1 < bytes.len() {
        let u = u16::from_be_bytes([bytes[i], bytes[i + 1]]);
        if let Some(c) = char::from_u32(u as u32) {
            out.push(c);
        }
        i += 2;
    }
    out
}

/// PDF 名称里只允许 ASCII 字母数字和 `-`，其余替换成 `_`。
fn sanitize_name(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
            out.push(c);
        } else if !c.is_whitespace() {
            out.push('_');
        }
    }
    out
}

/// 6 位子集前缀，由字体名 + 文本内容确定（同样的输入得到同样的 PDF）。
fn subset_tag(name: &str, text: &str, chars: &BTreeSet<char>) -> String {
    let mut h: u64 = 0xcbf29ce484222325;
    let mut mix = |bytes: &[u8]| {
        for b in bytes {
            h ^= *b as u64;
            h = h.wrapping_mul(0x100000001b3);
        }
    };
    mix(name.as_bytes());
    mix(text.as_bytes());
    for c in chars {
        mix(&[*c as u32 as u8]);
    }
    let mut tag = String::with_capacity(6);
    for i in 0..6 {
        let v = (h >> (i * 8)) & 0xFF;
        tag.push((b'A' + (v % 26) as u8) as char);
    }
    tag
}

/// 嵌入一个 Type0 字体（含 CIDFont、FontDescriptor、FontFile2、ToUnicode），返回对象号。
pub fn embed(pdf: &mut crate::pdf::Pdf, font: &EmbeddedFont) -> u32 {
    let file_id = pdf.stream(
        &format!("/Length1 {} /Filter /FlateDecode", font.data.len()),
        &deflate(&font.data),
    );

    let descriptor_id = pdf.dict(&format!(
        "/Type /FontDescriptor /FontName /{} /Flags 4 /FontBBox {} /ItalicAngle 0 /Ascent {} /Descent {} /CapHeight {} /StemV 80 /FontFile2 {} 0 R",
        font.full_name(),
        font.bbox_array(),
        round(font.ascent),
        round(font.descent),
        round(font.cap_height),
        file_id
    ));

    let cid_font_id = pdf.dict(&format!(
        "/Type /Font /Subtype /CIDFontType2 /BaseFont /{} /CIDSystemInfo << /Registry (Adobe) /Ordering (Identity) /Supplement 0 >> /FontDescriptor {} 0 R /DW 1000 /W {} /CIDToGIDMap /Identity",
        font.full_name(),
        descriptor_id,
        font.w_array()
    ));

    let to_unicode_id = pdf.stream("", to_unicode_cmap(font).as_bytes());

    pdf.dict(&format!(
        "/Type /Font /Subtype /Type0 /BaseFont /{} /Encoding /Identity-H /DescendantFonts [{} 0 R] /ToUnicode {} 0 R",
        font.full_name(),
        cid_font_id,
        to_unicode_id
    ))
}

fn deflate(data: &[u8]) -> Vec<u8> {
    use flate2::{write::ZlibEncoder, Compression};
    use std::io::Write;
    let mut out = Vec::new();
    let mut enc = ZlibEncoder::new(&mut out, Compression::new(6));
    enc.write_all(data).ok();
    enc.finish().ok();
    out
}

fn to_unicode_cmap(font: &EmbeddedFont) -> String {
    let mut s = String::new();
    s.push_str(
        "/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n\
         /CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n\
         /CMapName /Adobe-Identity-UCS def\n/CMapType 2 def\n\
         1 begincodespacerange\n<0000> <FFFF>\nendcodespacerange\n",
    );
    // bfchar 每组最多 100 条（PDF 规范限制）
    for chunk in font.cid_to_char.chunks(100) {
        s.push_str(&format!("{} beginbfchar\n", chunk.len()));
        for (cid, c) in chunk {
            let u = *c as u32;
            if u <= 0xFFFF {
                s.push_str(&format!("<{:04X}> <{:04X}>\n", cid, u));
            } else {
                let v = u - 0x10000;
                let hi = 0xD800 + (v >> 10);
                let lo = 0xDC00 + (v & 0x3FF);
                s.push_str(&format!("<{:04X}> <{:04X}{:04X}>\n", cid, hi, lo));
            }
        }
        s.push_str("endbfchar\n");
    }
    s.push_str("endcmap\nCMapName currentdict /CMap defineresource pop\nend\nend\n");
    s
}

/// 找到字体并嵌入；`path` 为 None 时按候选列表自动选。
pub fn embed_auto(
    pdf: &mut crate::pdf::Pdf,
    text: &str,
    path: Option<&Path>,
) -> Result<(u32, EmbeddedFont), FontError> {
    let chosen = match path {
        Some(p) => p.to_path_buf(),
        None => find_default_font().ok_or(FontError::NotFound)?,
    };
    let font = build(text, &chosen, 0)?;
    let id = embed(pdf, &font);
    Ok((id, font))
}
