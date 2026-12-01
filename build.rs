use std::env;
use std::fs;
use std::path::PathBuf;

fn decode_b64(input: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(input.len() * 3 / 4);
    let mut buf: u32 = 0;
    let mut bits: u8 = 0;
    for b in input.bytes() {
        let val = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' | b'\r' | b'\n' | b' ' | b'\t' => continue,
            _ => continue,
        };
        buf = (buf << 6) | (val as u32);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((buf >> bits) & 0xff) as u8);
        }
    }
    out
}

fn main() {
    println!("cargo:rerun-if-changed=assets/icon_32.rgba.b64");
    println!("cargo:rerun-if-changed=assets/icon.ico.b64");

    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR not set"));

    if let Ok(rgba_b64) = fs::read_to_string("assets/icon_32.rgba.b64") {
        let bytes = decode_b64(&rgba_b64);
        fs::write(out_dir.join("icon_32.rgba"), bytes).expect("write icon_32.rgba");
    }

    #[cfg(target_os = "windows")]
    if let Ok(ico_b64) = fs::read_to_string("assets/icon.ico.b64") {
        let ico_path = out_dir.join("icon.ico");
        fs::write(&ico_path, decode_b64(&ico_b64)).expect("write icon.ico");
        let mut res = winresource::WindowsResource::new();
        res.set_icon(ico_path.to_str().unwrap());
        res.set("ProductName", "Volt");
        res.set("FileDescription", "Volt - 极速跨平台桌面工作台");
        let _ = res.compile();
    }
}
