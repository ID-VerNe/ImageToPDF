//! 把图标与版本信息写进 exe（只在 Windows + MSVC 工具链下执行）。

fn main() {
    println!("cargo:rerun-if-changed=../../assets/icon.ico");

    #[cfg(windows)]
    {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("../../assets/icon.ico");
        res.set("ProductName", "ImageToPDF");
        res.set("FileDescription", "Image to PDF (command line)");
        res.set("FileVersion", env!("CARGO_PKG_VERSION"));
        res.set("ProductVersion", env!("CARGO_PKG_VERSION"));
        res.set("OriginalFilename", "img2pdf.exe");
        if let Err(e) = res.compile() {
            println!("cargo:warning=winresource 跳过：{e}");
        }
    }
}
