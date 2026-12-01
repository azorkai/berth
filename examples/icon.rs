//! Writes `assets/icon.png` and `assets/icon.ico` from the same code the app paints with:
//! `cargo run --example icon`.

use std::io::Write;

fn png(size: u32) -> Vec<u8> {
    let img = image::RgbaImage::from_raw(size, size, berth::icon::rgba(size)).expect("buffer size");
    let mut out = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
        .expect("png encoding");
    out
}

fn main() -> std::io::Result<()> {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets");
    std::fs::create_dir_all(&dir)?;
    std::fs::write(dir.join("icon.png"), png(256))?;

    // ICO container with PNG-compressed images.
    let sizes = [16u32, 32, 48, 64, 128, 256];
    let images: Vec<Vec<u8>> = sizes.iter().map(|s| png(*s)).collect();
    let mut ico = Vec::new();
    ico.write_all(&[0, 0, 1, 0])?;
    ico.write_all(&(sizes.len() as u16).to_le_bytes())?;
    let mut offset = 6 + 16 * sizes.len() as u32;
    for (s, data) in sizes.iter().zip(&images) {
        let b = if *s >= 256 { 0 } else { *s as u8 };
        ico.write_all(&[b, b, 0, 0, 1, 0, 32, 0])?;
        ico.write_all(&(data.len() as u32).to_le_bytes())?;
        ico.write_all(&offset.to_le_bytes())?;
        offset += data.len() as u32;
    }
    for data in &images {
        ico.write_all(data)?;
    }
    std::fs::write(dir.join("icon.ico"), ico)?;
    println!("wrote {}", dir.display());
    Ok(())
}
