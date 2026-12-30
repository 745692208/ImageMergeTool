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
    for ext in imaging::EXTENSIONS {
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
