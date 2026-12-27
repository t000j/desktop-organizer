use std::{env, fs, io, path::PathBuf};

// 复用工作区与托盘的三块面板标志。为 Windows 资源和安装器生成多分辨率 32 位 ICO。
fn icon() -> Vec<u8> {
    let sizes = [16u32, 24, 32, 48, 64, 128, 256];
    let mut out = vec![0, 0, 1, 0, sizes.len() as u8, 0];
    let mut offset = 6 + 16 * sizes.len() as u32;
    for n in sizes {
        let len = 40 + n * (n * 4 + n.div_ceil(32) * 4);
        out.extend([n as u8, n as u8, 0, 0, 1, 0, 32, 0]);
        out.extend(len.to_le_bytes());
        out.extend(offset.to_le_bytes());
        offset += len;
    }
    for n in sizes {
        for v in [40, n, 2 * n, 0x00200001, 0, n * n * 4, 0, 0, 0, 0] { out.extend(v.to_le_bytes()); }
        let mut mask = vec![0u8; (n * n.div_ceil(32) * 4) as usize];
        for y in (0..n).rev() {
            for x in 0..n {
                let mut bgra = [0u32; 4];
                for sy in 0..4 {
                    for sx in 0..4 {
                        let at = |a, sub| (a as f32 + (sub as f32 + 0.5) / 4.) * 32. / n as f32;
                        let (u, v) = (at(x, sx), at(y, sy));
                        let round = |l: f32, t: f32, r: f32, b: f32, rad: f32| {
                            (u - u.clamp(l + rad, r - rad)).powi(2) + (v - v.clamp(t + rad, b - rad)).powi(2) <= rad * rad
                        };
                        if !round(0., 0., 32., 32., 8.) { continue; }
                        let f = (u + v) / 64.;
                        let color = if round(6., 6., 14., 26., 1.7) { [255, 255, 255] }
                            else if round(17., 6., 26., 14., 1.7) { [255, 225, 204] }
                            else if round(17., 17., 26., 26., 1.7) { [222, 237, 138] }
                            else { [(250. - 44. * f) as u32, (132. - 46. * f) as u32, (99. - 42. * f) as u32] };
                        for i in 0..3 { bgra[i] += color[i]; }
                        bgra[3] += 1;
                    }
                }
                let count = bgra[3];
                if count == 0 { mask[((n - y - 1) * n.div_ceil(32) * 4 + x / 8) as usize] |= 128 >> (x % 8); }
                for c in &bgra[..3] { out.push((c / count.max(1)) as u8); }
                out.push(((count * 255 + 8) / 16) as u8);
            }
        }
        out.extend(mask);
    }
    out
}

fn main() -> io::Result<()> {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=Cargo.toml");
    let path = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("desktop-organizer.ico");
    fs::write(&path, icon())?;
    let mut resource = winresource::WindowsResource::new();
    resource.set_language(0x0804).set_icon(&path.to_string_lossy()).set("CompanyName", "t000j")
        .set("ProductName", "Rust 桌面整理器").set("FileDescription", "Rust 桌面整理器")
        .set("OriginalFilename", "desktop-organizer.exe").compile_for("desktop-organizer")?;
    if env::var_os("CARGO_FEATURE_INSTALLER").is_some() {
        println!("cargo:rerun-if-changed=packaging/setup.rc");
        println!("cargo:rerun-if-changed=packaging/setup.manifest");
        println!("cargo:rerun-if-env-changed=ORGANIZER_SETUP_PAYLOAD");
        let payload = path.with_file_name("setup.bin");
        if let Some(source) = env::var_os("ORGANIZER_SETUP_PAYLOAD") {
            println!("cargo:rerun-if-changed={}", source.to_string_lossy());
            fs::copy(source, payload)?;
        } else {
            // 普通的全特性编译没有发布包，生成的向导只能提示使用 Pack.ps1。
            fs::write(payload, [])?;
        }
        resource.set("FileDescription", "安装 Rust 桌面整理器").set("OriginalFilename", "Desktop-Organizer-Setup.exe")
            .set_manifest_file("packaging/setup.manifest").add_toolkit_include(true)
            .append_rc_content(include_str!("packaging/setup.rc")).compile_for("organizer-setup")?;
    }
    Ok(())
}
