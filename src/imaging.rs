use crate::settings::Settings;
use anyhow::{Context, Result, bail, ensure};
use chrono::Local;
use image::{
    ColorType, DynamicImage as Image, GenericImage, ImageFormat, RgbImage, RgbaImage,
    codecs::jpeg::JpegEncoder, imageops::FilterType,
};
use std::{
    fs::{self, File},
    io::{BufReader, BufWriter, ErrorKind, Write},
    path::{Path, PathBuf},
};

pub const EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "tga", "bmp", "tif", "tiff", "psd"];
pub const LETTERS: [char; 4] = ['R', 'G', 'B', 'A'];
pub const SOURCES: [&str; 5] = ["灰度", "R", "G", "B", "A"];
pub type Slots = [Option<PathBuf>; 4];

pub fn stem(p: &Path) -> String {
    p.file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

pub fn channel(p: &Path) -> Option<(String, usize)> {
    let name = stem(p);
    let (base, tag) = name.rsplit_once('_')?;
    if base.is_empty() || tag.len() != 1 {
        return None;
    }
    let idx = LETTERS
        .iter()
        .position(|&c| c == tag.chars().next().unwrap().to_ascii_uppercase())?;
    Some((base.to_owned(), idx))
}

pub fn merged_target(red: &Path) -> PathBuf {
    let name = channel(red).map(|(n, _)| n).unwrap_or_else(|| stem(red));
    red.with_file_name(format!("{name}_Merged.png"))
}

pub fn supported(p: &Path) -> bool {
    p.extension()
        .and_then(|v| v.to_str())
        .is_some_and(|v| EXTENSIONS.iter().any(|e| e.eq_ignore_ascii_case(v)))
}

pub fn open_image(path: &Path) -> Result<Image> {
    if crate::psd::is_psd(path) {
        crate::psd::open(path)
    } else {
        image::open(path).with_context(|| format!("无法读取 {}", path.display()))
    }
}

fn dimensions(path: &Path) -> Result<(u32, u32)> {
    if crate::psd::is_psd(path) {
        crate::psd::dimensions(path)
    } else {
        image::image_dimensions(path).with_context(|| format!("无法读取 {}", path.display()))
    }
}

fn open(path: &Path) -> Result<Image> {
    let img = open_image(path)?;
    let c = img.color();
    ensure!(
        c.bytes_per_pixel() == c.channel_count(),
        "请使用 8 位通道图"
    );
    Ok(img)
}

fn encode(img: &Image, output: &Path, file: &mut File, mark: bool) -> Result<()> {
    let mut writer = BufWriter::new(file);
    match ImageFormat::from_path(output)? {
        ImageFormat::Jpeg => JpegEncoder::new_with_quality(&mut writer, 95).encode_image(img)?,
        ImageFormat::Png if mark => {
            let mut enc = png::Encoder::new(&mut writer, img.width(), img.height());
            enc.set_color(if img.color().has_alpha() {
                png::ColorType::Rgba
            } else {
                png::ColorType::Rgb
            });
            enc.set_depth(png::BitDepth::Eight);
            enc.add_text_chunk("ImageMergeTool".into(), "FlipG".into())?;
            let mut png = enc.write_header()?;
            png.write_image_data(img.as_bytes())?;
            png.finish()?;
        }
        fmt => img.write_to(&mut writer, fmt)?,
    }
    writer.flush()?;
    Ok(())
}

// 在目标目录完成编码，再以不覆盖的方式发布。重名时不用重复编码。
fn save(img: &Image, target: &Path, numbered: bool, mark: bool) -> Result<PathBuf> {
    let dir = target.parent().context("无效的输出路径")?;
    fs::create_dir_all(dir)?;
    let mut temp = tempfile::NamedTempFile::new_in(dir)?;
    encode(img, target, temp.as_file_mut(), mark)?;
    let mut i = u32::from(numbered);
    loop {
        let dest = if i == 0 {
            target.to_owned()
        } else {
            let ext = target.extension().context("缺少扩展名")?.to_string_lossy();
            target.with_file_name(format!("{}_{i:02}.{ext}", stem(target)))
        };
        match temp.persist_noclobber(&dest) {
            Ok(_) => return Ok(dest),
            Err(e) if e.error.kind() == ErrorKind::AlreadyExists => {
                temp = e.file;
                i += 1;
            }
            Err(e) => return Err(e.error).context("保存失败"),
        }
    }
}

pub fn stitch_target(dir: &Path, opts: &Settings) -> Result<PathBuf> {
    let name = opts.name.trim();
    ensure!(
        !name.is_empty()
            && !name.ends_with('.')
            && !name.contains(|c: char| c.is_control() || "<>:\"/\\|?*".contains(c)),
        "请输入有效的文件名"
    );
    let dir = if opts.subfolder {
        dir.join("New")
    } else {
        dir.to_owned()
    };
    let date = if opts.date {
        Local::now().format("_%y-%m-%d").to_string()
    } else {
        String::new()
    };
    let ext = if opts.format == "PNG" { "png" } else { "jpg" };
    Ok(dir.join(format!("{name}{date}.{ext}")))
}

pub fn stitch(paths: &[&Path], opts: &Settings) -> Result<PathBuf> {
    ensure!(paths.len() >= 2, "拼接至少需要两张图片");
    let target = stitch_target(paths[0].parent().context("缺少目录")?, opts)?;
    let sizes = paths
        .iter()
        .map(|p| dimensions(p))
        .collect::<Result<Vec<_>, _>>()?;
    let height = sizes.iter().map(|p| p.1).max().unwrap();
    let mut widths = vec![];
    let mut total = 0u64;
    for (w, h) in sizes {
        ensure!(w > 0 && h > 0, "无效的图片尺寸");
        let width = (w as f64 * height as f64 / h as f64)
            .round_ties_even()
            .max(1.) as u32;
        total += width as u64;
        ensure!(
            total <= 250_000_000 / height as u64,
            "拼接结果过大，请减少图片数量或降低分辨率"
        );
        widths.push(width);
    }
    let width = total as u32;
    ensure!(
        opts.format == "PNG" || width.max(height) <= 65500,
        "拼接尺寸超出 JPG 限制，请改用 PNG"
    );
    let mut result = RgbImage::new(width, height);
    let mut x = 0;
    for (p, w) in paths.iter().zip(widths) {
        let rgb = open_image(p)?.into_rgb8();
        if rgb.dimensions() == (w, height) {
            result.copy_from(&rgb, x, 0)?;
        } else {
            result.copy_from(
                &image::imageops::resize(&rgb, w, height, FilterType::Lanczos3),
                x,
                0,
            )?;
        }
        x += w;
    }
    save(&Image::ImageRgb8(result), &target, opts.index, false)
}

pub fn split(path: &Path, bands: [bool; 4], png: bool) -> Result<Vec<PathBuf>> {
    ensure!(bands.iter().any(|&b| b), "请选择要分离的通道");
    let img = open(path)?.into_rgba8();
    let ext = if png || crate::psd::is_psd(path) {
        "png"
    } else {
        path.extension()
            .and_then(|s| s.to_str())
            .context("缺少扩展名")?
    };
    let base = stem(path);
    let mut index = 0;
    let targets = loop {
        let name = if index == 0 {
            base.clone()
        } else {
            format!("{base}_{index:02}")
        };
        let paths = LETTERS.map(|ch| path.with_file_name(format!("{name}_{ch}.{ext}")));
        if !paths.iter().any(|p| p.exists()) {
            break paths;
        }
        index += 1;
    };
    let mut outputs = vec![];
    for (i, target) in targets.iter().enumerate() {
        if bands[i] {
            let gray = image::GrayImage::from_fn(img.width(), img.height(), |x, y| {
                image::Luma([img[(x, y)][i]])
            });
            outputs.push(save(&Image::ImageLuma8(gray), target, false, false)?);
        }
    }
    Ok(outputs)
}

fn sample(pixel: &image::Rgba<u8>, source: usize) -> u8 {
    if source > 0 {
        return pixel[source - 1];
    }
    // Pillow 的 L 模式采用 BT.601 亮度系数。
    ((19595 * pixel[0] as u32 + 38470 * pixel[1] as u32 + 7471 * pixel[2] as u32 + 32768) >> 16)
        as u8
}

pub fn pack(paths: &Slots, sources: [usize; 4], destination: Option<&Path>) -> Result<PathBuf> {
    for i in 0..3 {
        ensure!(paths[i].is_some(), "缺少 {} 通道", LETTERS[i]);
    }
    let mut output: Option<RgbaImage> = None;
    for (i, p) in paths.iter().enumerate() {
        let Some(path) = p else { continue };
        let img = open(path)?;
        ensure!(sources[i] < SOURCES.len(), "未知源通道");
        ensure!(
            sources[i] != 4 || img.color().has_alpha(),
            "{} 没有 Alpha 通道",
            path.display()
        );
        let pixels = img.into_rgba8();
        let result = output.get_or_insert_with(|| RgbaImage::new(pixels.width(), pixels.height()));
        ensure!(
            result.dimensions() == pixels.dimensions(),
            "{} 尺寸 {}×{}，需要 {}×{}",
            path.display(),
            pixels.width(),
            pixels.height(),
            result.width(),
            result.height()
        );
        for (dst, src) in result.pixels_mut().zip(pixels.pixels()) {
            dst[i] = sample(src, sources[i]);
        }
    }
    let target = destination
        .map(Path::to_owned)
        .unwrap_or_else(|| merged_target(paths[0].as_ref().unwrap()));
    ensure!(
        ImageFormat::from_path(&target)? == ImageFormat::Png,
        "请保存为 PNG"
    );
    let img = Image::ImageRgba8(output.unwrap());
    let img = if paths[3].is_none() {
        Image::ImageRgb8(img.into_rgb8())
    } else {
        img
    };
    save(&img, &target, false, false)
}

pub fn flip(path: &Path, opts: &Settings, from_folder: bool) -> Result<Option<PathBuf>> {
    if from_folder
        && !crate::psd::is_psd(path)
        && ImageFormat::from_path(path)? == ImageFormat::Png
    {
        let reader = png::Decoder::new(BufReader::new(File::open(path)?)).read_info()?;
        if reader
            .info()
            .uncompressed_latin1_text
            .iter()
            .any(|t| t.keyword == "ImageMergeTool" && t.text == "FlipG")
        {
            return Ok(None);
        }
    }
    let mut img = open(path)?;
    match img.color() {
        ColorType::Rgb8 => {
            for p in img.as_mut_rgb8().unwrap().pixels_mut() {
                p[1] = 255 - p[1];
            }
        }
        ColorType::Rgba8 => {
            for p in img.as_mut_rgba8().unwrap().pixels_mut() {
                p[1] = 255 - p[1];
            }
        }
        _ => bail!("需要彩色贴图"),
    }
    let dir = path.parent().context("缺少目录")?;
    let dir = if opts.flip_folder {
        dir.join("FlipG")
    } else {
        dir.to_owned()
    };
    let suffix = if opts.flip_suffix { "_FlipG" } else { "" };
    let target = dir.join(format!("{}{suffix}.png", stem(path)));
    Ok(Some(save(
        &img,
        &target,
        false,
        !opts.flip_suffix && !opts.flip_folder,
    )?))
}
