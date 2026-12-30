use crate::{
    batch::{self, Job},
    imaging::{self, Slots},
    settings::{Settings, Tool},
};
use image::{ImageBuffer, Rgb, RgbImage, Rgba, RgbaImage};
use std::{
    fs,
    path::{Path, PathBuf},
};
use tempfile::tempdir;

fn job(tool: Tool, paths: Vec<PathBuf>) -> Job {
    let (assets, errors) = batch::collect(paths, tool);
    assert!(errors.is_empty(), "{errors:?}");
    Job {
        opts: Settings {
            tool: tool as usize,
            ..Default::default()
        },
        assets,
        bands: [true; 4],
        manual: None,
    }
}
fn rgba(p: &Path) -> RgbaImage {
    let im = RgbaImage::from_fn(16, 16, |x, y| {
        let v = (16 * y + x) as u8;
        Rgba([v / 2, v, 197, 255 - v])
    });
    im.save(p).unwrap();
    im
}
fn rgb(p: &Path, value: u8) {
    RgbImage::from_pixel(2, 3, Rgb([value, 100, 205]))
        .save(p)
        .unwrap();
}

#[test]
fn flip_all_values_and_options() {
    let dir = tempdir().unwrap();
    let original = dir.path().join("贴图.png");
    let img = rgba(&original);
    let initial = fs::read(&original).unwrap();
    for (flip_suffix, flip_folder, out) in [
        (true, false, "贴图_FlipG.png"),
        (true, true, "FlipG/贴图_FlipG.png"),
        (false, true, "FlipG/贴图.png"),
        (false, false, "贴图_01.png"),
    ] {
        let opts = Settings {
            flip_suffix,
            flip_folder,
            ..Settings::default()
        };
        let dest = imaging::flip(&original, &opts, false).unwrap().unwrap();
        assert_eq!(dest, dir.path().join(out));
        let actual = image::open(dest).unwrap().into_rgba8();
        for (&Rgba([r, g, b, a]), pix) in img.pixels().zip(actual.pixels()) {
            assert_eq!(pix.0, [r, 255 - g, b, a]);
        }
        assert_eq!(fs::read(&original).unwrap(), initial);
    }
    let again = job(Tool::Flip, vec![dir.path().to_owned()]).run(|_, _| {});
    assert_eq!(again.outputs.len(), 1, "{:?}", again.errors);
    let restored = imaging::flip(&dir.path().join("贴图_01.png"), &Settings::default(), false)
        .unwrap()
        .unwrap();
    assert_eq!(image::open(restored).unwrap().into_rgba8(), img);
}

#[test]
fn split_pack_roundtrip_and_group_numbers() {
    let d = tempdir().unwrap();
    let p = d.path().join("材质_01.png");
    let original = rgba(&p);
    for _ in 0..2 {
        let report = job(Tool::Split, vec![d.path().to_owned()]).run(|_, _| {});
        assert_eq!(report.outputs.len(), 4, "{:?}", report.errors);
    }
    let result = job(
        Tool::Pack,
        vec![d.path().to_owned(), d.path().join("材质_01_B.png")],
    )
    .run(|_, _| {});
    assert_eq!(result.outputs.len(), 2, "{:?}", result.errors);
    for path in result.outputs {
        assert_eq!(image::open(path).unwrap().to_rgba8(), original);
    }
}

#[test]
fn manual_extract_missing_and_dimension_check() {
    let d = tempdir().unwrap();
    let p = d.path().join("input.png");
    let original = rgba(&p);
    let mut channels: Slots = [Some(p.clone()), Some(p.clone()), Some(p.clone()), None];
    let output = imaging::pack(&channels, [4, 3, 1, 0], Some(&p)).unwrap();
    assert_eq!(output, d.path().join("input_01.png"));
    let img = image::open(output).unwrap();
    assert_eq!(img.color(), image::ColorType::Rgb8);
    assert_eq!(img.to_rgb8()[(0, 0)].0, [255, 197, 0]);
    assert_eq!(image::open(&p).unwrap().into_rgba8(), original);
    let small = d.path().join("small.bmp");
    rgb(&small, 42);
    channels[1] = Some(small);
    assert!(imaging::pack(&channels, [0; 4], None).is_err());
    channels[1] = None;
    assert!(imaging::pack(&channels, [0; 4], None).is_err());
}

#[test]
fn batch_isolates_duplicates_and_incomplete_groups() {
    let d = tempdir().unwrap();
    let paths = ["A", "B", "C", "D"].map(|s| d.path().join(s));
    for (i, folder) in paths.iter().enumerate() {
        fs::create_dir(folder).unwrap();
        for (c, v) in [("b", 52), ("G", 86), ("R", 131)] {
            if (i == 0 && c == "R") || (i == 1 && c == "G") {
                continue;
            }
            image::GrayImage::from_pixel(3, 5, image::Luma([v]))
                .save(folder.join(format!("Brick_{c}.png")))
                .unwrap();
        }
        if i == 2 {
            rgb(&folder.join("Brick_R.tga"), 5);
        }
    }
    let report = job(Tool::Pack, paths.to_vec()).run(|_, _| {});
    assert_eq!(report.errors.len(), 3);
    assert_eq!(report.outputs, vec![paths[3].join("Brick_Merged.png")]);
    assert_eq!(
        image::open(&report.outputs[0]).unwrap().to_rgb8()[(1, 1)].0,
        [131, 86, 52]
    );
}

#[test]
fn stitch_fit_to_height_and_keep_original() {
    let dir = tempdir().unwrap();
    let a = dir.path().join("x.png");
    let b = dir.path().join("y.png");
    rgb(&a, 15);
    RgbImage::from_pixel(3, 6, Rgb([255, 10, 0]))
        .save(&b)
        .unwrap();
    let opts = Settings {
        index: false,
        date: false,
        subfolder: false,
        name: "x".into(),
        format: "PNG".into(),
        ..Default::default()
    };
    let out = imaging::stitch(&[&a, &b], &opts).unwrap();
    assert_eq!(out, dir.path().join("x_01.png"));
    let image = image::open(&out).unwrap().into_rgb8();
    assert_eq!(image.dimensions(), (7, 6));
    assert_eq!(image[(3, 4)][0], 15);
    assert_eq!(image[(4, 4)][0], 255);
    assert_eq!(image::image_dimensions(&a).unwrap(), (2, 3));
}

#[test]
fn stitch_directory_order_and_delete_only_success() {
    let d = tempdir().unwrap();
    let good = d.path().join("a");
    let bad = d.path().join("b");
    for f in [&good, &bad] {
        fs::create_dir(f).unwrap();
        rgb(&f.join("图2.png"), 1);
        rgb(&f.join("图10.png"), 2);
    }
    fs::write(bad.join("图10.png"), b"bad image").unwrap();
    fs::write(good.join("readme.txt"), "notes").unwrap();
    let mut batch = job(Tool::Stitch, vec![good.clone(), bad.clone()]);
    assert_eq!(batch.assets[0].path, good.join("图2.png"));
    batch.opts.delete_originals = true;
    batch.opts.date = false;
    let report = batch.run(|_, _| {});
    assert_eq!(report.outputs, vec![good.join("New/New_01.jpg")]);
    assert_eq!(report.errors.len(), 1);
    assert!(bad.join("图2.png").is_file() && bad.join("图10.png").is_file());
    assert!(!good.join("图2.png").exists());
    assert!(good.join("readme.txt").exists());
}

#[test]
fn compatible_formats_and_high_depth() {
    let d = tempdir().unwrap();
    assert!(imaging::EXTENSIONS.contains(&"psd"));
    assert!(imaging::supported(Path::new("a.psd")));
    assert!(imaging::supported(Path::new("A.PSD")));
    for ext in ["png", "jpg", "jpeg", "tga", "bmp", "tif", "tiff"] {
        let p = d.path().join(format!("test_{ext}.{ext}"));
        rgb(&p, 27);
        let out = imaging::split(&p, [true, false, true, false], false).unwrap();
        assert_eq!(image::image_dimensions(&out[0]).unwrap(), (2, 3));
        assert_eq!(out.len(), 2);
        let src = image::open(&p).unwrap().into_rgb8();
        let flipped = imaging::flip(&p, &Settings::default(), false)
            .unwrap()
            .unwrap();
        let mut pixel = src[(1, 2)].0;
        pixel[1] = 255 - pixel[1];
        assert_eq!(image::open(flipped).unwrap().to_rgb8()[(1, 2)].0, pixel);
    }
    let deep = d.path().join("deep.png");
    ImageBuffer::from_pixel(1, 1, Rgb([128u16, 4000, 6700]))
        .save(&deep)
        .unwrap();
    assert!(imaging::flip(&deep, &Settings::default(), false).is_err());
}

#[test]
fn preferences_do_not_overwrite_legacy_settings() {
    let d = tempdir().unwrap();
    let p = d.path().join("LS图像小工具.json");
    let before = r#"{"tool":2,"name":"示例","flip_suffix":false,"pinned":true}"#;
    fs::write(&p, before).unwrap();
    let mut opts = Settings::load(d.path());
    assert_eq!(opts.mode(), Tool::Flip);
    assert!(opts.pinned && !opts.flip_suffix);
    opts.name = "New2".into();
    opts.save(d.path()).unwrap();
    assert_eq!(Settings::load(d.path()).name, "New2");
    assert_eq!(fs::read_to_string(p).unwrap(), before);
}

// Reference values are decoded pixels. The test also checks that the saved
// PNGs have the right color type instead of comparing compressed bytes.
#[test]
fn png_channels_and_grayscale_match_reference_pixels() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("材质.png");
    let pixels = [
        [255, 0, 0, 0],
        [0, 255, 0, 64],
        [0, 0, 255, 128],
        [255, 255, 255, 255],
    ];
    let original = RgbaImage::from_fn(4, 1, |x, _| Rgba(pixels[x as usize]));
    original.save(&path).unwrap();
    let bands = imaging::split(&path, [true; 4], true).unwrap();
    assert_eq!(bands.len(), 4);
    for (i, p) in bands.iter().enumerate() {
        let band = image::open(p).unwrap();
        assert_eq!(band.color(), image::ColorType::L8);
        assert_eq!(band.as_bytes(), &pixels.map(|p| p[i]));
    }
    let slots = std::array::from_fn(|i| Some(bands[i].clone()));
    let merged = imaging::pack(&slots, [0; 4], None).unwrap();
    assert_eq!(image::open(merged).unwrap().as_rgba8(), Some(&original));

    let manual = [
        Some(path.clone()),
        Some(path.clone()),
        Some(path.clone()),
        None,
    ];
    let output =
        imaging::pack(&manual, [0, 4, 1, 0], Some(&dir.path().join("manual.png"))).unwrap();
    let result = image::open(output).unwrap();
    assert_eq!(result.color(), image::ColorType::Rgb8);
    assert_eq!(
        result.as_bytes(),
        &[76, 0, 255, 150, 64, 0, 29, 128, 0, 255, 255, 255]
    );

    let flipped = imaging::flip(&path, &Settings::default(), false)
        .unwrap()
        .unwrap();
    let opts = Settings {
        format: "PNG".into(),
        date: false,
        index: false,
        subfolder: false,
        ..Default::default()
    };
    let joined = imaging::stitch(&[&path, &flipped], &opts).unwrap();
    let stitched = image::open(joined).unwrap();
    let row = stitched.as_rgb8().unwrap();
    assert_eq!(row.dimensions(), (8, 1));
    for (i, [r, g, b, _]) in pixels.into_iter().enumerate() {
        assert_eq!(row[(i as u32, 0)].0, [r, g, b]);
        assert_eq!(row[(i as u32 + 4, 0)].0, [r, 255 - g, b]);
    }
}

fn click(x: f32, y: f32) -> Vec<eframe::egui::Event> {
    use eframe::egui::{self, Event, pos2};
    let pos = pos2(x, y);
    let button = |pressed| Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    vec![Event::PointerMoved(pos), button(true), button(false)]
}

#[test]
fn compact_menu_labels_fit_without_wrapping() {
    use eframe::{
        App as _,
        egui::{self, Pos2, Rect, Shape, vec2},
    };
    let dir = tempdir().unwrap();
    let ctx = egui::Context::default();
    let mut frame = eframe::Frame::_new_kittest();
    let icon = egui::IconData {
        width: 1,
        height: 1,
        rgba: vec![255; 4],
    };
    let mut app = crate::app::App::new(&ctx, dir.path().into(), Settings::default(), icon);
    let screen = Rect::from_min_size(Pos2::ZERO, vec2(390., 246.));
    let mut render = |events| {
        ctx.run(
            egui::RawInput {
                screen_rect: Some(screen),
                events,
                ..Default::default()
            },
            |ctx| app.update(ctx, &mut frame),
        )
    };
    render(vec![]);
    for (x, y, labels) in [
        (245., 18., vec!["打开配置文件夹", crate::TITLE]),
        (
            335.,
            180.,
            vec!["完成后打开文件夹", "拼接后删除原图（执行前确认）"],
        ),
    ] {
        render(click(x, y));
        render(vec![]);
        let out = render(vec![]);
        for label in labels {
            let fits = out.shapes.iter().any(|s| match &s.shape {
                Shape::Text(t) if t.galley.text() == label => {
                    t.galley.rows.len() == 1
                        && !t.galley.elided
                        && screen.contains_rect(t.visual_bounding_rect())
                }
                _ => false,
            });
            assert!(fits, "menu text clipped or missing: {label}");
        }
        render(click(x, y));
        render(vec![]);
    }
}

#[test]
fn compact_ui_switches_modes_and_handles_drops() {
    use eframe::{
        App as _,
        egui::{self, Event, pos2, vec2},
    };
    use std::time::{Duration, Instant};
    let dir = tempdir().unwrap();
    let file = dir.path().join("normal.png");
    rgba(&file);
    let ctx = egui::Context::default();
    let icon = egui::IconData {
        width: 1,
        height: 1,
        rgba: vec![255; 4],
    };
    let mut app = crate::app::App::new(&ctx, dir.path().into(), Settings::default(), icon);
    let mut frame = eframe::Frame::_new_kittest();
    let mut size = vec2(400., 246.);
    let mut render = |app: &mut crate::app::App, events: Vec<Event>, drop: bool| {
        let mut input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            events,
            ..Default::default()
        };
        if drop {
            input.dropped_files.push(egui::DroppedFile {
                path: Some(file.clone()),
                ..Default::default()
            });
        }
        let out = ctx.run(input, |ctx| app.update(ctx, &mut frame));
        for cmd in &out.viewport_output[&egui::ViewportId::ROOT].commands {
            if let egui::ViewportCommand::InnerSize(new) = cmd {
                size = *new;
            }
        }
        size
    };
    render(&mut app, vec![], false);
    render(&mut app, click(145., 57.), false);
    assert_eq!(app.page(), Tool::Split);
    render(&mut app, click(96., 146.), false);
    assert_eq!(app.bands, [false, true, true, true]);
    render(&mut app, click(246., 57.), false);
    assert_eq!(app.page(), Tool::Pack);
    assert_eq!(render(&mut app, click(295., 148.), false).y, 360.);
    assert!(app.assigned());
    render(&mut app, vec![], false);
    render(&mut app, vec![Event::PointerMoved(pos2(70., 133.))], true);
    assert_eq!(app.manual.slots[1], Some(file.clone()));
    assert_eq!(render(&mut app, click(342., 57.), false).y, 246.);
    assert_eq!(app.page(), Tool::Flip);
    render(&mut app, vec![], true);
    let start = Instant::now();
    while app.busy && start.elapsed() < Duration::from_secs(5) {
        std::thread::sleep(Duration::from_millis(10));
        app.poll();
    }
    assert!(!app.busy);
    assert!(dir.path().join("normal_FlipG.png").is_file());
    // Refresh the previously disabled hit regions after the worker finishes.
    render(&mut app, vec![], false);
    assert_eq!(render(&mut app, click(84., 97.), false).y, 360.);
    render(&mut app, vec![], false);
    assert_eq!(render(&mut app, click(84., 97.), false).y, 246.);
    assert_eq!(
        (app.opts.compact_width, app.opts.compact_height),
        (400, 246)
    );
}

#[derive(Clone)]
struct PsdResource<'a> {
    sig: [u8; 4],
    id: u16,
    name: &'a [u8],
    data: &'a [u8],
    omit_tail_pad: bool,
}

fn push_u16(out: &mut Vec<u8>, v: u16) {
    out.extend_from_slice(&v.to_be_bytes());
}

fn push_u32(out: &mut Vec<u8>, v: u32) {
    out.extend_from_slice(&v.to_be_bytes());
}

fn make_header(width: u32, height: u32, channels: u16, depth: u16, color_mode: u16) -> Vec<u8> {
    let mut out = Vec::with_capacity(26);
    out.extend_from_slice(b"8BPS");
    push_u16(&mut out, 1);
    out.extend_from_slice(&[0; 6]);
    push_u16(&mut out, channels);
    push_u32(&mut out, height);
    push_u32(&mut out, width);
    push_u16(&mut out, depth);
    push_u16(&mut out, color_mode);
    out
}

fn encode_packbits_literal(row: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    for chunk in row.chunks(128) {
        out.push((chunk.len() - 1) as u8);
        out.extend_from_slice(chunk);
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn build_psd(
    width: u32,
    height: u32,
    channels: u16,
    depth: u16,
    color_mode: u16,
    color_data: &[u8],
    resources: &[PsdResource<'_>],
    layer_mask_info: &[u8],
    compression: u16,
    planes: &[Vec<u8>],
) -> Vec<u8> {
    let mut out = make_header(width, height, channels, depth, color_mode);
    push_u32(&mut out, color_data.len() as u32);
    out.extend_from_slice(color_data);

    let mut res_bytes = Vec::new();
    for r in resources {
        res_bytes.extend_from_slice(&r.sig);
        push_u16(&mut res_bytes, r.id);
        res_bytes.push(r.name.len() as u8);
        res_bytes.extend_from_slice(r.name);
        if (1 + r.name.len()) % 2 == 1 {
            res_bytes.push(0);
        }
        push_u32(&mut res_bytes, r.data.len() as u32);
        res_bytes.extend_from_slice(r.data);
        if r.data.len() % 2 == 1 && !r.omit_tail_pad {
            res_bytes.push(0);
        }
    }
    push_u32(&mut out, res_bytes.len() as u32);
    out.extend_from_slice(&res_bytes);

    push_u32(&mut out, layer_mask_info.len() as u32);
    out.extend_from_slice(layer_mask_info);

    push_u16(&mut out, compression);
    match compression {
        0 => {
            for plane in planes {
                out.extend_from_slice(plane);
            }
        }
        1 => {
            let mut lengths = Vec::new();
            let mut body = Vec::new();
            for plane in planes {
                for row in plane.chunks_exact(width as usize) {
                    let enc = encode_packbits_literal(row);
                    lengths.push(enc.len() as u16);
                    body.extend_from_slice(&enc);
                }
            }
            for len in lengths {
                push_u16(&mut out, len);
            }
            out.extend_from_slice(&body);
        }
        _ => {}
    }
    out
}

fn layer_info_with_count(layer_count: i16) -> Vec<u8> {
    let mut out = Vec::new();
    push_u32(&mut out, 2);
    out.extend_from_slice(&layer_count.to_be_bytes());
    out
}

fn version_info_data(has_real_merged_data: u8) -> [u8; 5] {
    [0, 0, 0, 1, has_real_merged_data]
}

fn write_psd(dir: &Path, name: &str, bytes: &[u8]) -> PathBuf {
    let path = dir.join(name);
    fs::write(&path, bytes).unwrap();
    path
}

fn sample_palette() -> [u8; 768] {
    let mut pal = [0u8; 768];
    // 索引 0 = (12, 34, 56)，索引 1 = (200, 100, 50)，索引 255 = (99, 150, 220)
    pal[0] = 12;
    pal[256] = 34;
    pal[512] = 56;
    pal[1] = 200;
    pal[256 + 1] = 100;
    pal[512 + 1] = 50;
    pal[255] = 99;
    pal[256 + 255] = 150;
    pal[512 + 255] = 220;
    pal
}

#[test]
fn psd_handwritten_raw_and_packbits_reference_literals() {
    let dir = tempdir().unwrap();

    // 独立手写 2x1 8 位 RGB RAW 样本（不经过测试构造器）
    let rgb_raw: &[u8] = &[
        b'8', b'B', b'P', b'S', // 魔数
        0, 1, // 版本 1
        0, 0, 0, 0, 0, 0, // 保留字节
        0, 3, // 3 通道
        0, 0, 0, 1, // 高 1
        0, 0, 0, 2, // 宽 2
        0, 8, // 8 位
        0, 3, // RGB
        0, 0, 0, 0, // Color Mode Data 长度 0
        0, 0, 0, 0, // Image Resources 长度 0
        0, 0, 0, 0, // Layer & Mask 长度 0
        0, 0, // RAW
        10, 200, // R
        40, 150, // G
        70, 100, // B
    ];
    let p_rgb = write_psd(dir.path(), "literal_rgb.psd", rgb_raw);
    assert_eq!(crate::psd::dimensions(&p_rgb).unwrap(), (2, 1));
    let img_rgb = crate::psd::open(&p_rgb).unwrap();
    assert_eq!(img_rgb.color(), image::ColorType::Rgb8);
    assert_eq!(img_rgb.as_rgb8().unwrap()[(0, 0)].0, [10, 40, 70]);
    assert_eq!(img_rgb.as_rgb8().unwrap()[(1, 0)].0, [200, 150, 100]);

    // 独立手写 2x1 8 位 RGBA PackBits + 1057(有合成图) + 负图层数样本
    let rgba_rle: &[u8] = &[
        b'8', b'B', b'P', b'S',
        0, 1,
        0, 0, 0, 0, 0, 0,
        0, 4, // 4 通道
        0, 0, 0, 1, // 高 1
        0, 0, 0, 2, // 宽 2
        0, 8,
        0, 3, // RGB
        0, 0, 0, 0, // Color Mode Data 长度 0
        0, 0, 0, 18, // Image Resources 长度 18
        b'8', b'B', b'I', b'M',
        0x04, 0x21, // ID 1057
        0, 0, // 空 Pascal 名 + 1 填充
        0, 0, 0, 5, // 数据长 5
        0, 0, 0, 1, 1, // version=1, hasRealMergedData=1
        0, // 偶对齐填充
        0, 0, 0, 6, // Layer & Mask 长度 6
        0, 0, 0, 2, // Layer Info 长度 2
        0xFF, 0xFF, // layer_count = -1（含合成透明）
        0, 1, // PackBits RLE
        0, 3, 0, 3, 0, 3, 0, 3, // 4 行长度均为 3
        1, 195, 10, // R
        1, 255, 20, // G
        1, 170, 30, // B
        1, 85, 0, // A
    ];
    let p_rgba = write_psd(dir.path(), "literal_rgba.psd", rgba_rle);
    let img_rgba = crate::psd::open(&p_rgba).unwrap();
    assert_eq!(img_rgba.color(), image::ColorType::Rgba8);
    assert_eq!(img_rgba.as_rgba8().unwrap()[(0, 0)].0, [75, 255, 0, 85]);
    assert_eq!(img_rgba.as_rgba8().unwrap()[(1, 0)].0, [10, 20, 30, 0]);
}

#[test]
fn psd_transparency_unmatte_and_independent_alpha_semantics() {
    let dir = tempdir().unwrap();
    let alphas = [0u8, 1, 85, 128, 254, 255];
    let r = vec![170, 100, 195, 200, 180, 77];
    let g = vec![195, 255, 255, 128, 254, 88];
    let b = vec![255, 0, 170, 255, 1, 99];
    let a = alphas.to_vec();
    let expected_unmatte = [
        [170, 195, 255, 0], // A=0 原样保留
        [0, 255, 0, 1],
        [75, 255, 0, 85], // [170,195,255,85] 重排核验
        [145, 2, 255, 128],
        [180, 254, 0, 254],
        [77, 88, 99, 255], // A=255 原样保留
    ];

    // 负 layer_count（含 i16::MIN 防止 .abs() 溢出）
    for count in [-1i16, i16::MIN] {
        let p = write_psd(
            dir.path(),
            &format!("rgba_neg_{count}.psd"),
            &build_psd(
                6,
                1,
                4,
                8,
                3,
                &[],
                &[],
                &layer_info_with_count(count),
                0,
                &[r.clone(), g.clone(), b.clone(), a.clone()],
            ),
        );
        let img = crate::psd::open(&p).unwrap().into_rgba8();
        for x in 0..6 {
            assert_eq!(img[(x, 0)].0, expected_unmatte[x as usize], "count={count} x={x}");
        }
    }

    // [170, 195, 255, 85] -> [0, 75, 255, 85]
    let p_check = write_psd(
        dir.path(),
        "rgba_spec_pixel.psd",
        &build_psd(
            1,
            1,
            4,
            8,
            3,
            &[],
            &[],
            &layer_info_with_count(-2),
            1,
            &[vec![170], vec![195], vec![255], vec![85]],
        ),
    );
    assert_eq!(
        crate::psd::open(&p_check).unwrap().into_rgba8()[(0, 0)].0,
        [0, 75, 255, 85]
    );

    // GrayAlpha 负图层数反混合
    let p_ga_neg = write_psd(
        dir.path(),
        "ga_neg.psd",
        &build_psd(
            6,
            1,
            2,
            8,
            1,
            &[],
            &[],
            &layer_info_with_count(-1),
            0,
            &[r.clone(), a.clone()],
        ),
    );
    let ga = crate::psd::open(&p_ga_neg).unwrap().into_luma_alpha8();
    assert_eq!(ga[(0, 0)].0, [170, 0]);
    assert_eq!(ga[(1, 0)].0, [0, 1]);
    assert_eq!(ga[(2, 0)].0, [75, 85]);
    assert_eq!(ga[(3, 0)].0, [145, 128]);
    assert_eq!(ga[(4, 0)].0, [180, 254]);
    assert_eq!(ga[(5, 0)].0, [77, 255]);

    // 正 layer_count 与空 Layer Info 绝不反混合（保留独立 Alpha）
    for (name, lm) in [
        ("rgba_pos.psd", layer_info_with_count(2)),
        ("rgba_empty.psd", vec![]),
        ("rgba_zero_info.psd", vec![0, 0, 0, 0]),
    ] {
        let p = write_psd(
            dir.path(),
            name,
            &build_psd(
                6,
                1,
                4,
                8,
                3,
                &[],
                &[],
                &lm,
                0,
                &[r.clone(), g.clone(), b.clone(), a.clone()],
            ),
        );
        let img = crate::psd::open(&p).unwrap().into_rgba8();
        for x in 0..6usize {
            assert_eq!(img[(x as u32, 0)].0, [r[x], g[x], b[x], a[x]], "{name}");
        }
    }
    let p_ga_pos = write_psd(
        dir.path(),
        "ga_pos.psd",
        &build_psd(
            2,
            1,
            2,
            8,
            1,
            &[],
            &[],
            &layer_info_with_count(1),
            0,
            &[vec![195, 170], vec![85, 0]],
        ),
    );
    let ga_pos = crate::psd::open(&p_ga_pos).unwrap().into_luma_alpha8();
    assert_eq!(ga_pos[(0, 0)].0, [195, 85]);
    assert_eq!(ga_pos[(1, 0)].0, [170, 0]);

    // 负 layer_count 但不含 Alpha 通道必报错
    for (name, ch, mode, pal) in [
        ("rgb_neg.psd", 3, 3, Vec::new()),
        ("gray_neg.psd", 1, 1, Vec::new()),
        ("idx_neg.psd", 1, 2, sample_palette().to_vec()),
    ] {
        let planes: Vec<Vec<u8>> = (0..ch).map(|_| vec![128]).collect();
        let p = write_psd(
            dir.path(),
            name,
            &build_psd(
                1,
                1,
                ch,
                8,
                mode,
                &pal,
                &[],
                &layer_info_with_count(-1),
                0,
                &planes,
            ),
        );
        assert!(crate::psd::open(&p).is_err(), "{name} should fail");
    }
}

#[test]
fn psd_indexed_palette_transparency_and_tools_preserve_rgb() {
    let dir = tempdir().unwrap();
    let pal = sample_palette();

    // 无 1047 输出 Rgb8
    let p_opaque = write_psd(
        dir.path(),
        "idx_opaque.psd",
        &build_psd(3, 1, 1, 8, 2, &pal, &[], &[], 0, &[vec![0, 1, 255]]),
    );
    let img = crate::psd::open(&p_opaque).unwrap();
    assert_eq!(img.color(), image::ColorType::Rgb8);
    assert_eq!(img.as_rgb8().unwrap()[(0, 0)].0, [12, 34, 56]);
    assert_eq!(img.as_rgb8().unwrap()[(1, 0)].0, [200, 100, 50]);
    assert_eq!(img.as_rgb8().unwrap()[(2, 0)].0, [99, 150, 220]);

    // 透明索引 0 与 255（含通过 tools 保留调色板 RGB）
    for ti in [0u8, 255u8] {
        let sub = dir.path().join(format!("ti_{ti}"));
        fs::create_dir(&sub).unwrap();
        let p = write_psd(
            &sub,
            "sprite.psd",
            &build_psd(
                3,
                1,
                1,
                8,
                2,
                &pal,
                &[PsdResource {
                    sig: *b"8BIM",
                    id: 1047,
                    name: b"",
                    data: &u16::from(ti).to_be_bytes(),
                    omit_tail_pad: false,
                }],
                &[],
                1,
                &[vec![0, 1, 255]],
            ),
        );
        let decoded = crate::psd::open(&p).unwrap();
        assert_eq!(decoded.color(), image::ColorType::Rgba8);
        let rgba = decoded.into_rgba8();
        assert_eq!(rgba[(0, 0)].0, [12, 34, 56, if ti == 0 { 0 } else { 255 }]);
        assert_eq!(rgba[(1, 0)].0, [200, 100, 50, 255]);
        assert_eq!(rgba[(2, 0)].0, [99, 150, 220, if ti == 255 { 0 } else { 255 }]);

        // split 保留原调色板 RGB 并自动输出 PNG
        let split_out = imaging::split(&p, [true; 4], false).unwrap();
        assert!(split_out.iter().all(|o| o.extension().unwrap() == "png"));
        assert_eq!(
            image::open(&split_out[0]).unwrap().into_luma8().as_raw(),
            &[12, 200, 99]
        );
        assert_eq!(
            image::open(&split_out[1]).unwrap().into_luma8().as_raw(),
            &[34, 100, 150]
        );
        assert_eq!(
            image::open(&split_out[2]).unwrap().into_luma8().as_raw(),
            &[56, 50, 220]
        );
        assert_eq!(
            image::open(&split_out[3]).unwrap().into_luma8().as_raw(),
            &[
                if ti == 0 { 0 } else { 255 },
                255,
                if ti == 255 { 0 } else { 255 },
            ]
        );

        // flip 保留透明像素的原调色板 RGB 与 Alpha
        let flipped = imaging::flip(&p, &Settings::default(), false)
            .unwrap()
            .unwrap();
        let f = image::open(flipped).unwrap().into_rgba8();
        assert_eq!(f[(0, 0)].0, [12, 255 - 34, 56, if ti == 0 { 0 } else { 255 }]);
        assert_eq!(f[(2, 0)].0, [99, 255 - 150, 220, if ti == 255 { 0 } else { 255 }]);

        // pack 读取原调色板 RGB 通道
        let manual: Slots = [Some(p.clone()), Some(p.clone()), Some(p.clone()), None];
        let packed = imaging::pack(&manual, [1, 2, 3, 0], Some(&sub.join("packed.png"))).unwrap();
        let pk = image::open(packed).unwrap().into_rgb8();
        assert_eq!(pk[(0, 0)].0, [12, 34, 56]);
        assert_eq!(pk[(2, 0)].0, [99, 150, 220]);

        // stitch 保留透明像素的原调色板 RGB
        let opts = Settings {
            format: "PNG".into(),
            date: false,
            index: false,
            subfolder: false,
            name: "joined".into(),
            ..Default::default()
        };
        let joined = imaging::stitch(&[&p, &p], &opts).unwrap();
        let st = image::open(joined).unwrap().into_rgb8();
        assert_eq!(st[(0, 0)].0, [12, 34, 56]);
        assert_eq!(st[(2, 0)].0, [99, 150, 220]);
    }

    // 无效透明索引 256 与 65535 必报错
    for bad in [256u16, 65535u16] {
        let p = write_psd(
            dir.path(),
            &format!("idx_bad_{bad}.psd"),
            &build_psd(
                1,
                1,
                1,
                8,
                2,
                &pal,
                &[PsdResource {
                    sig: *b"8BIM",
                    id: 1047,
                    name: b"",
                    data: &bad.to_be_bytes(),
                    omit_tail_pad: false,
                }],
                &[],
                0,
                &[vec![0]],
            ),
        );
        assert!(crate::psd::open(&p).is_err(), "bad={bad}");
    }
}

#[test]
fn psd_end_to_end_stitch_split_pack_flip() {
    let dir = tempdir().unwrap();

    // 1. stitch: PSD + 大写 .PSD + PNG 混拼，且损坏 PSD 不删同组原图
    let s_good = dir.path().join("stitch_good");
    fs::create_dir(&s_good).unwrap();
    let p_a = write_psd(
        &s_good,
        "a.PSD",
        &build_psd(
            2,
            2,
            3,
            8,
            3,
            &[],
            &[],
            &[],
            0,
            &[vec![10; 4], vec![20; 4], vec![30; 4]],
        ),
    );
    let p_b = s_good.join("b.png");
    RgbImage::from_pixel(2, 2, Rgb([200, 150, 100]))
        .save(&p_b)
        .unwrap();
    let stitch_opts = Settings {
        format: "PNG".into(),
        date: false,
        index: false,
        subfolder: false,
        name: "mix".into(),
        ..Default::default()
    };
    let merged = imaging::stitch(&[&p_a, &p_b], &stitch_opts).unwrap();
    let m = image::open(merged).unwrap().into_rgb8();
    assert_eq!(m.dimensions(), (4, 2));
    assert_eq!(m[(0, 0)].0, [10, 20, 30]);
    assert_eq!(m[(3, 1)].0, [200, 150, 100]);

    let s_bad = dir.path().join("stitch_bad");
    fs::create_dir(&s_bad).unwrap();
    let ok_png = s_bad.join("1.png");
    rgb(&ok_png, 5);
    let bad_psd = write_psd(&s_bad, "2.psd", b"not a psd");
    let mut batch = job(Tool::Stitch, vec![s_bad.clone()]);
    batch.opts.delete_originals = true;
    let report = batch.run(|_, _| {});
    assert!(report.outputs.is_empty());
    assert_eq!(report.errors.len(), 1);
    assert!(ok_png.is_file() && bad_psd.is_file());

    // 2. split: Gray、GrayAlpha、RGBA（split_png=false 与 true）
    let p_gray = write_psd(
        dir.path(),
        "gray.psd",
        &build_psd(2, 1, 1, 8, 1, &[], &[], &[], 0, &[vec![44, 88]]),
    );
    let p_ga = write_psd(
        dir.path(),
        "ga.psd",
        &build_psd(2, 1, 2, 8, 1, &[], &[], &[], 0, &[vec![55, 66], vec![128, 255]]),
    );
    let p_rgba = write_psd(
        dir.path(),
        "rgba.psd",
        &build_psd(
            2,
            1,
            4,
            8,
            3,
            &[],
            &[],
            &[],
            1,
            &[vec![1, 2], vec![3, 4], vec![5, 6], vec![7, 8]],
        ),
    );
    for (p, png_flag) in [(&p_gray, false), (&p_ga, false), (&p_rgba, false), (&p_rgba, true)] {
        let outs = imaging::split(p, [true; 4], png_flag).unwrap();
        assert_eq!(outs.len(), 4);
        assert!(outs.iter().all(|o| o.extension().unwrap() == "png"));
    }

    // 3. pack: 自动 _R/_G/_B/_A.psd 配组 + 手动提取 + 无 Alpha 选 A 报错
    let p_dir = dir.path().join("pack");
    fs::create_dir(&p_dir).unwrap();
    for (tag, val) in [('R', 11u8), ('G', 22), ('B', 33), ('A', 44)] {
        write_psd(
            &p_dir,
            &format!("Mat_{tag}.psd"),
            &build_psd(2, 2, 1, 8, 1, &[], &[], &[], 0, &[vec![val; 4]]),
        );
    }
    let pack_rep = job(Tool::Pack, vec![p_dir.clone()]).run(|_, _| {});
    assert_eq!(pack_rep.errors, Vec::<String>::new());
    assert_eq!(pack_rep.outputs.len(), 1);
    assert_eq!(
        image::open(&pack_rep.outputs[0]).unwrap().into_rgba8()[(0, 0)].0,
        [11, 22, 33, 44]
    );
    let rgb_no_a = write_psd(
        &p_dir,
        "NoAlpha.psd",
        &build_psd(
            2,
            2,
            3,
            8,
            3,
            &[],
            &[],
            &[],
            0,
            &[vec![9; 4], vec![8; 4], vec![7; 4]],
        ),
    );
    let slots_ok: Slots = [
        Some(rgb_no_a.clone()),
        Some(rgb_no_a.clone()),
        Some(rgb_no_a.clone()),
        None,
    ];
    let manual_out =
        imaging::pack(&slots_ok, [3, 2, 1, 0], Some(&p_dir.join("manual_psd.png"))).unwrap();
    assert_eq!(image::open(manual_out).unwrap().into_rgb8()[(0, 0)].0, [7, 8, 9]);
    let err = imaging::pack(&slots_ok, [4, 1, 2, 0], Some(&p_dir.join("err.png")))
        .unwrap_err()
        .to_string();
    assert!(err.contains("Alpha"), "{err}");

    // 4. flip: 单文件、文件夹二次扫描跳过带 FlipG 标记输出、灰度与灰度+Alpha 拒绝
    let f_dir = dir.path().join("flip");
    fs::create_dir(&f_dir).unwrap();
    let f_src = write_psd(
        &f_dir,
        "Normal.psd",
        &build_psd(
            2,
            1,
            3,
            8,
            3,
            &[],
            &[],
            &[],
            1,
            &[vec![10, 20], vec![100, 200], vec![30, 40]],
        ),
    );
    let single = imaging::flip(&f_src, &Settings::default(), false)
        .unwrap()
        .unwrap();
    let sf = image::open(single).unwrap().into_rgb8();
    assert_eq!(sf[(0, 0)].0, [10, 155, 30]);
    assert_eq!(sf[(1, 0)].0, [20, 55, 40]);

    let f_clean = dir.path().join("flip_folder");
    fs::create_dir(&f_clean).unwrap();
    write_psd(
        &f_clean,
        "Stone.psd",
        &build_psd(
            1,
            1,
            3,
            8,
            3,
            &[],
            &[],
            &[],
            0,
            &[vec![12], vec![55], vec![90]],
        ),
    );
    let bare_opts = Settings {
        tool: Tool::Flip as usize,
        flip_suffix: false,
        flip_folder: false,
        ..Default::default()
    };
    let (a1, e1) = batch::collect(vec![f_clean.clone()], Tool::Flip);
    assert!(e1.is_empty());
    let r1 = Job {
        opts: bare_opts.clone(),
        assets: a1,
        bands: [true; 4],
        manual: None,
    }
    .run(|_, _| {});
    assert_eq!(r1.outputs, vec![f_clean.join("Stone.png")]);

    let (a2, e2) = batch::collect(vec![f_clean.clone()], Tool::Flip);
    assert!(e2.is_empty());
    assert_eq!(a2.len(), 2); // Stone.png + Stone.psd
    let r2 = Job {
        opts: bare_opts,
        assets: a2,
        bands: [true; 4],
        manual: None,
    }
    .run(|_, _| {});
    // Stone.png 带 FlipG 标记被跳过，仅处理 Stone.psd -> Stone_01.png
    assert_eq!(r2.outputs, vec![f_clean.join("Stone_01.png")]);
    assert!(r2.errors.is_empty(), "{:?}", r2.errors);

    for bad_gray in [&p_gray, &p_ga] {
        let err = imaging::flip(bad_gray, &Settings::default(), false)
            .unwrap_err()
            .to_string();
        assert!(err.contains("需要彩色贴图"), "{err}");
    }
}

#[test]
fn psd_header_color_resources_layer_and_packbits_validation() {
    let dir = tempdir().unwrap();
    let assert_open_err = |name: &str, bytes: &[u8], expected: &str| {
        let p = write_psd(dir.path(), name, bytes);
        let Err(err) = crate::psd::open(&p) else {
            panic!("{name} open should fail");
        };
        let err = err.to_string();
        assert!(
            err.contains(expected),
            "{name} open: expected error containing {expected:?}, got {err:?}"
        );
    };
    let assert_header_err = |name: &str, bytes: &[u8], expected: &str| {
        let p = write_psd(dir.path(), name, bytes);
        let Err(dim_err) = crate::psd::dimensions(&p) else {
            panic!("{name} dimensions should fail");
        };
        let dim_err = dim_err.to_string();
        assert!(
            dim_err.contains(expected),
            "{name} dimensions: expected error containing {expected:?}, got {dim_err:?}"
        );
        let Err(open_err) = crate::psd::open(&p) else {
            panic!("{name} open should fail");
        };
        let open_err = open_err.to_string();
        assert!(
            open_err.contains(expected),
            "{name} open: expected error containing {expected:?}, got {open_err:?}"
        );
    };

    // 头部校验（同步断言 dimensions 与 open 均返回预期错误，防止被后续段 EOF 误判）
    assert_header_err(
        "bad_magic.psd",
        b"XXXX\x00\x01\0\0\0\0\0\0\x00\x03\0\0\0\x01\0\0\0\x01\x00\x08\x00\x03",
        "不是有效的 PSD 文件",
    );
    let mut psb = build_psd(1, 1, 3, 8, 3, &[], &[], &[], 0, &[vec![0], vec![0], vec![0]]);
    psb[5] = 2;
    assert_header_err("psb.psd", &psb, "暂不支持 PSB 大文档格式");
    let mut ver3 = psb.clone();
    ver3[5] = 3;
    assert_header_err("ver3.psd", &ver3, "暂不支持该 PSD 版本（v3）");
    let mut reserved = build_psd(1, 1, 3, 8, 3, &[], &[], &[], 0, &[vec![0], vec![0], vec![0]]);
    reserved[8] = 1;
    assert_header_err("reserved.psd", &reserved, "PSD 文件头已损坏");
    assert_header_err("ch0.psd", &make_header(1, 1, 0, 8, 3), "PSD 文件通道数无效");
    assert_header_err("ch57.psd", &make_header(1, 1, 57, 8, 3), "PSD 文件通道数无效");
    assert_header_err("w0.psd", &make_header(0, 1, 3, 8, 3), "PSD 文件已损坏或缺少有效像素");
    assert_header_err("h0.psd", &make_header(1, 0, 3, 8, 3), "PSD 文件已损坏或缺少有效像素");
    assert_header_err("depth16.psd", &make_header(1, 1, 3, 16, 3), "暂不支持 16 位 PSD");
    assert_header_err("depth32.psd", &make_header(1, 1, 3, 32, 3), "暂不支持 32 位 PSD");
    assert_header_err("cmyk.psd", &make_header(1, 1, 4, 8, 4), "暂不支持该 PSD 颜色模式");
    assert_header_err("rgb_ch2.psd", &make_header(1, 1, 2, 8, 3), "PSD 文件缺少有效颜色通道");
    assert_header_err(
        "rgb_extra.psd",
        &make_header(1, 1, 5, 8, 3),
        "暂不支持含额外通道/专色通道的 PSD",
    );
    assert_header_err(
        "gray_extra.psd",
        &make_header(1, 1, 3, 8, 1),
        "暂不支持含额外通道/专色通道的 PSD",
    );
    assert_header_err(
        "idx_extra.psd",
        &make_header(1, 1, 2, 8, 2),
        "暂不支持含额外通道/专色通道的 PSD",
    );
    assert_open_err(
        "rgb_colormode.psd",
        &build_psd(1, 1, 3, 8, 3, &[1, 2, 3, 4], &[], &[], 0, &[vec![0], vec![0], vec![0]]),
        "PSD 颜色模式数据无效",
    );
    assert_open_err(
        "gray_colormode.psd",
        &build_psd(1, 1, 1, 8, 1, &[1], &[], &[], 0, &[vec![0]]),
        "PSD 颜色模式数据无效",
    );
    assert_open_err(
        "idx_pal_767.psd",
        &build_psd(1, 1, 1, 8, 2, &vec![0u8; 767], &[], &[], 0, &[vec![0]]),
        "PSD 索引色颜色表无效",
    );
    assert_open_err(
        "idx_pal_769.psd",
        &build_psd(1, 1, 1, 8, 2, &vec![0u8; 769], &[], &[], 0, &[vec![0]]),
        "PSD 索引色颜色表无效",
    );

    // Image Resources：空名/奇偶名/奇偶载荷/末尾无填充/未知签名/越界/截断 1057 & 1047
    let v_no = version_info_data(0);
    let v_yes = version_info_data(1);
    let p_res_ok = write_psd(
        dir.path(),
        "res_ok.psd",
        &build_psd(
            1,
            1,
            3,
            8,
            3,
            &[],
            &[
                PsdResource {
                    sig: *b"MeSa",
                    id: 1057,
                    name: b"a",
                    data: &v_no, // 非 8BIM 不应按 VersionInfo 解释
                    omit_tail_pad: false,
                },
                PsdResource {
                    sig: *b"8BIM",
                    id: 9999,
                    name: b"ab",
                    data: &[1, 2, 3, 4],
                    omit_tail_pad: false,
                },
                PsdResource {
                    sig: *b"8BIM",
                    id: 1057,
                    name: b"",
                    data: &v_yes,
                    omit_tail_pad: true, // 末尾奇数载荷省略填充
                },
            ],
            &[],
            0,
            &[vec![1], vec![2], vec![3]],
        ),
    );
    assert_eq!(crate::psd::open(&p_res_ok).unwrap().into_rgb8()[(0, 0)].0, [1, 2, 3]);

    // 未知 ID 后跟 1057(hasRealMergedData=0) 必拦
    assert_open_err(
        "res_no_merged_after_other.psd",
        &build_psd(
            1,
            1,
            3,
            8,
            3,
            &[],
            &[
                PsdResource {
                    sig: *b"8BIM",
                    id: 1005,
                    name: b"res",
                    data: &[1, 2, 3],
                    omit_tail_pad: false,
                },
                PsdResource {
                    sig: *b"8BIM",
                    id: 1057,
                    name: b"ver",
                    data: &v_no,
                    omit_tail_pad: false,
                },
            ],
            &[],
            0,
            &[vec![0], vec![0], vec![0]],
        ),
        "最大化兼容",
    );
    assert_open_err(
        "res_bad_sig.psd",
        &build_psd(
            1,
            1,
            3,
            8,
            3,
            &[],
            &[PsdResource {
                sig: *b"NOPE",
                id: 1005,
                name: b"",
                data: &[],
                omit_tail_pad: false,
            }],
            &[],
            0,
            &[vec![0], vec![0], vec![0]],
        ),
        "PSD 图像资源签名无效",
    );
    assert_open_err(
        "res_1057_short.psd",
        &build_psd(
            1,
            1,
            3,
            8,
            3,
            &[],
            &[PsdResource {
                sig: *b"8BIM",
                id: 1057,
                name: b"",
                data: &[0, 0, 0, 1],
                omit_tail_pad: false,
            }],
            &[],
            0,
            &[vec![0], vec![0], vec![0]],
        ),
        "PSD 版本信息资源已损坏",
    );
    assert_open_err(
        "res_1047_short.psd",
        &build_psd(
            1,
            1,
            1,
            8,
            2,
            &sample_palette(),
            &[PsdResource {
                sig: *b"8BIM",
                id: 1047,
                name: b"",
                data: &[0],
                omit_tail_pad: false,
            }],
            &[],
            0,
            &[vec![0]],
        ),
        "PSD 透明色索引资源已损坏",
    );
    // 资源段长度越界
    let mut res_oob = make_header(1, 1, 3, 8, 3);
    push_u32(&mut res_oob, 0);
    push_u32(&mut res_oob, 999);
    assert_open_err("res_oob.psd", &res_oob, "PSD 图像资源段长度越界");

    // Layer & Mask 段边界
    for bad_lm in [vec![0u8], vec![0, 0], vec![0, 0, 0]] {
        assert_open_err(
            &format!("lm_short_{}.psd", bad_lm.len()),
            &build_psd(1, 1, 3, 8, 3, &[], &[], &bad_lm, 0, &[vec![0], vec![0], vec![0]]),
            "PSD 图层信息段已损坏",
        );
    }
    for (name, li_len, expected) in [
        ("li_1.psd", 1u32, "PSD 图层信息段已损坏"),
        ("li_odd.psd", 3, "PSD 图层信息段已损坏"),
        ("li_oob.psd", 10, "PSD 图层信息段长度越界"),
    ] {
        let mut lm = Vec::new();
        push_u32(&mut lm, li_len);
        lm.extend(std::iter::repeat_n(0, li_len.min(4) as usize));
        assert_open_err(
            name,
            &build_psd(1, 1, 3, 8, 3, &[], &[], &lm, 0, &[vec![0], vec![0], vec![0]]),
            expected,
        );
    }

    // PackBits 边界测试
    // 1) 128 字节最大字面量 + 128 字节最大重复 + 行尾 0x80 空操作（多行多通道）
    let mut pb_row = Vec::new();
    pb_row.push(0x7F); // 128 字面量
    pb_row.extend(0u8..128);
    pb_row.push(0x81); // 128 重复
    pb_row.push(0xAB);
    pb_row.push(0x80); // 满幅后 NOP 允许
    let mut pb_file = make_header(256, 2, 1, 8, 1);
    push_u32(&mut pb_file, 0);
    push_u32(&mut pb_file, 0);
    push_u32(&mut pb_file, 0);
    push_u16(&mut pb_file, 1);
    push_u16(&mut pb_file, pb_row.len() as u16);
    push_u16(&mut pb_file, pb_row.len() as u16);
    pb_file.extend_from_slice(&pb_row);
    pb_file.extend_from_slice(&pb_row);
    let p_pb = write_psd(dir.path(), "pb_edge.psd", &pb_file);
    let pb_img = crate::psd::open(&p_pb).unwrap().into_luma8();
    assert_eq!(pb_img[(0, 0)].0, [0]);
    assert_eq!(pb_img[(127, 0)].0, [127]);
    assert_eq!(pb_img[(128, 1)].0, [0xAB]);
    assert_eq!(pb_img[(255, 1)].0, [0xAB]);

    // 2) 满幅后遇非 0x80 字节报错
    let make_pb_single = |width: u32, row: &[u8]| {
        let mut f = make_header(width, 1, 1, 8, 1);
        push_u32(&mut f, 0);
        push_u32(&mut f, 0);
        push_u32(&mut f, 0);
        push_u16(&mut f, 1);
        push_u16(&mut f, row.len() as u16);
        f.extend_from_slice(row);
        f
    };
    assert_open_err(
        "pb_trailing_data.psd",
        &make_pb_single(2, &[0x01, 1, 2, 0x00, 3]),
        "PSD 图像压缩数据损坏或不完整",
    );
    // 行长 2 >= 最小行长 2：先 NOP 再遇缺失重复值的 0xFF，真实进入缺失重复值分支
    assert_open_err(
        "pb_missing_val.psd",
        &make_pb_single(2, &[0x80, 0xFF]),
        "PSD 图像压缩数据损坏或不完整",
    );
    // 行长 2 >= 最小行长 2：声明 2 字节字面量却仅提供 1 字节，真实命中字面量截断分支
    assert_open_err(
        "pb_trunc_literal.psd",
        &make_pb_single(2, &[0x01, 0xAA]),
        "PSD 图像压缩数据损坏或不完整",
    );
    assert_open_err(
        "pb_below_min.psd",
        &make_pb_single(129, &[0x81, 5, 0x00]),
        "PSD 图像压缩数据损坏或不完整",
    );
    assert_open_err(
        "pb_short_decode.psd",
        &make_pb_single(4, &[0x01, 1, 2]),
        "PSD 图像压缩数据损坏或不完整",
    );
    assert_open_err(
        "pb_overflow_decode.psd",
        &make_pb_single(2, &[0x02, 1, 2, 3]),
        "PSD 图像压缩数据损坏或不完整",
    );

    // 跨行截断
    let mut pb_trunc = make_header(2, 2, 1, 8, 1);
    push_u32(&mut pb_trunc, 0);
    push_u32(&mut pb_trunc, 0);
    push_u32(&mut pb_trunc, 0);
    push_u16(&mut pb_trunc, 1);
    push_u16(&mut pb_trunc, 3);
    push_u16(&mut pb_trunc, 3);
    pb_trunc.extend_from_slice(&[0x01, 10, 20, 0x01, 30]);
    assert_open_err(
        "pb_cross_row_trunc.psd",
        &pb_trunc,
        "PSD 图像压缩数据长度不足（需要 6 字节，仅剩 5 字节）",
    );

    // ZIP 压缩与无效压缩类型
    for (comp, expected) in [
        (2u16, "暂不支持 ZIP 压缩"),
        (3, "暂不支持 ZIP 压缩"),
        (4, "PSD 图像压缩格式无效"),
    ] {
        assert_open_err(
            &format!("comp_{comp}.psd"),
            &build_psd(1, 1, 3, 8, 3, &[], &[], &[], comp, &[]),
            expected,
        );
    }

    // 内存预检（dimension、pixels、decoded bytes、短数据）
    assert_header_err(
        "dim_30001.psd",
        &make_header(30_001, 1, 1, 8, 1),
        "PSD 尺寸超出标准 PSD 范围",
    );
    assert_header_err(
        "pix_256m.psd",
        &make_header(16_000, 16_000, 1, 8, 1),
        "PSD 像素数量超出处理上限",
    );
    assert_header_err(
        "mem_rgba.psd",
        &make_header(12_000, 12_000, 4, 8, 3),
        "PSD 解码内存超出处理上限",
    );

    // Indexed 12000x12000 无透明预检通过(432MB)，带 1047 复检超 512MiB 拒收
    let p_mem_idx = write_psd(
        dir.path(),
        "mem_idx_1047.psd",
        &build_psd(
            12_000,
            12_000,
            1,
            8,
            2,
            &sample_palette(),
            &[PsdResource {
                sig: *b"8BIM",
                id: 1047,
                name: b"",
                data: &0u16.to_be_bytes(),
                omit_tail_pad: false,
            }],
            &[],
            0,
            &[],
        ),
    );
    assert_eq!(crate::psd::dimensions(&p_mem_idx).unwrap(), (12_000, 12_000));
    let Err(mem_idx_err) = crate::psd::open(&p_mem_idx) else {
        panic!("mem_idx_1047.psd open should fail");
    };
    let mem_idx_err = mem_idx_err.to_string();
    assert!(
        mem_idx_err.contains("PSD 解码内存超出处理上限"),
        "mem_idx_1047.psd open: expected error containing \"PSD 解码内存超出处理上限\", got {mem_idx_err:?}"
    );

    // 巨大声明尺寸但极短 RAW/RLE 数据在分配前直接拒收
    for (comp, expected) in [
        (0u16, "PSD 图像数据长度不足（需要 300000000 字节，仅剩 0 字节）"),
        (1, "PSD 图像压缩行长表长度不足（需要 60000 字节，仅剩 0 字节）"),
    ] {
        assert_open_err(
            &format!("short_huge_{comp}.psd"),
            &build_psd(10_000, 10_000, 3, 8, 3, &[], &[], &[], comp, &[]),
            expected,
        );
    }

    // 2000x2000 灰度 RLE：完整 2000 行行长表（每行 = min_row_len = 32），但无压缩载荷
    let mut short_rle_payload = make_header(2_000, 2_000, 1, 8, 1);
    push_u32(&mut short_rle_payload, 0);
    push_u32(&mut short_rle_payload, 0);
    push_u32(&mut short_rle_payload, 0);
    push_u16(&mut short_rle_payload, 1);
    for _ in 0..2_000 {
        push_u16(&mut short_rle_payload, 32);
    }
    assert_open_err(
        "short_huge_1_payload.psd",
        &short_rle_payload,
        "PSD 图像压缩数据长度不足（需要 64000 字节，仅剩 0 字节）",
    );
}

#[test]
fn psd_thumbnail_loads_uppercase_and_survives_corrupt_file() {
    use eframe::egui;
    use std::time::{Duration, Instant};

    let dir = tempdir().unwrap();
    let bad = write_psd(dir.path(), "broken.psd", b"not a valid psd");
    let good_psd = write_psd(
        dir.path(),
        "preview.PSD",
        &build_psd(
            4,
            2,
            3,
            8,
            3,
            &[],
            &[],
            &[],
            1,
            &[vec![200; 8], vec![100; 8], vec![50; 8]],
        ),
    );
    let ctx = egui::Context::default();
    let icon = egui::IconData {
        width: 1,
        height: 1,
        rgba: vec![255; 4],
    };
    let mut app = crate::app::App::new(&ctx, dir.path().into(), Settings::default(), icon);
    // 先投递损坏文件，再投递正常 PSD；FIFO 顺序保证后者就绪时前者已处理完成。
    app.thumbnail(&bad);
    app.thumbnail(&good_psd);

    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(5) {
        app.poll();
        if matches!(app.thumbs.get(&good_psd), Some(Some(_))) {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let thumb = app
        .thumbs
        .get(&good_psd)
        .and_then(|s| s.as_ref())
        .expect("PSD thumbnail missing");
    assert!(thumb.size.contains("PSD"), "size={}", thumb.size);
    assert!(thumb.size.contains("4 × 2"), "size={}", thumb.size);
    assert!(matches!(app.thumbs.get(&bad), Some(None)));
}
