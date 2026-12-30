use crate::{
    batch::{self, Asset, Job, Manual, Report},
    imaging,
    settings::{Settings, Tool},
    ui,
};
use eframe::egui::{self, ColorImage, Context, TextureHandle};
use rfd::{FileDialog, MessageButtons, MessageDialog, MessageDialogResult, MessageLevel};
use std::{
    collections::{HashMap, HashSet},
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
    sync::mpsc,
    thread,
};

pub fn warn(message: &str) {
    MessageDialog::new()
        .set_title(crate::TITLE)
        .set_level(MessageLevel::Warning)
        .set_description(message)
        .show();
}

pub fn open(path: &Path) {
    use windows_sys::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL};
    let path: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    // ShellExecuteW borrows the terminated UTF-16 path only for this call.
    let value = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            std::ptr::null(),
            path.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        )
    };
    if value as usize <= 32 {
        warn("无法打开文件或文件夹");
    }
}

pub fn name(p: &Path) -> String {
    p.file_name()
        .unwrap_or(p.as_os_str())
        .to_string_lossy()
        .into_owned()
}

// Windows 的系统拖放期间不一定派发鼠标移动消息，按当前 DPI 换算光标位置。
pub fn drop_position(ctx: &Context) -> Option<egui::Pos2> {
    use windows_sys::Win32::{Foundation::POINT, UI::WindowsAndMessaging::GetCursorPos};
    let mut cursor = POINT { x: 0, y: 0 };
    if let Some(window) = ctx.input(|s| s.viewport().inner_rect)
        && unsafe { GetCursorPos(&mut cursor) } != 0
    {
        return Some(
            egui::pos2(cursor.x as f32, cursor.y as f32) / ctx.pixels_per_point()
                - window.min.to_vec2(),
        );
    }
    ctx.pointer_hover_pos()
}

pub struct Thumb {
    pub texture: TextureHandle,
    pub size: String,
}

enum Event {
    Progress(usize, usize),
    Done(Report),
    Thumbnail(PathBuf, Option<(ColorImage, String)>),
}

pub struct App {
    pub opts: Settings,
    pub dir: PathBuf,
    pub logo: TextureHandle,
    pub lists: [Vec<Asset>; 4],
    pub selected: HashSet<usize>,
    pub manual: Manual,
    pub is_manual: bool,
    pub bands: [bool; 4],
    pub status: String,
    pub recent: Vec<PathBuf>,
    pub busy: bool,
    pub drag_index: Option<usize>,
    pub thumbs: HashMap<PathBuf, Option<Thumb>>,
    pub extra: f32,
    pub channel_rects: [egui::Rect; 4],
    pub ctx: Context,
    events: mpsc::Receiver<Event>,
    sender: mpsc::Sender<Event>,
    thumbnail_queue: mpsc::Sender<PathBuf>,
}

impl App {
    pub fn new(ctx: &Context, dir: PathBuf, opts: Settings, icon: egui::IconData) -> Self {
        ui::theme(ctx);
        let logo = ctx.load_texture(
            "LS",
            ColorImage::from_rgba_unmultiplied(
                [icon.width as usize, icon.height as usize],
                &icon.rgba,
            ),
            Default::default(),
        );
        let (sender, events) = mpsc::channel();
        let (thumbnail_queue, requests) = mpsc::channel::<PathBuf>();
        let tx = sender.clone();
        let repaint = ctx.clone();
        thread::spawn(move || {
            for path in requests {
                let thumb = imaging::open_image(&path).ok().map(|img| {
                    let info = format!(
                        "{} × {}   ·   {}",
                        img.width(),
                        img.height(),
                        path.extension()
                            .unwrap_or_default()
                            .to_string_lossy()
                            .to_uppercase()
                    );
                    let pic = img.thumbnail(112, 80).to_rgba8();
                    (
                        ColorImage::from_rgba_unmultiplied(
                            [pic.width() as usize, pic.height() as usize],
                            pic.as_raw(),
                        ),
                        info,
                    )
                });
                if tx.send(Event::Thumbnail(path, thumb)).is_err() {
                    break;
                }
                repaint.request_repaint();
            }
        });
        Self {
            opts,
            dir,
            logo,
            lists: Default::default(),
            selected: HashSet::new(),
            manual: Default::default(),
            is_manual: false,
            bands: [true; 4],
            status: "就绪".into(),
            recent: vec![],
            busy: false,
            drag_index: None,
            thumbs: HashMap::new(),
            extra: 0.,
            channel_rects: [egui::Rect::NOTHING; 4],
            ctx: ctx.clone(),
            events,
            sender,
            thumbnail_queue,
        }
    }

    pub fn page(&self) -> Tool {
        self.opts.mode()
    }
    pub fn assigned(&self) -> bool {
        self.page() == Tool::Pack && self.is_manual
    }
    pub fn items(&self) -> &[Asset] {
        &self.lists[self.opts.tool]
    }
    pub fn expanded(&self) -> bool {
        self.opts.show_list && !self.items().is_empty() && !self.assigned()
    }

    pub fn thumbnail(&mut self, path: &Path) {
        if !self.thumbs.contains_key(path) {
            self.thumbs.insert(path.to_owned(), None);
            let _ = self.thumbnail_queue.send(path.to_owned());
        }
    }

    fn prune(&mut self) {
        self.thumbs
            .retain(|p, _| self.lists.iter().flatten().any(|a| &a.path == p));
        self.selected.clear();
        self.drag_index = None;
    }

    pub fn remove(&mut self) {
        let items = &mut self.lists[self.opts.tool];
        if self.selected.is_empty() {
            items.clear()
        } else {
            let mut i = 0;
            items.retain(|_| {
                let keep = !self.selected.contains(&i);
                i += 1;
                keep
            });
        }
        self.prune();
        self.status = "就绪".into();
    }

    pub fn pick(&mut self, frame: &eframe::Frame, folder: bool) {
        let dialog = FileDialog::new()
            .set_parent(frame)
            .add_filter("图片", imaging::EXTENSIONS);
        let selected = if folder {
            dialog.pick_folder().map(|p| vec![p])
        } else {
            dialog.pick_files()
        };
        if let Some(paths) = selected {
            self.ingest(frame, paths, false);
        }
    }

    fn ingest(&mut self, frame: &eframe::Frame, paths: Vec<PathBuf>, drop: bool) {
        let (mut assets, errors) = batch::collect(paths, self.page());
        if !errors.is_empty() {
            warn(&errors[..errors.len().min(4)].join("\n"));
        }
        if assets.is_empty() {
            self.status = "未找到匹配的图片".into();
            return;
        }
        if self.page() == Tool::Pack {
            let tagged = assets.iter().any(|a| imaging::channel(&a.path).is_some());
            if self.is_manual || (assets.len() == 1 && !assets[0].from_folder) || !tagged {
                if assets.len() > 4 {
                    self.status = "最多手动分配四张".into();
                    return;
                }
                if assets.len() > 1 {
                    self.manual = Manual::default();
                }
                self.is_manual = true;
                for a in assets {
                    let idx = imaging::channel(&a.path)
                        .map(|(_, i)| i)
                        .or_else(|| self.manual.slots.iter().position(Option::is_none));
                    if let Some(i) = idx {
                        self.manual.slots[i] = Some(a.path);
                        self.manual.sources[i] = 0;
                    } else {
                        self.status = "请拖入指定行替换".into();
                        return;
                    }
                }
                self.status = "请核对通道后另存".into();
                return;
            }
            assets.retain(|a| imaging::channel(&a.path).is_some());
        }
        let instant = drop && self.opts.instant;
        if instant && self.page() == Tool::Stitch && assets.iter().all(|a| !a.from_folder) {
            assets.sort_by(|a, b| {
                batch::natural_cmp(&a.path.to_string_lossy(), &b.path.to_string_lossy())
            });
        }
        let items = &mut self.lists[self.opts.tool];
        if instant {
            items.clear();
        }
        let mut seen: HashSet<_> = items.iter().map(|a| a.path.clone()).collect();
        items.extend(assets.into_iter().filter(|a| seen.insert(a.path.clone())));
        self.prune();
        self.status = format!("共 {} 张图片", self.items().len());
        if instant {
            self.execute(frame);
        }
    }

    pub fn execute(&mut self, frame: &eframe::Frame) {
        if self.busy {
            return;
        }
        let mut manual = None;
        if self.assigned() {
            if let Some(i) = self.manual.slots[..3].iter().position(Option::is_none) {
                self.status = format!("缺少 {} 通道", imaging::LETTERS[i]);
                return;
            }
            let target = imaging::merged_target(self.manual.slots[0].as_ref().unwrap());
            let Some(path) = FileDialog::new()
                .set_parent(frame)
                .add_filter("PNG", &["png"])
                .set_directory(target.parent().unwrap())
                .set_file_name(name(&target))
                .set_title("另存 PNG（同名自动编号）")
                .save_file()
            else {
                return;
            };
            manual = Some(Manual {
                destination: Some(path.with_extension("png")),
                ..self.manual.clone()
            });
        } else if self.items().is_empty() {
            self.pick(frame, false);
            return;
        } else if self.page() == Tool::Stitch {
            if self.items().len() < 2 {
                self.status = "至少需要两张图片".into();
                return;
            }
            if self.opts.delete_originals
                && MessageDialog::new()
                    .set_parent(frame)
                    .set_level(MessageLevel::Warning)
                    .set_title("确认删除原图")
                    .set_description(format!(
                        "已选择 {} 张图片。成功拼接后会永久删除对应的源文件。\n确定继续吗？",
                        self.items().len()
                    ))
                    .set_buttons(MessageButtons::YesNo)
                    .show()
                    != MessageDialogResult::Yes
            {
                return;
            }
        } else if self.page() == Tool::Split && !self.bands.contains(&true) {
            self.status = "请选择导出通道".into();
            return;
        }
        let job = Job {
            opts: self.opts.clone(),
            assets: self.items().to_vec(),
            bands: self.bands,
            manual,
        };
        self.busy = true;
        self.status = "正在处理…".into();
        let tx = self.sender.clone();
        let ctx = self.ctx.clone();
        thread::spawn(move || {
            let report = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                job.run(|i, n| {
                    let _ = tx.send(Event::Progress(i, n));
                    ctx.request_repaint();
                })
            }))
            .unwrap_or_else(|_| Report {
                outputs: vec![],
                errors: vec!["任务中断，请检查输入文件".into()],
            });
            let _ = tx.send(Event::Done(report));
            ctx.request_repaint();
        });
    }

    fn completed(&mut self, report: Report) {
        self.busy = false;
        for p in &report.outputs {
            if let Some(dir) = p.parent() {
                self.recent.retain(|p| p != dir);
                self.recent.insert(0, dir.to_owned());
                self.recent.truncate(3);
            }
        }
        self.status = match report.outputs.as_slice() {
            [] => "没有生成新文件".into(),
            [p] => format!("已保存 {}", name(p)),
            _ => format!("已保存 {} 张", report.outputs.len()),
        };
        if self.page() == Tool::Stitch && !report.outputs.is_empty() {
            if self.opts.open_folder {
                open(&self.recent[0]);
            }
            if self.opts.delete_originals {
                self.lists[self.opts.tool].retain(|a| a.path.exists());
                self.prune();
            }
        }
        if !report.errors.is_empty() {
            warn(&format!(
                "已保存 {} 张，{} 个问题\n{}",
                report.outputs.len(),
                report.errors.len(),
                report.errors[..report.errors.len().min(5)].join("\n")
            ));
        }
    }

    pub fn poll(&mut self) {
        while let Ok(event) = self.events.try_recv() {
            match event {
                Event::Progress(i, n) => self.status = format!("处理中 {i}/{n}"),
                Event::Done(report) => self.completed(report),
                Event::Thumbnail(path, data) => {
                    if let Some(slot) = self.thumbs.get_mut(&path) {
                        *slot = data.map(|(img, size)| Thumb {
                            texture: self.ctx.load_texture("thumb", img, Default::default()),
                            size,
                        })
                    }
                }
            }
        }
    }

    pub fn input(&mut self, ctx: &Context, frame: &eframe::Frame) {
        use egui::{Key, Modifiers};
        let files: Vec<_> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .filter_map(|f| f.path.clone())
                .collect()
        });
        if !files.is_empty() {
            if self.assigned()
                && files.len() == 1
                && files[0].is_file()
                && imaging::supported(&files[0])
                && let Some(mouse) = drop_position(ctx)
                && let Some(i) = self.channel_rects.iter().position(|r| r.contains(mouse))
            {
                self.manual.slots[i] = Some(files[0].clone());
                self.manual.sources[i] = 0;
            } else {
                self.ingest(frame, files, true);
            }
        }
        if ctx.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::O)) {
            self.pick(frame, false);
        }
        if ctx.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::Enter)) {
            self.execute(frame);
        }
        if ctx.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::B)) && !self.items().is_empty() {
            self.opts.show_list = !self.opts.show_list;
        }
        if !ctx.wants_keyboard_input()
            && !self.selected.is_empty()
            && !self.assigned()
            && ctx.input(|i| i.key_pressed(Key::Delete))
        {
            self.remove();
        }
    }
}
