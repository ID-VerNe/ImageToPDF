//! 探测原版 DLL 的对象模型，验证“Rust 能不能直接把它拉起来”。
//!
//! 只在 32 位进程里有效；64 位下会直接给出提示。

use img2pdf_legacy::{string_id, Probe};

fn main() {
    println!("== Image2PDF.dll ABI probe ==");
    println!("进程位数: {}", std::mem::size_of::<usize>() * 8);

    let mut probe = match Probe::load(None) {
        Ok(p) => p,
        Err(e) => {
            println!("无法加载: {e}");
            println!("提示：用 `rustup target add i686-pc-windows-msvc` 后");
            println!("      `cargo run -p img2pdf-legacy --target i686-pc-windows-msvc --bin legacy-probe`");
            return;
        }
    };
    println!("DLL 已加载");

    for t in 0..5 {
        match probe.create(t) {
            Ok(()) => println!("CreateObject({t}) -> OK"),
            Err(e) => println!("CreateObject({t}) -> {e}"),
        }
    }

    match probe.settings() {
        Ok(_) => {
            println!("IImage2PDF::GetSettings() -> OK");
            println!("  Title    = {:?}", probe.get_string(string_id::TITLE));
            println!("  Subject  = {:?}", probe.get_string(string_id::SUBJECT));
            println!("  Author   = {:?}", probe.get_string(string_id::AUTHOR));
            println!("  Creator  = {:?}", probe.get_string(string_id::CREATOR));
            println!("  Keywords = {:?}", probe.get_string(string_id::KEYWORDS));
        }
        Err(e) => println!("GetSettings 失败: {e}"),
    }

    for name in ["a.jpg", "a.png", "a.webp", "a.txt"] {
        println!("IsSupported({name}) = {}", probe.is_supported(name));
    }
}
