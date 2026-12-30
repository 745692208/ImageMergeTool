use crate::{
    app::{self, App},
    batch,
    imaging::{self, LETTERS, SOURCES},
    settings::Tool,
};
use eframe::egui::{self, Color32 as C, ViewportCommand as Cmd, *};

const BG: C = C::from_rgb(28, 29, 33);
const BAR: C = C::from_rgb(35, 36, 41);
const TEXT: C = C::from_rgb(228, 231, 239);
const MUTED: C = C::from_rgb(168, 176, 193);
const EDGE: C = C::from_rgb(61, 64, 74);
const HOVER: C = C::from_rgb(55, 58, 67);
const BLUE: C = C::from_rgb(53, 111, 236);
const BAND: [C; 4] = [
    C::from_rgb(255, 128, 137),
    C::from_rgb(101, 220, 164),
    C::from_rgb(115, 170, 255),
    C::from_rgb(197, 198, 221),
];
const FOLDER: &str = "folder";

pub fn theme(ctx: &Context) {
    let root = std::path::PathBuf::from(
        std::env::var_os("WINDIR").unwrap_or_else(|| "C:\\Windows".into()),
    )
    .join("Fonts");
    // 使用 Windows 系统字体，避免把额外的西文、符号和表情字体打进 EXE。
    let mut fonts = FontDefinitions::empty();
    if let Some(data) = [
        "msyh.ttc",
        "Deng.ttf",
        "simsun.ttc",
        "segoeui.ttf",
        "arial.ttf",
    ]
    .iter()
    .find_map(|f| std::fs::read(root.join(f)).ok())
    {
        fonts
            .font_data
            .insert("system".into(), FontData::from_owned(data).into());
        for family in [FontFamily::Proportional, FontFamily::Monospace] {
            fonts
                .families
                .get_mut(&family)
                .unwrap()
                .push("system".into());
        }
    }
    if let Some(data) = ["segmdl2.ttf", "SegoeIcons.ttf"]
        .iter()
        .find_map(|f| std::fs::read(root.join(f)).ok())
    {
        fonts
            .font_data
            .insert("icons".into(), FontData::from_owned(data).into());
        fonts
            .families
            .insert(FontFamily::Name("icons".into()), vec!["icons".into()]);
    } else {
        fonts.families.insert(
            FontFamily::Name("icons".into()),
            fonts.families[&FontFamily::Proportional].clone(),
        );
    }
    ctx.set_fonts(fonts);
    let mut v = Visuals::dark();
    v.selection.bg_fill = BLUE;
    v.panel_fill = BG;
    v.window_fill = BAR;
    v.override_text_color = Some(TEXT);
    v.widgets.inactive.bg_fill = EDGE;
    v.widgets.hovered.bg_fill = HOVER;
    ctx.set_visuals(v);
    ctx.style_mut(|s| {
        s.spacing.interact_size.y = 23.;
        s.spacing.button_padding = vec2(6., 3.);
        s.interaction.tooltip_delay = 0.45;
    });
}

fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect::from_min_size(pos2(x, y), vec2(w, h))
}
fn panel(ui: &Ui, r: Rect, color: C, round: u8) {
    ui.painter().rect_filled(r, round, color);
}
fn border(ui: &Ui, r: Rect, color: C, round: u8) {
    ui.painter()
        .rect_stroke(r, round, (1., color), StrokeKind::Inside);
}
fn hit(ui: &Ui, r: Rect) -> Response {
    ui.interact(
        r,
        ui.id()
            .with((r.left().round() as i32, r.top().round() as i32)),
        Sense::click(),
    )
    .on_hover_cursor(CursorIcon::PointingHand)
}
fn text(ui: &Ui, r: Rect, s: &str, size: f32, c: C) {
    ui.painter().with_clip_rect(r).text(
        r.center(),
        Align2::CENTER_CENTER,
        s,
        FontId::proportional(size),
        c,
    );
}
fn left(ui: &Ui, r: Rect, s: &str, c: C) {
    let mut job = text::LayoutJob::simple_singleline(s.to_owned(), FontId::proportional(13.), c);
    job.wrap.max_width = r.width();
    job.wrap.max_rows = 1;
    job.wrap.break_anywhere = true;
    let galley = ui.painter().layout_job(job);
    ui.painter().with_clip_rect(r).galley(
        pos2(r.left(), r.center().y - galley.size().y / 2.),
        galley,
        c,
    );
}
fn glyph(ui: &Ui, r: Rect, s: &str, size: f32, c: C) {
    if s == FOLDER {
        let o = r.center().round();
        let points = [
            (-7., -5.),
            (-2., -5.),
            (0., -3.),
            (7., -3.),
            (7., 5.),
            (-7., 5.),
        ];
        ui.painter().add(Shape::closed_line(
            points.map(|(x, y)| o + vec2(x, y)).to_vec(),
            (1.25, c),
        ));
        ui.painter()
            .line_segment([o + vec2(-7., -1.), o + vec2(7., -1.)], (1., c));
        return;
    }
    ui.painter().text(
        r.center(),
        Align2::CENTER_CENTER,
        s,
        FontId::new(size, FontFamily::Name("icons".into())),
        c,
    );
}
fn tab_icon(ui: &Ui, origin: Pos2, tool: Tool, c: C) {
    let p = ui.painter();
    let o = origin.round();
    let line = |points: &[(f32, f32)]| {
        p.add(Shape::line(
            points.iter().map(|&(x, y)| o + vec2(x, y)).collect(),
            (1.3, c),
        ));
    };
    match tool {
        Tool::Stitch => {
            border(ui, Rect::from_center_size(o, vec2(14., 12.)), c, 2);
            line(&[(0., -5.), (0., 5.)]);
            line(&[(-6., 0.), (6., 0.)]);
        }
        Tool::Split => {
            for y in [-5., 0., 5.] {
                line(&[(-7., 0.), (-4., 0.), (0., y), (6., y)]);
            }
        }
        Tool::Pack => {
            line(&[(0., -6.), (7., -2.), (0., 2.), (-7., -2.), (0., -6.)]);
            line(&[(-7., 2.), (0., 6.), (7., 2.)]);
        }
        Tool::Flip => {
            line(&[(-6., -3.), (6., -3.), (3., -6.)]);
            line(&[(6., 3.), (-6., 3.), (-3., 6.)]);
        }
    }
}
fn tool(ui: &Ui, r: Rect, s: &str, tip: &str, active: bool) -> Response {
    let res = hit(ui, r);
    if res.hovered() || active {
        panel(
            ui,
            r,
            if active {
                C::from_rgb(47, 70, 107)
            } else if tip == "关闭" {
                C::from_rgb(186, 48, 68)
            } else {
                HOVER
            },
            5,
        );
    }
    glyph(ui, r, s, 14., if active { BAND[2] } else { TEXT });
    res.on_hover_text(tip)
}
fn action(ui: &Ui, r: Rect, s: &str, active: bool) -> Response {
    let res = hit(ui, r);
    panel(
        ui,
        r,
        if active {
            if res.hovered() {
                C::from_rgb(74, 137, 252)
            } else {
                BLUE
            }
        } else if res.hovered() {
            EDGE
        } else {
            C::from_rgb(49, 51, 60)
        },
        5,
    );
    text(ui, r, s, 13., TEXT);
    res
}
fn check(ui: &Ui, r: Rect, s: &str, value: &mut bool, color: C) {
    let res = hit(ui, r);
    if res.clicked() {
        *value = !*value;
    }
    let mark = Rect::from_center_size(pos2(r.left() + 8., r.center().y), vec2(15., 15.));
    if *value {
        panel(ui, mark, BLUE, 4);
        glyph(ui, mark, "\u{e73e}", 10., C::WHITE);
    } else {
        panel(ui, mark, BG, 4);
        border(
            ui,
            mark,
            if res.hovered() {
                BAND[2]
            } else {
                C::from_gray(85)
            },
            4,
        );
    }
    left(
        ui,
        rect(r.left() + 21., r.top(), r.width() - 21., r.height()),
        s,
        color,
    );
}
fn segments(ui: &Ui, r: Rect, names: &[&str], sel: usize) -> usize {
    panel(ui, r, C::from_rgb(22, 23, 27), 6);
    border(ui, r, EDGE, 6);
    let mut value = sel;
    let w = (r.width() - 6.) / names.len() as f32;
    for (i, s) in names.iter().enumerate() {
        let inner = rect(
            r.left() + 3. + i as f32 * w,
            r.top() + 3.,
            w - 1.,
            r.height() - 6.,
        );
        let response = hit(ui, inner);
        if i == sel || response.hovered() {
            panel(
                ui,
                inner,
                if sel == i {
                    C::from_rgb(65, 70, 82)
                } else {
                    HOVER
                },
                4,
            );
        }
        if response.clicked() {
            value = i;
        }
        text(ui, inner, s, 13., if i == sel { TEXT } else { MUTED });
    }
    value
}
fn popup(ui: &Ui, button: &Response, anchor: Rect, above: bool, contents: impl FnOnce(&mut Ui)) {
    let id = button.id.with("popup");
    if button.clicked() {
        ui.memory_mut(|m| m.toggle_popup(id));
    }
    // egui 用触发控件的矩形计算菜单宽度。单独指定菜单范围，保留按钮的实际点击区域。
    let mut placement = button.clone();
    placement.rect = anchor;
    egui::popup::popup_above_or_below_widget(
        ui,
        id,
        &placement,
        if above {
            AboveOrBelow::Above
        } else {
            AboveOrBelow::Below
        },
        PopupCloseBehavior::CloseOnClick,
        |ui| {
            ui.style_mut().wrap_mode = Some(TextWrapMode::Truncate);
            contents(ui);
        },
    );
}

fn folder_item(ui: &mut Ui, label: &str) -> Response {
    let (row, response) = ui.allocate_exact_size(vec2(ui.available_width(), 27.), Sense::click());
    if response.hovered() {
        panel(ui, row, HOVER, 4);
    }
    glyph(
        ui,
        rect(row.left() + 5., row.top(), 18., row.height()),
        FOLDER,
        14.,
        MUTED,
    );
    left(
        ui,
        rect(row.left() + 30., row.top(), row.width() - 36., row.height()),
        label,
        TEXT,
    );
    response.on_hover_cursor(CursorIcon::PointingHand)
}
fn maximize(ctx: &Context) {
    ctx.send_viewport_cmd(Cmd::Maximized(
        !ctx.input(|i| i.viewport().maximized.unwrap_or(false)),
    ));
}

impl App {
    fn title_bar(&mut self, ui: &mut Ui, w: f32) {
        let ctx = ui.ctx().clone();
        panel(ui, rect(0., 0., w, 35.), BAR, 0);
        let drag = ui.interact(
            rect(5., 4., w - 161., 30.),
            Id::new("move"),
            Sense::click_and_drag(),
        );
        if drag.drag_started() {
            ctx.send_viewport_cmd(Cmd::StartDrag);
        }
        if drag.double_clicked() {
            maximize(&ctx);
        }
        ui.painter().image(
            self.logo.id(),
            rect(10., 7., 22., 22.),
            rect(0., 0., 1., 1.),
            C::WHITE,
        );
        ui.painter().text(
            pos2(41., 18.),
            Align2::LEFT_CENTER,
            crate::TITLE,
            FontId::proportional(14.),
            TEXT,
        );
        let gear = tool(
            ui,
            rect(w - 157., 5., 25., 25.),
            "\u{e713}",
            "设置与最近输出",
            false,
        );
        let menu_width = if self.recent.is_empty() { 154. } else { 204. };
        let menu = Rect::from_center_size(
            gear.rect.center() + vec2(0., 4.),
            vec2(menu_width, gear.rect.height()),
        );
        popup(ui, &gear, menu, false, |ui| {
            if !self.recent.is_empty() {
                ui.weak("最近输出");
                for path in &self.recent {
                    if folder_item(ui, &app::name(path))
                        .on_hover_text(path.display().to_string())
                        .clicked()
                    {
                        app::open(path);
                    }
                }
                ui.separator();
            }
            if folder_item(ui, "打开配置文件夹")
                .on_hover_text(self.dir.display().to_string())
                .clicked()
            {
                let _ = std::fs::create_dir_all(&self.dir);
                app::open(&self.dir);
            }
        });
        if tool(
            ui,
            rect(w - 128., 5., 25., 25.),
            "\u{e718}",
            "窗口置顶",
            self.opts.pinned,
        )
        .clicked()
        {
            self.opts.pinned = !self.opts.pinned;
            ctx.send_viewport_cmd(Cmd::WindowLevel(if self.opts.pinned {
                WindowLevel::AlwaysOnTop
            } else {
                WindowLevel::Normal
            }));
        }
        panel(ui, rect(w - 98., 10., 1., 15.), EDGE, 0);
        if tool(ui, rect(w - 90., 5., 25., 25.), "\u{e921}", "最小化", false).clicked() {
            ctx.send_viewport_cmd(Cmd::Minimized(true));
        }
        if tool(
            ui,
            rect(w - 62., 5., 25., 25.),
            "\u{e922}",
            "最大化 / 还原",
            false,
        )
        .clicked()
        {
            maximize(&ctx);
        }
        if tool(ui, rect(w - 34., 5., 25., 25.), "\u{e8bb}", "关闭", false).clicked() {
            ctx.send_viewport_cmd(Cmd::Close);
        }
    }

    fn tabs(&mut self, ui: &mut Ui, w: f32) {
        let tab_w = (w - 22.) / 4.;
        for (i, t) in Tool::ORDER.iter().enumerate() {
            let r = rect(11. + i as f32 * tab_w, 42., tab_w - 2., 30.);
            let res = hit(ui, r);
            if res.clicked() {
                self.opts.tool = *t as usize;
                self.selected.clear();
                self.drag_index = None;
                self.status = "就绪".into();
            }
            let active = self.page() == *t;
            if active || res.hovered() {
                panel(ui, r, if active { BLUE } else { HOVER }, 5);
            }
            let color = if active { C::WHITE } else { TEXT };
            let x = r.center().x - if *t == Tool::Flip { 35. } else { 29. };
            tab_icon(ui, pos2(x, r.center().y), *t, color);
            text(ui, r.translate(vec2(10., 0.)), t.title(), 13., color);
        }
    }

    fn drop_bar(&mut self, ui: &mut Ui, frame: &eframe::Frame, w: f32) {
        let area = rect(11., 80., w - 22., 45.);
        let hovered = ui.input(|i| !i.raw.hovered_files.is_empty());
        panel(
            ui,
            area,
            if hovered {
                C::from_rgb(36, 48, 72)
            } else {
                C::from_rgb(33, 34, 39)
            },
            7,
        );
        border(ui, area, if hovered { BLUE } else { EDGE }, 7);
        let count = self.items().len();
        let x = w - if count > 0 { 153. } else { 124. };
        let label = rect(16., 86., x - 22., 33.);
        let click = hit(ui, label);
        if count > 0 {
            glyph(ui, rect(23., 90., 19., 25.), "\u{ea37}", 14., MUTED);
            let desc = if self.opts.show_list {
                "收起"
            } else {
                "展开"
            };
            left(
                ui,
                rect(49., 86., x - 50., 33.),
                &format!("已选 {count} 张 · {desc}"),
                if click.hovered() { BAND[2] } else { TEXT },
            );
            if click.on_hover_text("展开或收起缩略图  Ctrl+B").clicked() {
                self.opts.show_list = !self.opts.show_list;
            }
        } else {
            glyph(ui, rect(23., 90., 19., 25.), "\u{eb9f}", 16., MUTED);
            left(
                ui,
                rect(49., 86., x - 50., 33.),
                "拖入图片或文件夹",
                if click.hovered() { BAND[2] } else { MUTED },
            );
            if click.clicked() {
                self.pick(frame, false);
            }
        }
        if action(ui, rect(x, 89., 74., 27.), "选择图片", false)
            .on_hover_text("Ctrl+O")
            .clicked()
        {
            self.pick(frame, false);
        }
        if tool(
            ui,
            rect(x + 79., 89., 25., 27.),
            FOLDER,
            "添加文件夹",
            false,
        )
        .clicked()
        {
            self.pick(frame, true);
        }
        if count > 0
            && tool(
                ui,
                rect(x + 108., 89., 25., 27.),
                "\u{e74d}",
                "移除所选，未选中则清空列表",
                false,
            )
            .clicked()
        {
            self.remove();
        }
    }
}

impl App {
    fn files(&mut self, ui: &mut Ui, w: f32, h: f32) {
        let area = rect(11., 131., w - 22., h - 253.);
        let mut list = ui.new_child(
            UiBuilder::new()
                .max_rect(area)
                .layout(Layout::top_down(Align::LEFT)),
        );
        list.set_clip_rect(area);
        list.spacing_mut().item_spacing.y = 3.;
        let mut target = None;
        ScrollArea::vertical()
            .id_salt(self.opts.tool)
            .max_height(area.height())
            .show_rows(&mut list, 46., self.items().len(), |ui, rows| {
                for i in rows {
                    let path = self.items()[i].path.clone();
                    self.thumbnail(&path);
                    let (r, res) = ui.allocate_exact_size(
                        vec2(ui.available_width() - 9., 46.),
                        Sense::click_and_drag(),
                    );
                    let mark = self.selected.contains(&i);
                    panel(
                        ui,
                        r,
                        if mark {
                            C::from_rgb(42, 62, 95)
                        } else if res.hovered() {
                            HOVER
                        } else {
                            BAR
                        },
                        6,
                    );
                    if mark {
                        border(ui, r, BLUE, 6);
                    }
                    let (x, y) = (r.left(), r.top());
                    text(ui, rect(x, y, 26., 46.), &(i + 1).to_string(), 12., MUTED);
                    let mut info = "读取中…";
                    if let Some(Some(thumb)) = self.thumbs.get(&path) {
                        let size = thumb.texture.size_vec2();
                        let factor = (44. / size.x).min(36. / size.y);
                        ui.painter().image(
                            thumb.texture.id(),
                            Rect::from_center_size(pos2(x + 50., y + 23.), size * factor),
                            rect(0., 0., 1., 1.),
                            C::WHITE,
                        );
                        info = &thumb.size;
                    }
                    left(
                        ui,
                        rect(x + 82., y + 4., r.width() - 90., 19.),
                        &app::name(&path),
                        TEXT,
                    );
                    left(
                        ui,
                        rect(x + 82., y + 23., r.width() - 90., 18.),
                        info,
                        MUTED,
                    );
                    if res.clicked() {
                        if !ui.input(|i| i.modifiers.ctrl) {
                            self.selected.clear();
                        }
                        if !self.selected.insert(i) {
                            self.selected.remove(&i);
                        }
                    }
                    if res.double_clicked() {
                        app::open(&path);
                    }
                    if res.drag_started() {
                        self.drag_index = Some(i);
                    }
                    if let Some(index) = self.drag_index
                        && ui.rect_contains_pointer(r)
                    {
                        let y = if i > index { r.bottom() - 2. } else { r.top() };
                        panel(ui, rect(x, y, r.width(), 2.), BAND[2], 1);
                        target = Some(i);
                    }
                    res.on_hover_text(path.display().to_string());
                }
            });
        if ui.input(|i| i.pointer.any_released())
            && let (Some(src), Some(dst)) = (self.drag_index.take(), target)
        {
            let items = &mut self.lists[self.opts.tool];
            if src < items.len() && dst < items.len() {
                let a = items.remove(src);
                items.insert(dst, a);
                self.selected.clear();
                self.selected.insert(dst);
            }
        }
    }

    fn channels(&mut self, ui: &mut Ui, frame: &eframe::Frame, w: f32, h: f32) {
        let step = (h - 200.) / 4.;
        for i in 0..4 {
            let y = 80. + step * i as f32;
            let r = rect(11., y, w - 22., step - 4.);
            self.channel_rects[i] = r;
            let over = ui.input(|i| !i.raw.hovered_files.is_empty())
                && app::drop_position(ui.ctx()).is_some_and(|pos| r.contains(pos));
            panel(ui, r, BAR, 5);
            border(ui, r, if over { BLUE } else { EDGE }, 5);
            let top = r.center().y - 13.;
            panel(
                ui,
                rect(18., top + 1., 24., 24.),
                BAND[i].gamma_multiply(0.20),
                4,
            );
            text(
                ui,
                rect(18., top, 24., 26.),
                &LETTERS[i].to_string(),
                14.,
                BAND[i],
            );
            let src = rect(46., top, w - 183., 26.);
            let pick = hit(ui, src);
            let placeholder = if i == 3 {
                "选择图片（可选）"
            } else {
                "选择或拖入图片"
            };
            let path = &self.manual.slots[i];
            let title = path
                .as_deref()
                .map(app::name)
                .unwrap_or_else(|| placeholder.into());
            left(
                ui,
                src.shrink2(vec2(5., 0.)),
                &title,
                if pick.hovered() {
                    BAND[2]
                } else if path.is_some() {
                    TEXT
                } else {
                    MUTED
                },
            );
            if pick
                .on_hover_text(
                    path.as_ref()
                        .map_or(placeholder.into(), |p| p.display().to_string()),
                )
                .clicked()
                && let Some(path) = rfd::FileDialog::new()
                    .set_parent(frame)
                    .add_filter("图片", imaging::EXTENSIONS)
                    .pick_file()
            {
                self.manual.slots[i] = Some(path);
                self.manual.sources[i] = 0;
            }
            let source = &mut self.manual.sources[i];
            let select = action(
                ui,
                rect(w - 125., top, 77., 26.),
                &format!("{}   ﹀", SOURCES[*source]),
                false,
            );
            popup(ui, &select, select.rect, i >= 2, |ui| {
                for (j, s) in SOURCES.iter().enumerate() {
                    ui.selectable_value(source, j, *s);
                }
            });
            if tool(
                ui,
                rect(w - 43., top, 26., 26.),
                "\u{e711}",
                "清除源图",
                false,
            )
            .clicked()
            {
                self.manual.slots[i] = None;
                *source = 0;
            }
        }
    }

    fn stitch_options(&mut self, ui: &mut Ui, w: f32, y: f32) {
        let prefs = &mut self.opts;
        left(ui, rect(11., y, 36., 28.), "名称", MUTED);
        let field = rect(46., y, w - 198., 28.);
        panel(ui, field, C::from_rgb(22, 23, 27), 5);
        border(ui, field, EDGE, 5);
        let edit = ui.put(
            rect(52., y + 3., field.width() - 32., 22.),
            TextEdit::singleline(&mut prefs.name)
                .frame(false)
                .desired_width(field.width() - 32.)
                .vertical_align(Align::Center),
        );
        if let Ok(p) = imaging::stitch_target(Path::new(""), prefs) {
            edit.on_hover_text(p.display().to_string());
        }
        let select = tool(
            ui,
            rect(w - 178., y + 2., 24., 24.),
            "\u{e70d}",
            "常用名称",
            false,
        );
        popup(ui, &select, field, false, |ui| {
            ScrollArea::vertical().max_height(82.).show(ui, |ui| {
                for n in &prefs.names {
                    if ui
                        .selectable_label(n == &prefs.name, n)
                        .on_hover_text(n)
                        .clicked()
                    {
                        prefs.name = n.clone();
                    }
                }
            });
        });
        if tool(
            ui,
            rect(w - 151., y + 2., 25., 24.),
            "\u{e710}",
            "保存常用名称",
            false,
        )
        .clicked()
        {
            let n = prefs.name.trim().to_owned();
            if !n.is_empty() && !prefs.names.contains(&n) {
                prefs.names.push(n);
                prefs.names.sort_by(|a, b| batch::natural_cmp(a, b));
                self.status = "已保存名称".into();
            } else {
                self.status = "名称已存在或为空".into();
            }
        }
        if tool(
            ui,
            rect(w - 125., y + 2., 25., 24.),
            "\u{e738}",
            "移除常用名称",
            false,
        )
        .clicked()
            && let Some(i) = prefs.names.iter().position(|s| s == &prefs.name)
        {
            prefs.names.remove(i);
            prefs.name = prefs.names.first().cloned().unwrap_or_default();
        }
        let formats = ["JPG", "PNG"];
        let i = segments(
            ui,
            rect(w - 97., y, 86., 28.),
            &formats,
            usize::from(prefs.format == "PNG"),
        );
        prefs.format = formats[i].to_string();
        let top = y + 34.;
        check(
            ui,
            rect(11., top, 76., 23.),
            "加日期",
            &mut prefs.date,
            TEXT,
        );
        check(
            ui,
            rect(w * 0.25, top, 76., 23.),
            "加序号",
            &mut prefs.index,
            TEXT,
        );
        check(
            ui,
            rect(w * 0.477, top, 99., 23.),
            "新建文件夹",
            &mut prefs.subfolder,
            TEXT,
        );
        let more = rect(w - 97., top, 86., 23.);
        let res = hit(ui, more);
        if res.hovered() {
            panel(ui, more, HOVER, 4);
        }
        text(
            ui,
            rect(w - 91., top, 64., 23.),
            if prefs.delete_originals {
                "删除原图"
            } else {
                "更多"
            },
            13.,
            if prefs.delete_originals {
                BAND[0]
            } else {
                MUTED
            },
        );
        glyph(ui, rect(w - 26., top, 14., 23.), "\u{e70d}", 11., MUTED);
        let menu = rect(more.right() - 242., more.top(), 242., more.height());
        popup(ui, &res, menu, true, |ui| {
            ui.checkbox(&mut prefs.open_folder, "完成后打开文件夹");
            ui.checkbox(&mut prefs.delete_originals, "拼接后删除原图（执行前确认）");
        });
    }

    fn options(&mut self, ui: &mut Ui, w: f32, y: f32) {
        match self.page() {
            Tool::Stitch => self.stitch_options(ui, w, y),
            Tool::Split => {
                left(ui, rect(11., y, 72., 24.), "导出通道", MUTED);
                for i in 0..4 {
                    check(
                        ui,
                        rect(88. + (w - 134.) * i as f32 / 3., y, 40., 24.),
                        &LETTERS[i].to_string(),
                        &mut self.bands[i],
                        BAND[i],
                    );
                }
                left(ui, rect(11., y + 30., 154., 27.), "保存到原目录", MUTED);
                self.opts.split_png = segments(
                    ui,
                    rect(w - 169., y + 28., 158., 29.),
                    &["跟随原图", "PNG"],
                    self.opts.split_png as usize,
                ) == 1;
            }
            Tool::Flip => {
                check(
                    ui,
                    rect(11., y, 173., 25.),
                    "添加 _FlipG 后缀",
                    &mut self.opts.flip_suffix,
                    TEXT,
                );
                check(
                    ui,
                    rect(w * 0.52, y, 176., 25.),
                    "新建 FlipG 文件夹",
                    &mut self.opts.flip_folder,
                    TEXT,
                );
                let folder = if self.opts.flip_folder { "FlipG\\" } else { "" };
                let suffix = if self.opts.flip_suffix { "_FlipG" } else { "" };
                left(
                    ui,
                    rect(11., y + 29., w - 22., 26.),
                    &format!("原目录\\{folder}原名{suffix}.png   ·   重名加序号"),
                    MUTED,
                );
            }
            Tool::Pack => {
                self.is_manual = segments(
                    ui,
                    rect(11., y, w - 22., 29.),
                    &["自动匹配", "手动指定"],
                    self.is_manual as usize,
                ) == 1;
                let hint = if self.is_manual {
                    "点击或拖入源图，选择读取通道。A 可选。"
                } else {
                    "按 _R、_G、_B 和可选的 _A 配组，保存为 PNG"
                };
                left(ui, rect(11., y + 30., w - 22., 25.), hint, MUTED);
            }
        }
    }
}

use std::path::Path;

fn resize_border(ui: &Ui, w: f32, h: f32) {
    if ui.input(|i| i.viewport().maximized.unwrap_or(false)) {
        return;
    }
    use ResizeDirection::*;
    let c = 4.;
    for (direction, r, cursor) in [
        (
            North,
            rect(c, 0., w - 2. * c, c),
            CursorIcon::ResizeVertical,
        ),
        (
            South,
            rect(c, h - c, w - 2. * c, c),
            CursorIcon::ResizeVertical,
        ),
        (
            West,
            rect(0., c, c, h - 2. * c),
            CursorIcon::ResizeHorizontal,
        ),
        (
            East,
            rect(w - c, c, c, h - 2. * c),
            CursorIcon::ResizeHorizontal,
        ),
        (NorthWest, rect(0., 0., c, c), CursorIcon::ResizeNwSe),
        (SouthWest, rect(0., h - c, c, c), CursorIcon::ResizeNeSw),
        (NorthEast, rect(w - c, 0., c, c), CursorIcon::ResizeNeSw),
        (SouthEast, rect(w - c, h - c, c, c), CursorIcon::ResizeNwSe),
    ] {
        let res = ui
            .interact(r, Id::new(("resize", direction as usize)), Sense::drag())
            .on_hover_cursor(cursor);
        if res.drag_started() {
            ui.ctx().send_viewport_cmd(Cmd::BeginResize(direction));
        }
    }
}

impl App {
    fn draw(&mut self, ui: &mut Ui, frame: &eframe::Frame, size: Vec2) {
        let (w, h) = (size.x, size.y);
        self.title_bar(ui, w);
        if self.busy {
            ui.disable();
        }
        self.tabs(ui, w);
        if self.assigned() {
            self.channels(ui, frame, w, h);
        } else {
            self.drop_bar(ui, frame, w);
            if self.expanded() && h > 300. {
                self.files(ui, w, h);
            }
        }
        self.options(ui, w, h - 112.);
        let top = h - 46.;
        panel(ui, rect(0., top, w, 46.), BAR, 0);
        panel(ui, rect(0., top, w, 1.), EDGE, 0);
        if !self.assigned() {
            check(
                ui,
                rect(11., top + 8., 100., 30.),
                "拖入即处理",
                &mut self.opts.instant,
                MUTED,
            );
        }
        let left_x = if self.assigned() { 11. } else { 114. };
        let right = w - if self.recent.is_empty() { 128. } else { 156. };
        let area = rect(left_x, top + 8., right - left_x, 30.);
        left(ui, area, &self.status, MUTED);
        ui.interact(area, Id::new("status"), Sense::hover())
            .on_hover_text(&self.status);
        if !self.recent.is_empty()
            && tool(
                ui,
                rect(w - 151., top + 10., 24., 26.),
                FOLDER,
                "打开输出目录",
                false,
            )
            .clicked()
        {
            app::open(&self.recent[0]);
        }
        let label = if self.busy {
            "处理中…"
        } else if self.assigned() {
            "合并另存为…"
        } else if self.page() == Tool::Stitch {
            "开始拼接"
        } else {
            self.page().title()
        };
        if action(ui, rect(w - 120., top + 7., 109., 32.), label, true)
            .on_hover_text("Ctrl + Enter")
            .clicked()
        {
            self.execute(frame);
        }
        border(ui, rect(0., 0., w, h), EDGE, 0);
        resize_border(ui, w, h);
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &Context, frame: &mut eframe::Frame) {
        self.poll();
        if self.busy && ctx.input(|i| i.viewport().close_requested()) {
            ctx.send_viewport_cmd(Cmd::CancelClose);
            self.status = "请等待处理完成".into();
        }
        if !self.busy {
            self.input(ctx, frame);
        }
        let size = ctx.screen_rect().size();
        CentralPanel::default()
            .frame(Frame::NONE.fill(BG))
            .show(ctx, |ui| self.draw(ui, frame, size));
        if !ctx.input(|i| {
            i.viewport().maximized.unwrap_or(false) || i.viewport().minimized.unwrap_or(false)
        }) {
            let extra = if self.assigned() || self.expanded() {
                crate::EXPAND_HEIGHT
            } else {
                0.
            };
            if extra != self.extra {
                let change = extra - self.extra;
                self.extra = extra;
                ctx.send_viewport_cmd(Cmd::MinInnerSize(vec2(390., 246. + extra)));
                ctx.send_viewport_cmd(Cmd::InnerSize(vec2(
                    size.x,
                    (size.y + change).max(246. + extra),
                )));
                ctx.request_repaint();
            } else if size.y >= 246. + extra {
                self.opts.compact_width = size.x.round() as u32;
                self.opts.compact_height = (size.y - extra).round() as u32;
            }
        }
    }
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        if let Err(e) = self.opts.save(&self.dir) {
            app::warn(&format!("无法保存设置\n{e:#}"));
        }
    }
}
