//! Windows 11 look: Mica backdrop, palette, icons, controls and the built-in title bar.
//!
//! Where Mica is not available (Windows 10, Linux, macOS) the windows get a plain background.

use eframe::egui::{
    self, Align2, Color32, CursorIcon, FontFamily, FontId, Id, Pos2, Rect, ResizeDirection,
    Response, Rounding, Sense, Stroke, Ui, Vec2, ViewportCommand, WidgetInfo, WidgetType, pos2,
    vec2,
};

use crate::i18n::{Language, tr};

/// Only Windows gets the built-in title bar; other systems keep their own window frame.
pub const CUSTOM_FRAME: bool = cfg!(windows);

pub const ACCENT: Color32 = Color32::from_rgb(234, 113, 40);
const ON_ACCENT: Color32 = Color32::from_rgb(28, 13, 4);

/// Semibold family for titles and the main button. `setup_fonts` always registers it.
pub fn semibold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("semi".into()))
}

pub struct Palette {
    pub text: Color32,
    pub sub: Color32,
    /// Plain window background, used when there is no Mica.
    pub base: Color32,
    pub popup: Color32,
    pub card: Color32,
    pub line: Color32,
    /// Outline of a window without Mica.
    pub edge: Color32,
    pub button: Color32,
    pub hover: Color32,
    /// Selected rows and selected text.
    pub selected: Color32,
    pub field: Color32,
    pub footer: Color32,
    pub track: Color32,
    pub error: Color32,
    pub error_fill: Color32,
    pub ok: Color32,
    pub icon: Color32,
}

pub fn palette(dark: bool) -> Palette {
    // Premultiplied by hand: `from_white_alpha` goes through linear space and comes out too bright.
    let white = |a: u8| Color32::from_rgba_premultiplied(a, a, a, a);
    let black = Color32::from_black_alpha;
    if dark {
        Palette {
            text: Color32::from_rgb(246, 242, 240),
            sub: Color32::from_rgb(207, 198, 194),
            base: Color32::from_rgb(31, 27, 29),
            popup: Color32::from_rgb(43, 38, 40),
            card: white(11),
            line: white(20),
            edge: Color32::from_rgb(74, 67, 69),
            button: white(18),
            hover: white(32),
            selected: Color32::from_rgba_premultiplied(83, 40, 14, 90),
            field: black(72),
            footer: black(52),
            track: white(34),
            error: Color32::from_rgb(255, 157, 146),
            error_fill: Color32::from_rgba_premultiplied(45, 10, 7, 58),
            ok: Color32::from_rgb(120, 214, 150),
            icon: Color32::from_rgb(243, 154, 99),
        }
    } else {
        Palette {
            text: Color32::from_rgb(32, 27, 25),
            sub: Color32::from_rgb(92, 82, 78),
            base: Color32::from_rgb(245, 241, 239),
            popup: Color32::from_rgb(252, 250, 249),
            card: white(150),
            line: black(24),
            edge: Color32::from_rgb(196, 188, 184),
            button: white(190),
            hover: white(245),
            selected: Color32::from_rgba_premultiplied(83, 40, 14, 90),
            field: white(215),
            footer: black(12),
            track: black(34),
            error: Color32::from_rgb(176, 32, 20),
            error_fill: Color32::from_rgba_premultiplied(20, 4, 3, 26),
            ok: Color32::from_rgb(20, 115, 60),
            icon: Color32::from_rgb(190, 78, 14),
        }
    }
}

#[cfg(windows)]
const SYSTEM_BACKDROP_TYPE: u32 = 38;
#[cfg(windows)]
const NO_BACKDROP: i32 = 1;

/// Mica backdrop of a window (Windows 11 22H2 or later).
#[cfg(windows)]
#[derive(Clone, Copy)]
pub struct Backdrop {
    hwnd: isize,
    pub active: bool,
}

#[cfg(windows)]
impl Backdrop {
    pub fn new(cc: &eframe::CreationContext<'_>, dark: bool) -> Self {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        let hwnd = match cc.window_handle().map(|h| h.as_raw()) {
            Ok(RawWindowHandle::Win32(h)) => h.hwnd.get(),
            _ => 0,
        };
        let mut backdrop = Self::apply(hwnd, dark);
        // Lets the plain background be checked on Windows 11 too.
        if std::env::var_os("RUSTYRAR_NO_MICA").is_some() {
            backdrop.set(SYSTEM_BACKDROP_TYPE, NO_BACKDROP);
            backdrop.active = false;
        }
        backdrop
    }

    fn apply(hwnd: isize, dark: bool) -> Self {
        const CORNER_PREFERENCE: u32 = 33;
        const ROUND: i32 = 2;
        const MICA: i32 = 2;

        let mut backdrop = Self { hwnd, active: false };
        backdrop.set_dark(dark);
        backdrop.set(CORNER_PREFERENCE, ROUND);
        backdrop.active = backdrop.set(SYSTEM_BACKDROP_TYPE, MICA);
        backdrop
    }

    /// Gives a dialog the same look and keeps it above this window.
    /// egui does not expose the handle of its child windows, so it is found by title.
    /// Returns the backdrop of the dialog, which can fail even when this window has one.
    fn adopt(self, ctx: &egui::Context, id: &str, title: &str, dark: bool) -> Self {
        #[link(name = "user32")]
        unsafe extern "system" {
            fn FindWindowExW(parent: isize, after: isize, class: *const u16, title: *const u16) -> isize;
            fn GetWindowThreadProcessId(hwnd: isize, process: *mut u32) -> u32;
            fn GetWindowLongPtrW(hwnd: isize, index: i32) -> isize;
            fn SetWindowLongPtrW(hwnd: isize, index: i32, value: isize) -> isize;
        }
        #[link(name = "dwmapi")]
        unsafe extern "system" {
            fn DwmExtendFrameIntoClientArea(hwnd: isize, margins: *const [i32; 4]) -> i32;
        }
        const OWNER: i32 = -8;
        const STYLE: i32 = -16;
        const SYSTEM_MENU: isize = 0x0008_0000;

        let wide: Vec<u16> = title.encode_utf16().chain([0]).collect();
        let mut hwnd = 0;
        loop {
            // SAFETY: `wide` ends in zero and outlives the call; the rest are plain values.
            hwnd = unsafe { FindWindowExW(0, hwnd, std::ptr::null(), wide.as_ptr()) };
            if hwnd == 0 {
                return Self { hwnd, active: false };
            }
            let mut process = 0;
            // SAFETY: `process` is a valid u32 to write to.
            unsafe { GetWindowThreadProcessId(hwnd, &mut process) };
            if process == std::process::id() {
                break;
            }
        }
        // winit resets the dark attribute when the system theme changes, so that is part of the key.
        let state = (hwnd, dark, ctx.system_theme());
        let id = Id::new(("mica", id));
        if let Some((known, active)) = ctx.data(|d| d.get_temp::<((isize, bool, Option<egui::Theme>), bool)>(id))
            && known == state
        {
            return Self { hwnd, active };
        }
        // SAFETY: both windows belong to this process.
        unsafe { SetWindowLongPtrW(hwnd, OWNER, self.hwnd) };
        let child = if self.active {
            Self::apply(hwnd, dark)
        } else {
            let child = Self { hwnd, active: false };
            child.set_dark(dark);
            child
        };
        if child.active {
            // SAFETY: the window belongs to this process and the margins outlive the call.
            unsafe {
                // Without the extended frame Windows paints black instead of Mica. With it, Windows
                // draws its own X under ours, unless the system menu is removed.
                let style = GetWindowLongPtrW(hwnd, STYLE);
                SetWindowLongPtrW(hwnd, STYLE, style & !SYSTEM_MENU);
                DwmExtendFrameIntoClientArea(hwnd, &[-1; 4]);
            }
        }
        ctx.data_mut(|d| d.insert_temp(id, (state, child.active)));
        child
    }

    pub fn set_dark(&self, dark: bool) {
        const USE_IMMERSIVE_DARK_MODE: u32 = 20;
        self.set(USE_IMMERSIVE_DARK_MODE, i32::from(dark));
    }

    fn set(&self, attribute: u32, value: i32) -> bool {
        #[link(name = "dwmapi")]
        unsafe extern "system" {
            fn DwmSetWindowAttribute(hwnd: isize, attr: u32, value: *const i32, size: u32) -> i32;
        }
        // SAFETY: `hwnd` is our own window and `value` points to a valid i32 during the call.
        self.hwnd != 0 && unsafe { DwmSetWindowAttribute(self.hwnd, attribute, &value, 4) } == 0
    }
}

#[cfg(not(windows))]
#[derive(Clone, Copy)]
pub struct Backdrop {
    pub active: bool,
}

#[cfg(not(windows))]
impl Backdrop {
    pub fn new(_cc: &eframe::CreationContext<'_>, _dark: bool) -> Self {
        Self { active: false }
    }

    pub fn set_dark(&self, _dark: bool) {}

    fn adopt(self, _ctx: &egui::Context, _id: &str, _title: &str, _dark: bool) -> Self {
        self
    }
}

#[derive(Clone, Copy)]
pub enum Icon {
    Add,
    Open,
    ExtractTo,
    Smart,
    Check,
    Find,
    Info,
    Settings,
    More,
    Folder,
    File,
    Lock,
    Warn,
    Eye,
    Remove,
    Up,
}

/// Draws a line icon on a 16 × 16 grid.
pub fn icon(painter: &egui::Painter, center: Pos2, size: f32, icon: Icon, color: Color32) {
    let k = size / 16.0;
    let at = |x: f32, y: f32| center + vec2(x - 8.0, y - 8.0) * k;
    let stroke = Stroke::new(1.25_f32 * k.max(0.9), color);
    let line = |pts: &[(f32, f32)]| {
        let pts = pts.iter().map(|&(x, y)| at(x, y)).collect();
        painter.add(egui::Shape::line(pts, stroke));
    };
    let ring = |x: f32, y: f32, r: f32| {
        painter.circle_stroke(at(x, y), r * k, stroke);
    };
    let dot = |x: f32, y: f32, r: f32| {
        painter.circle_filled(at(x, y), r * k, color);
    };
    match icon {
        Icon::Add => {
            line(&[(8.0, 2.5), (8.0, 13.5)]);
            line(&[(2.5, 8.0), (13.5, 8.0)]);
        }
        Icon::Open => {
            line(&[(2.0, 12.5), (2.0, 3.5), (6.0, 3.5), (7.5, 5.3), (13.0, 5.3), (13.0, 7.3)]);
            line(&[(2.0, 12.5), (4.0, 7.3), (14.5, 7.3), (12.5, 12.5), (2.0, 12.5)]);
        }
        Icon::ExtractTo => {
            line(&[(8.0, 10.0), (8.0, 2.4)]);
            line(&[(5.0, 5.2), (8.0, 2.2), (11.0, 5.2)]);
            line(&[(2.5, 9.5), (2.5, 13.5), (13.5, 13.5), (13.5, 9.5)]);
        }
        Icon::Smart => line(&[
            (9.2, 1.8),
            (3.6, 9.0),
            (7.6, 9.0),
            (6.8, 14.2),
            (12.4, 7.0),
            (8.4, 7.0),
            (9.2, 1.8),
        ]),
        Icon::Check => line(&[(2.8, 8.5), (6.2, 11.9), (13.2, 4.6)]),
        Icon::Find => {
            ring(7.0, 7.0, 4.4);
            line(&[(10.2, 10.2), (14.0, 14.0)]);
        }
        Icon::Info => {
            ring(8.0, 8.0, 6.2);
            line(&[(8.0, 7.4), (8.0, 11.2)]);
            dot(8.0, 5.0, 0.85);
        }
        Icon::Settings => {
            ring(8.0, 8.0, 2.1);
            ring(8.0, 8.0, 4.7);
            for i in 0..8 {
                let (s, c) = (i as f32 * std::f32::consts::FRAC_PI_4).sin_cos();
                line(&[(8.0 + c * 4.7, 8.0 + s * 4.7), (8.0 + c * 6.6, 8.0 + s * 6.6)]);
            }
        }
        Icon::More => {
            for x in [3.0, 8.0, 13.0] {
                dot(x, 8.0, 1.15);
            }
        }
        Icon::Folder => line(&[
            (1.8, 12.8),
            (1.8, 3.2),
            (6.2, 3.2),
            (7.8, 5.1),
            (14.2, 5.1),
            (14.2, 12.8),
            (1.8, 12.8),
        ]),
        Icon::File => {
            line(&[(3.5, 1.8), (9.5, 1.8), (12.5, 4.8), (12.5, 14.2), (3.5, 14.2), (3.5, 1.8)]);
            line(&[(9.5, 1.8), (9.5, 4.8), (12.5, 4.8)]);
        }
        Icon::Lock => {
            line(&[(4.0, 7.2), (12.0, 7.2), (12.0, 13.4), (4.0, 13.4), (4.0, 7.2)]);
            line(&[(5.6, 7.2), (5.6, 4.4), (6.7, 2.9), (9.3, 2.9), (10.4, 4.4), (10.4, 7.2)]);
        }
        Icon::Warn => {
            line(&[(8.0, 2.2), (14.3, 13.5), (1.7, 13.5), (8.0, 2.2)]);
            line(&[(8.0, 6.4), (8.0, 9.8)]);
            dot(8.0, 11.7, 0.75);
        }
        Icon::Remove => {
            line(&[(4.0, 4.0), (12.0, 12.0)]);
            line(&[(12.0, 4.0), (4.0, 12.0)]);
        }
        Icon::Up => {
            line(&[(8.0, 13.0), (8.0, 3.2)]);
            line(&[(4.0, 7.0), (8.0, 3.0), (12.0, 7.0)]);
        }
        Icon::Eye => {
            let lid = |sign: f32| {
                let pts: Vec<_> = (0..=12)
                    .map(|i| {
                        let t = i as f32 / 12.0;
                        (1.5 + 13.0 * t, 8.0 + sign * 4.3 * (t * std::f32::consts::PI).sin())
                    })
                    .collect();
                line(&pts);
            };
            lid(-1.0);
            lid(1.0);
            ring(8.0, 8.0, 1.9);
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Primary,
    Normal,
    /// No background until the mouse is over it (toolbar).
    Subtle,
}

/// Horizontal padding of a toolbar button, on each side.
pub const SUBTLE_PAD: f32 = 11.0;

/// Windows 11 style button. A `width` of 0 fits the content. `name` is what screen readers get.
#[allow(clippy::too_many_arguments)]
pub fn named_button(
    ui: &mut Ui,
    p: &Palette,
    label: &str,
    glyph: Option<Icon>,
    kind: Kind,
    enabled: bool,
    width: f32,
    name: &str,
) -> Response {
    let font = if kind == Kind::Primary {
        semibold(14.0)
    } else {
        FontId::proportional(14.0)
    };
    let color = match (enabled, kind) {
        (false, _) => p.sub.gamma_multiply(0.45),
        (true, Kind::Primary) => ON_ACCENT,
        (true, _) => p.text,
    };
    let line_font = font.clone();
    let galley = ui.painter().layout_no_wrap(label.to_owned(), font, color);
    let gap = if glyph.is_some() && !label.is_empty() { 8.0 } else { 0.0 };
    let glyph_w = if glyph.is_some() { 16.0 } else { 0.0 };
    let content = glyph_w + gap + galley.size().x;
    let pad = if kind == Kind::Subtle { SUBTLE_PAD } else { 16.0 };
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, resp) = ui.allocate_exact_size(vec2((content + pad * 2.0).max(width), 34.0), sense);
    resp.widget_info(|| WidgetInfo::labeled(WidgetType::Button, enabled, name));

    let hot = enabled && resp.hovered();
    let fill = match kind {
        Kind::Primary if !enabled => p.button,
        Kind::Primary if hot => Color32::from_rgb(243, 133, 69),
        Kind::Primary => ACCENT,
        _ if hot => p.hover,
        Kind::Normal => p.button,
        Kind::Subtle => Color32::TRANSPARENT,
    };
    let border = if resp.has_focus() {
        Stroke::new(2.0_f32, p.text)
    } else if kind == Kind::Normal {
        Stroke::new(1.0_f32, p.line)
    } else {
        Stroke::NONE
    };
    let top = text_top(ui, &line_font, rect.center().y);
    let painter = ui.painter();
    painter.rect(rect.shrink(0.5), Rounding::same(6.0), fill, border);
    // An icon has a little empty space at its left, so the pair needs to start a bit earlier.
    let left = rect.center().x - content / 2.0 - if glyph_w > 0.0 && gap > 0.0 { 1.0 } else { 0.0 };
    if let Some(g) = glyph {
        icon(painter, pos2(left + 8.0, rect.center().y), 16.0, g, color);
    }
    let text_pos = pos2(left + glyph_w + gap, top);
    painter.galley(text_pos, galley, color);
    resp
}

/// `named_button` whose label is also its name.
pub fn button(
    ui: &mut Ui,
    p: &Palette,
    label: &str,
    glyph: Option<Icon>,
    kind: Kind,
    enabled: bool,
    width: f32,
) -> Response {
    named_button(ui, p, label, glyph, kind, enabled, width, label)
}

/// Area that moves the window. Call it before the controls that go on top of it.
pub fn drag_zone(ui: &mut Ui, rect: Rect, can_maximize: bool) {
    let resp = ui.interact(rect, Id::new("move_window"), Sense::click_and_drag());
    if can_maximize && resp.double_clicked() {
        toggle_maximized(ui.ctx());
    } else if resp.drag_started_by(egui::PointerButton::Primary) {
        ui.ctx().send_viewport_cmd(ViewportCommand::StartDrag);
    }
}

fn toggle_maximized(ctx: &egui::Context) {
    let maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
    ctx.send_viewport_cmd(ViewportCommand::Maximized(!maximized));
}

/// Buttons of each kind of window, from right to left.
pub const MAIN_CAPTION: &[&str] = &["Close", "Maximize", "Minimize"];
pub const QUICK_CAPTION: &[&str] = &["Close", "Minimize"];
const DIALOG_CAPTION: &[&str] = &["Close"];

/// Minimize, maximize and close, drawn on the window itself.
pub fn caption_buttons(ui: &mut Ui, p: &Palette, lang: Language, names: &[&str]) {
    if !CUSTOM_FRAME {
        return;
    }
    const SIZE: Vec2 = vec2(46.0, 34.0);
    let corner = ui.ctx().screen_rect().right_top();
    let maximized = ui.input(|i| i.viewport().maximized.unwrap_or(false));
    for (i, name) in names.iter().enumerate() {
        let min = corner - vec2(SIZE.x * (i as f32 + 1.0), 0.0);
        let rect = Rect::from_min_size(min, SIZE);
        let resp = ui.interact(rect, Id::new(("caption", *name)), Sense::click());
        resp.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, tr(lang, name)));
        let close = *name == "Close";
        let hot = resp.hovered();
        let color = if close && hot { Color32::WHITE } else { p.text };
        let painter = ui.painter();
        if hot {
            let mut round = Rounding::ZERO;
            if close && !maximized {
                round.ne = 8.0;
            }
            let fill = if close { Color32::from_rgb(196, 43, 28) } else { p.hover };
            painter.rect_filled(rect, round, fill);
        }
        let c = rect.center().round();
        let stroke = Stroke::new(1.0_f32, color);
        match *name {
            "Close" => {
                painter.line_segment([c + vec2(-5.0, -5.0), c + vec2(5.0, 5.0)], stroke);
                painter.line_segment([c + vec2(5.0, -5.0), c + vec2(-5.0, 5.0)], stroke);
            }
            "Maximize" if maximized => {
                let back = Rect::from_center_size(c + vec2(1.5, -1.5), Vec2::splat(8.0));
                painter.line_segment([back.left_top(), back.right_top()], stroke);
                painter.line_segment([back.right_top(), back.right_bottom()], stroke);
                let front = Rect::from_center_size(c + vec2(-1.0, 1.0), Vec2::splat(8.0));
                painter.rect_stroke(front, Rounding::same(1.0), stroke);
            }
            "Maximize" => {
                let square = Rect::from_center_size(c, Vec2::splat(10.0));
                painter.rect_stroke(square, Rounding::same(1.5), stroke);
            }
            _ => {
                painter.line_segment([c - vec2(5.0, 0.0), c + vec2(5.0, 0.0)], stroke);
            }
        }
        if resp.clicked() {
            let cmd = match *name {
                "Close" => ViewportCommand::Close,
                "Minimize" => ViewportCommand::Minimized(true),
                _ => ViewportCommand::Maximized(!maximized),
            };
            ui.ctx().send_viewport_cmd(cmd);
        }
    }
}

/// Outline of a window that has neither a system frame nor Mica.
pub fn outline(ctx: &egui::Context, p: &Palette, backdrop: Backdrop) {
    if CUSTOM_FRAME && !backdrop.active {
        let layer = egui::LayerId::new(egui::Order::Foreground, Id::new("window_outline"));
        let rect = ctx.screen_rect().shrink(0.5);
        ctx.layer_painter(layer).rect_stroke(rect, Rounding::ZERO, Stroke::new(1.0_f32, p.edge));
    }
}

/// Without the system frame, the app handles the edges that resize the window.
pub fn resize_edges(ctx: &egui::Context) {
    if !CUSTOM_FRAME {
        return;
    }
    const EDGE: f32 = 5.0;
    let (pos, pressed, down, maximized) = ctx.input(|i| {
        (
            i.pointer.hover_pos(),
            i.pointer.primary_pressed(),
            i.pointer.primary_down(),
            i.viewport().maximized.unwrap_or(false),
        )
    });
    let Some(pos) = pos.filter(|_| !maximized && (pressed || !down)) else {
        return;
    };
    let r = ctx.screen_rect();
    let (n, s) = (pos.y < r.top() + EDGE, pos.y > r.bottom() - EDGE);
    let (w, e) = (pos.x < r.left() + EDGE, pos.x > r.right() - EDGE);
    let (dir, cursor) = match (n, s, w, e) {
        (true, _, true, _) => (ResizeDirection::NorthWest, CursorIcon::ResizeNwSe),
        (true, _, _, true) => (ResizeDirection::NorthEast, CursorIcon::ResizeNeSw),
        (_, true, true, _) => (ResizeDirection::SouthWest, CursorIcon::ResizeNeSw),
        (_, true, _, true) => (ResizeDirection::SouthEast, CursorIcon::ResizeNwSe),
        (true, ..) => (ResizeDirection::North, CursorIcon::ResizeVertical),
        (_, true, ..) => (ResizeDirection::South, CursorIcon::ResizeVertical),
        (_, _, true, _) => (ResizeDirection::West, CursorIcon::ResizeHorizontal),
        (_, _, _, true) => (ResizeDirection::East, CursorIcon::ResizeHorizontal),
        _ => return,
    };
    ctx.set_cursor_icon(cursor);
    if pressed {
        ctx.send_viewport_cmd(ViewportCommand::BeginResize(dir));
    }
}

/// Top of a line of text whose capital letters are centred on `center`. A line also has room for
/// tails such as the one of "g", so text centred by its line looks too low. The result is a whole
/// pixel, because egui rounds the letters and the line apart and could add up to a pixel.
fn text_top(ui: &Ui, font: &FontId, center: f32) -> f32 {
    let scale = ui.ctx().pixels_per_point();
    let line = ui.painter().layout_no_wrap("H".to_owned(), font.clone(), Color32::WHITE);
    let middle = match line.rows.first().and_then(|row| row.glyphs.first()) {
        Some(h) => {
            ((h.pos.y + h.uv_rect.offset.y) * scale).round() + h.uv_rect.size.y * scale / 2.0
        }
        None => line.size().y * scale / 2.0,
    };
    // With half a pixel left over, the text goes up.
    (center * scale - middle - 0.5).ceil() / scale
}

/// Single line of text, cut with an ellipsis if it does not fit. Returns the width used.
pub fn text_in(ui: &Ui, rect: Rect, text: &str, font: FontId, color: Color32, align: Align2) -> f32 {
    let line_font = font.clone();
    let mut job = egui::text::LayoutJob::simple_singleline(text.to_owned(), font, color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(rect.width());
    let galley = ui.painter().layout_job(job);
    let mut pos = align.align_size_within_rect(galley.size(), rect).min;
    if align.y() == egui::Align::Center {
        pos.y = text_top(ui, &line_font, rect.center().y);
    }
    let used = galley.size().x;
    ui.painter().with_clip_rect(rect.intersect(ui.clip_rect())).galley(pos, galley, color);
    used
}

/// Dialog in its own window, with the same look as the main one. The height follows the content,
/// which must end with `dialog_footer`. Returns `false` when the user closes it.
/// `id` stays the same when the language changes, `title` does not.
#[allow(clippy::too_many_arguments)]
pub fn dialog(
    ctx: &egui::Context,
    p: &Palette,
    lang: Language,
    owner: Backdrop,
    id: &str,
    title: &str,
    // The height is only the first guess: later it follows the content.
    initial: Vec2,
    mut content: impl FnMut(&mut Ui),
) -> bool {
    let height_id = Id::new(("dialog_height", id));
    let pos_id = Id::new(("dialog_pos", id));
    let height = ctx.data(|d| d.get_temp::<f32>(height_id)).unwrap_or(initial.y);
    let size = vec2(initial.x, height);
    let mut builder = egui::ViewportBuilder::default()
        .with_title(title)
        .with_inner_size(size)
        .with_decorations(!CUSTOM_FRAME)
        .with_transparent(owner.active)
        .with_resizable(false)
        .with_maximize_button(false)
        .with_minimize_button(false);
    // It opens centred on the program and then stays where the user leaves it.
    let pos = ctx.data(|d| d.get_temp::<Pos2>(pos_id)).or_else(|| {
        let outer = ctx.input(|i| i.viewport().outer_rect)?;
        let pos = outer.center() - size / 2.0;
        ctx.data_mut(|d| d.insert_temp(pos_id, pos));
        Some(pos)
    });
    if let Some(pos) = pos {
        builder = builder.with_position(pos);
    }

    let mut open = true;
    ctx.show_viewport_immediate(egui::ViewportId::from_hash_of(id), builder, |ctx, _| {
        // Escape closes an open list first, and only then the dialog.
        let list_open = ctx.memory(|m| m.any_popup_open());
        let style = ctx.style();
        let backdrop = owner.adopt(ctx, id, title, style.visuals.dark_mode);
        let fill = if backdrop.active { style.visuals.panel_fill } else { p.base };
        let top = if CUSTOM_FRAME { 44.0 } else { 20.0 };
        egui::CentralPanel::default()
            .frame(egui::Frame::none().fill(fill).inner_margin(egui::Margin {
                left: 20.0,
                right: 20.0,
                top,
                bottom: 0.0,
            }))
            .show(ctx, |ui| {
                if CUSTOM_FRAME {
                    let screen = ctx.screen_rect();
                    let bar = Rect::from_min_size(screen.min, vec2(screen.width(), 36.0));
                    drag_zone(ui, bar, false);
                    let text = Rect::from_min_max(bar.min + vec2(20.0, 0.0), bar.max - vec2(56.0, 0.0));
                    text_in(ui, text, title, FontId::proportional(12.0), p.sub, Align2::LEFT_CENTER);
                    caption_buttons(ui, p, lang, DIALOG_CAPTION);
                }
                // The panel itself always fills the window, so only the content is measured.
                let used = ui.scope(|ui| content(ui)).response.rect.bottom().ceil();
                if (used - height).abs() > 0.5 {
                    ctx.data_mut(|d| d.insert_temp(height_id, used));
                    ctx.request_repaint_of(egui::ViewportId::ROOT);
                }
            });
        outline(ctx, p, backdrop);
        let escape = !list_open && ctx.input(|i| i.key_pressed(egui::Key::Escape));
        if escape || ctx.input(|i| i.viewport().close_requested()) {
            open = false;
        }
    });
    if !open {
        ctx.data_mut(|d| d.remove::<Pos2>(pos_id));
    }
    open
}

/// Bottom strip of a dialog, with the buttons aligned to the right.
pub fn dialog_footer(ui: &mut Ui, p: &Palette, buttons: impl FnOnce(&mut Ui)) {
    ui.add_space(12.0);
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 62.0), Sense::hover());
    let full = Rect::from_x_y_ranges(ui.ctx().screen_rect().x_range(), row.y_range());
    let painter = ui.painter().with_clip_rect(full);
    let round = Rounding { sw: 8.0, se: 8.0, ..Rounding::ZERO };
    painter.rect_filled(full, round, p.footer);
    painter.hline(full.x_range(), full.top(), Stroke::new(1.0_f32, p.line));
    let layout = egui::Layout::right_to_left(egui::Align::Center);
    buttons(&mut ui.new_child(
        egui::UiBuilder::new().max_rect(row.shrink2(vec2(0.0, 14.0))).layout(layout),
    ));
}

/// Picks one of several options, spread over the full width.
pub fn segmented<T: Copy + PartialEq>(
    ui: &mut Ui,
    p: &Palette,
    value: &mut T,
    options: &[(T, &str)],
) {
    let (track, _) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::hover());
    ui.painter().rect(track, Rounding::same(7.0), p.field, Stroke::new(1.0_f32, p.line));
    let inner = track.shrink(3.0);
    let w = inner.width() / options.len() as f32;
    for (i, (option, label)) in options.iter().enumerate() {
        let min = inner.min + vec2(w * i as f32, 0.0);
        let cell = Rect::from_min_size(min, vec2(w, inner.height()));
        let resp = ui.interact(cell, ui.id().with(("option", *label)), Sense::click());
        if resp.clicked() {
            *value = *option;
        }
        let selected = *value == *option;
        resp.widget_info(|| {
            WidgetInfo::selected(WidgetType::RadioButton, true, selected, *label)
        });
        let round = Rounding::same(5.0);
        if selected {
            ui.painter().rect_filled(cell, round, ACCENT);
        } else if resp.hovered() {
            ui.painter().rect_filled(cell, round, p.hover);
        }
        if resp.has_focus() {
            ui.painter().rect_stroke(cell, round, Stroke::new(2.0_f32, p.text));
        }
        let (font, color) = if selected {
            (semibold(13.0), ON_ACCENT)
        } else {
            (FontId::proportional(13.0), p.text)
        };
        text_in(ui, cell, label, font, color, Align2::CENTER_CENTER);
    }
}

/// On/off switch. Returns `true` when it was changed.
#[cfg(windows)]
pub fn toggle(ui: &mut Ui, p: &Palette, on: &mut bool, name: &str) -> bool {
    let (rect, resp) = ui.allocate_exact_size(vec2(42.0, 22.0), Sense::click());
    let changed = resp.clicked();
    if changed {
        *on = !*on;
    }
    resp.widget_info(|| WidgetInfo::selected(WidgetType::Checkbox, true, *on, name));
    let t = ui.ctx().animate_bool(resp.id, *on);
    let fill = if *on { ACCENT } else { p.field };
    let edge = if resp.has_focus() {
        Stroke::new(2.0_f32, p.text)
    } else if *on {
        Stroke::NONE
    } else {
        Stroke::new(1.0_f32, p.sub)
    };
    ui.painter().rect(rect, Rounding::same(11.0), fill, edge);
    let x = egui::lerp(rect.left() + 11.0..=rect.right() - 11.0, t);
    let knob = if *on { ON_ACCENT } else { p.sub };
    ui.painter().circle_filled(pos2(x, rect.center().y), 7.0, knob);
    changed
}

/// Text field. `secret` hides the text and adds a button to show it: whether it is visible,
/// and the name of that button.
pub fn text_field(
    ui: &mut Ui,
    p: &Palette,
    value: &mut String,
    hint: &str,
    width: f32,
    mut secret: Option<(&mut bool, &str)>,
) -> Response {
    let (rect, _) = ui.allocate_exact_size(vec2(width, 34.0), Sense::hover());
    ui.painter().rect(rect, Rounding::same(6.0), p.field, Stroke::new(1.0_f32, p.line));
    let mut inner = Rect::from_min_max(rect.min + vec2(12.0, 0.0), rect.max - vec2(10.0, 0.0));
    if let Some((visible, name)) = &mut secret {
        let eye = Rect::from_center_size(rect.right_center() - vec2(20.0, 0.0), vec2(32.0, 26.0));
        let resp = ui.interact(eye, ui.id().with("show_secret"), Sense::click());
        if resp.clicked() {
            **visible = !**visible;
        }
        let shown = **visible;
        resp.widget_info(|| {
            WidgetInfo::selected(WidgetType::Checkbox, true, shown, *name)
        });
        if resp.hovered() || resp.has_focus() {
            ui.painter().rect_filled(eye, Rounding::same(4.0), p.hover);
        }
        let color = if shown { p.icon } else { p.text };
        icon(ui.painter(), eye.center(), 16.0, Icon::Eye, color);
        resp.on_hover_text(*name);
        inner.max.x = eye.left() - 4.0;
    }
    let hide = secret.is_some_and(|(visible, _)| !*visible);
    let layout = egui::Layout::left_to_right(egui::Align::Center);
    let resp = ui.new_child(egui::UiBuilder::new().max_rect(inner).layout(layout)).add(
        egui::TextEdit::singleline(value)
            .password(hide)
            .frame(false)
            .hint_text(egui::RichText::new(hint).color(p.sub))
            .desired_width(inner.width()),
    );
    if resp.has_focus() {
        let line = Rect::from_min_max(
            pos2(rect.left() + 2.0, rect.bottom() - 2.0),
            rect.right_bottom() - vec2(2.0, 0.0),
        );
        ui.painter().rect_filled(line, Rounding::same(1.0), ACCENT);
    }
    resp
}
