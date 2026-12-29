#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! Мордашка: прозрачное окно-питомец с новостями noob-club.ru.
//!
//! Кадр рисуется egui в текстуру OpenGL, забирается из неё и отдаётся Windows
//! как слоистое окно (`UpdateLayeredWindow`) — поэтому альфа настоящая:
//! скругления гладкие, тень мягкая, рамок и подложек нет.

mod autostart;
mod browser;
mod config;
mod face;
mod feed;
mod layered;
mod renderer;
mod schedule;
mod ticker;
mod tray;
mod ui;

use std::sync::mpsc::{channel, Receiver};
use std::time::{Duration, Instant};

use config::Config;
use egui::{self, Color32, Pos2, Rect, Vec2};
use face::{Face, Mood};
use layered::Layered;
use winit::application::ApplicationHandler;
use winit::event::{ElementState, MouseButton, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::window::{Window, WindowId};

/// Размер плитки мордашки в логических пикселях.
/// Ширина карточки окна новостей.
pub(crate) const BUBBLE_W: f32 = 320.0;
/// Поле под тень вокруг карточек.
pub(crate) const PAD: f32 = 16.0;
pub(crate) const BUBBLE_PAD: f32 = 14.0;
pub(crate) const BUBBLE_GAP: f32 = 8.0;

pub(crate) const SETTINGS_W: u32 = 288;
pub(crate) const SETTINGS_H: u32 = 340;
pub(crate) const SETTINGS_PAD: f32 = 6.0;
pub(crate) const HEADER_HEIGHT: f32 = 34.0;
pub(crate) const ACCENT: Color32 = Color32::from_rgb(150, 205, 160);

const DOUBLE_CLICK: Duration = Duration::from_millis(350);
const SLEEP_AFTER: Duration = Duration::from_secs(15 * 60);
const FIRST_CHECK_DELAY: Duration = Duration::from_secs(3);
const BLINK_EVERY: Duration = Duration::from_secs(4);
const BLINK_TIME: Duration = Duration::from_millis(130);
const WINK_EVERY: Duration = Duration::from_secs(7);
const WINK_TIME: Duration = Duration::from_millis(160);

#[derive(Debug)]
enum UserEvent {
    Tray(tray::Command),
    Wake,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    Mascot,
    Bubble,
    Settings,
}

/// Окно со своим egui-контекстом, текстурой кадра и слоистой поверхностью.
struct Unit {
    window: Window,
    layered: Layered,
    ctx: egui::Context,
    state: egui_winit::State,
    painter: egui_glow::Painter,
    framebuffer: glow::Framebuffer,
    texture: glow::Texture,
    gl: std::sync::Arc<glow::Context>,
    /// Во сколько раз рисуем крупнее окна (сглаживание).
    ss: u32,
    /// Буфер для read_pixels: держим один, чтобы не выделять каждый кадр.
    pixels: Vec<u8>,
    size: (u32, u32),
    /// Нужно ли нарисовать кадр: ставится при изменениях и при показе окна.
    needs_frame: bool,
    /// Сколько кадров уже отдано: пока 0, окно просит кадр на каждом тике.
    drawn: u32,
}

impl Unit {
    fn request_frame(&mut self) {
        self.needs_frame = true;
        self.window.request_redraw();
    }

    /// Пересоздаёт буфер кадра и слоистую поверхность под новый размер.
    fn apply_size(&mut self, gl: &std::sync::Arc<glow::Context>, width: u32, height: u32) {
        if self.size == (width, height) {
            return;
        }
        self.layered = Layered::new(&self.window, width as i32, height as i32, false);
        unsafe { renderer::release_target(gl, self.framebuffer, self.texture) };
        let (framebuffer, texture) = unsafe { renderer::create_target(gl, width, height, self.ss) };
        self.framebuffer = framebuffer;
        self.texture = texture;
        self.pixels.clear();
        self.size = (width, height);
        self.request_frame();
    }
}

impl Drop for Unit {
    fn drop(&mut self) {
        // без этого текстуры и буферы кадра копятся при каждом пересоздании окна
        unsafe { renderer::release_target(&self.gl, self.framebuffer, self.texture) };
    }
}

/// Куда попал клик по окну новостей.
enum BubbleClick {
    Close,
    /// Левая стрелка — к более старым новостям.
    Prev,
    /// Правая стрелка — к более свежим.
    Next,
    /// Полоса со стрелками: клик ничего не открывает.
    Footer,
    Body,
}

struct Drag {
    kind: Kind,
    start_global: (f64, f64),
    origin: (i32, i32),
    moved: bool,
}

struct App {
    config: Config,
    gl: Option<renderer::Shared>,
    mascot: Option<Unit>,
    bubble: Option<Unit>,
    settings: Option<Unit>,
    face: Face,
    mood: Mood,
    blinking: bool,
    blink_at: Instant,
    /// Подмигивание одним глазом в покое: какой глаз и когда закончить.
    wink: Option<u8>,
    wink_until: Instant,
    wink_at: Instant,
    wink_side: u8,
    dragging: Option<Drag>,
    news: Option<feed::Item>,
    /// Все новости последней загрузки, свежие сверху.
    items: Vec<feed::Item>,
    /// Какая новость сейчас в окне новостей.
    current: usize,
    bubble_until: Option<Instant>,
    prefetch: Option<Receiver<Result<Vec<feed::Item>, feed::FeedError>>>,
    next_check: Instant,
    sleep_at: Option<Instant>,
    /// Когда новостей не было в последний раз (для «скрывать через N минут»).
    idle_since: Option<Instant>,
    /// Показать последнюю новость при следующей загрузке ленты.
    show_latest: bool,
    /// Время последнего одиночного клика по мордашке (ждём возможного второго).
    mascot_click: Option<Instant>,
    slept_since: Option<Instant>,
    fade: f32,
    fading: bool,
    hidden: bool,
    now: Instant,
    form: Option<ui::SettingsForm>,
    proxy: EventLoopProxy<UserEvent>,
    tray: Option<tray::Tray>,
    ticker: Option<ticker::Ticker>,
    /// Что-то изменилось: нужно перерисовать окна.
    dirty: bool,
    /// Когда ещё раз отдать системе рабочий набор (драйвер возвращает страницы сам).
    trim_again_at: Option<Instant>,
    /// Перерисовать только мордашку (моргание, засыпание, исчезновение).
    dirty_mascot: bool,
}

impl App {
    fn new(proxy: EventLoopProxy<UserEvent>) -> Self {
        // журнал больше не ведём: подчищаем файл, оставшийся от прежних версий
        for name in ["morda.log", "morda.log.1"] {
            let _ = std::fs::remove_file(Config::dir().join(name));
        }
        let config = Config::load(&Config::path());
        // Конфиг — главный источник правды об автозапуске: приводим реестр
        // в соответствие при каждом старте, чтобы они не расходились.
        sync_autostart(config.autostart);
        Self {
            config,
            gl: None,
            mascot: None,
            bubble: None,
            settings: None,
            face: Face::Smile,
            mood: Mood::Calm,
            blinking: false,
            blink_at: Instant::now() + BLINK_EVERY,
            dirty_mascot: false,
            trim_again_at: None,
            wink: None,
            wink_until: Instant::now(),
            wink_at: Instant::now() + WINK_EVERY,
            wink_side: 0,
            dragging: None,
            news: None,
            items: Vec::new(),
            current: 0,
            bubble_until: None,
            prefetch: None,
            next_check: Instant::now() + FIRST_CHECK_DELAY,
            sleep_at: None,
            idle_since: None,
            show_latest: false,
            mascot_click: None,
            slept_since: None,
            fade: 1.0,
            fading: false,
            hidden: false,
            now: Instant::now(),
            form: None,
            dirty: true,
            proxy,
            tray: None,
            ticker: None,
        }
    }

    fn mascot_size(&self) -> (u32, u32) {
        // лицо постоянное, рамка добавляет отступ вокруг него
        let side = 2.0 * ui::FACE_RADIUS * self.config.mascot_scale;
        let w = side + PAD * 2.0;
        let h = side + PAD * 2.0;
        (w.round() as u32, h.round() as u32)
    }

    fn look(&self) -> ui::Look {
        ui::Look {
            scale: self.config.mascot_scale,
            face: self.face,
            mood: self.mood,
            blinking: self.blinking,
            wink: self.wink,
            fade: self.fade,
            glass: self.config.glass,
            tusks: self.config.tusks,
            card_alpha: 170,
        }
    }

    fn start_fetch(&mut self) {
        if self.prefetch.is_some() {
            return;
        }
        let (sender, receiver) = channel();
        std::thread::spawn(move || {
            let result = feed::fetch(feed::FEED_URL).and_then(|xml| feed::parse_rss(&xml));
            let _ = sender.send(result);
        });
        self.prefetch = Some(receiver);
    }

    fn poll_fetch(&mut self) {
        let Some(receiver) = &self.prefetch else {
            return;
        };
        match receiver.try_recv() {
            Ok(result) => {
                self.prefetch = None;
                self.handle_feed(result);
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
            Err(std::sync::mpsc::TryRecvError::Disconnected) => self.prefetch = None,
        }
    }

    fn handle_feed(&mut self, result: Result<Vec<feed::Item>, feed::FeedError>) {
        self.next_check =
            Instant::now() + Duration::from_secs(self.config.interval_minutes as u64 * 60);
        let Ok(items) = result else {
            return;
        };
        let mut sorted = items.clone();
        sorted.sort_by(|a, b| b.published.cmp(&a.published));
        self.items = sorted;
        let forced = self.show_latest;
        self.show_latest = false;
        let newest = if forced {
            items.iter().max_by_key(|item| item.published)
        } else {
            items
                .iter()
                .filter(|item| schedule::is_new(item, self.config.last_shown.as_ref()))
                .max_by_key(|item| item.published)
        };
        let Some(item) = newest.cloned() else {
            return;
        };
        if self.bubble_until.is_some() && !forced {
            return;
        }

        self.config.last_shown = Some(config::LastShown {
            guid: item.guid.clone(),
            published: item.published,
        });
        let _ = self.config.save(&Config::path());
        self.show_news(item);
    }

    fn show_news(&mut self, item: feed::Item) {
        self.dirty = true;
        self.face = Face::Happy;
        self.mood = Mood::Happy;
        self.sleep_at = None;
        self.slept_since = None;
        self.idle_since = None;
        self.fade = 1.0;
        self.fading = false;
        self.hidden = false;
        if let Some(unit) = &self.mascot {
            unit.window.set_visible(true);
        }
        self.news = Some(item);
        self.bubble_until = self.bubble_lifetime().map(|life| self.now + life);
        self.sync_tray();
    }

    fn dismiss_bubble(&mut self) {
        self.dirty = true;
        self.bubble = None;
        self.news = None;
        self.bubble_until = None;
        self.face = Face::Smile;
        self.sleep_at = Some(Instant::now() + SLEEP_AFTER);
        self.slept_since = None;
        self.idle_since = Some(Instant::now());
        // окно новостей уничтожено — отдаём системе его память
        trim_memory();
    }

    /// Создаёт окно новостей, когда появилась новость.
    fn ensure_bubble(&mut self, event_loop: &ActiveEventLoop) {
        if self.bubble.is_some() {
            return;
        }
        let Some(item) = self.news.clone() else {
            return;
        };
        let Some(gl) = self.gl.as_ref().map(|shared| shared.gl.clone()) else {
            return;
        };
        let look = ui::Look {
            scale: self.config.bubble_scale,
            ..self.look()
        };
        let (width, height) = ui::bubble_window_size(&item, look);
        if let Some(saved) = self.config.bubble_position.clone() {
            let position = clamp_to_screen(saved.x, saved.y, width, height, PAD as i32);
            let window = match make_window(
                event_loop,
                "Мордашка — новость",
                width,
                height,
                Some(position),
            ) {
                Ok(window) => window,
                Err(_) => return,
            };
            self.spawn_bubble(window, &gl, width, height);
            return;
        }
        let position = self.mascot.as_ref().and_then(|unit| {
            let mascot = unit.window.outer_position().ok()?;
            let size = unit.window.outer_size();
            let mascot_w = (size.width as f32 - PAD * 2.0) as i32;
            let mascot_h = (size.height as f32 - PAD * 2.0) as i32;
            let mut x = mascot.x + mascot_w - width as i32;
            let mut y = mascot.y - height as i32 - BUBBLE_GAP as i32;
            if y < 0 {
                y = mascot.y + mascot_h + BUBBLE_GAP as i32;
            }
            if x < 0 {
                x = 0;
            }
            Some((x, y))
        });
        let window = match make_window(event_loop, "Мордашка — новость", width, height, position)
        {
            Ok(window) => window,
            Err(_) => return,
        };
        self.spawn_bubble(window, &gl, width, height);
    }

    /// Показывает созданное окно новостей.
    fn spawn_bubble(
        &mut self,
        window: winit::window::Window,
        gl: &std::sync::Arc<glow::Context>,
        width: u32,
        height: u32,
    ) {
        if let Ok(unit) = create_unit(window, gl, Kind::Bubble, width, height) {
            unit.window.set_visible(true);
            self.bubble = Some(unit);
            if let Some(unit) = &mut self.bubble {
                unit.request_frame();
            }
        }
    }

    /// Сколько держать окно новостей открытым (0 — не скрывать).
    fn bubble_lifetime(&self) -> Option<Duration> {
        match self.config.bubble_seconds {
            0 => None,
            seconds => Some(Duration::from_secs(seconds as u64)),
        }
    }

    /// Двойной клик по мордашке открывает окно новостей со свежей новостью,
    /// а если окно новостей уже открыто — закрывает его. Одиночный клик ничего не делает.
    fn mascot_clicked(&mut self) {
        match self.mascot_click.take() {
            Some(previous) if self.now.duration_since(previous) < DOUBLE_CLICK => {
                if self.bubble.is_some() {
                    self.dismiss_bubble();
                } else {
                    self.news = None;
                    self.bubble_until = None;
                    self.show_latest = true;
                    self.next_check = Instant::now();
                }
            }
            _ => self.mascot_click = Some(self.now),
        }
    }

    /// Переключает новость в окне новостей: +1 — старее, -1 — свежее.
    fn step_news(&mut self, delta: isize) {
        if self.items.len() < 2 {
            return;
        }
        let len = self.items.len() as isize;
        self.current = (self.current as isize + delta).rem_euclid(len) as usize;
        self.news = Some(self.items[self.current].clone());
        // окно новостей пересоздастся с высотой под новый текст, а время показа продлим
        self.bubble = None;
        self.bubble_until = self.bubble_lifetime().map(|life| Instant::now() + life);
        self.dirty = true;
    }

    fn open_current(&mut self) {
        let Some(item) = &self.news else { return };
        let url = item.link.clone();
        if browser::open(&url) {
            self.dismiss_bubble();
        }
    }

    fn redraw(&mut self, kind: Kind) {
        let Some(gl) = self.gl.as_ref().map(|shared| shared.gl.clone()) else {
            return;
        };
        let look = match kind {
            Kind::Bubble => ui::Look {
                scale: self.config.bubble_scale,
                ..self.look()
            },
            _ => self.look(),
        };
        let news = self.news.clone();
        let fallback_interval = self.config.interval_minutes;
        let mut form = self.form.clone();
        let mut action = None;

        if kind == Kind::Settings {
            let theme_glass = form
                .as_ref()
                .map(|form| form.glass)
                .unwrap_or(self.config.glass);
            if let Some(unit) = &self.settings {
                ui::settings_style(&unit.ctx, theme_glass);
            }
        }
        let Some(unit) = self.unit_mut(kind) else {
            return;
        };
        // полотно обязано совпадать с окном: ОС может поменять размер сама
        // (масштаб экрана, ограничения), и тогда картинка рисуется не туда
        let inner = unit.window.inner_size();
        if inner.width > 0 && inner.height > 0 && unit.size != (inner.width, inner.height) {
            unit.apply_size(&gl, inner.width, inner.height);
        }
        let size = Vec2::new(unit.size.0 as f32, unit.size.1 as f32);
        let mut raw = unit.state.take_egui_input(&unit.window);
        // рисуем в координатах окна: 1 точка = 1 физический пиксель, а
        // сглаживание даёт суперсэмплинг в renderer.
        // native_pixels_per_point обязан быть 1.0: иначе egui домножает
        // pixels_per_point на масштаб монитора (125 % → контент крупнее полотна)
        let viewport = raw.viewport_id;
        if let Some(info) = raw.viewports.get_mut(&viewport) {
            info.native_pixels_per_point = Some(1.0);
        }
        raw.screen_rect = Some(Rect::from_min_size(Pos2::ZERO, size));

        let output = unit.ctx.run(raw, |ctx| match kind {
            Kind::Mascot => ui::draw_mascot(ctx, look, size),
            Kind::Bubble => ui::draw_bubble(ctx, news.as_ref(), look, size, None),
            Kind::Settings => {
                if let Some(form) = &mut form {
                    action = ui::draw_settings(ctx, form, fallback_interval);
                }
            }
        });
        unit.state
            .handle_platform_output(&unit.window, output.platform_output.clone());
        let pixels = renderer::render_frame(&gl, unit, &output);

        unit.drawn += 1;
        unit.layered.present_rgba(&pixels);

        if kind == Kind::Settings {
            self.form = form;
            if let Some(action) = action {
                self.apply_settings(action);
            }
        }
    }

    /// Применяет выбор из меню трея.
    fn apply_tray(&mut self, event_loop: &ActiveEventLoop, command: tray::Command) {
        match command {
            tray::Command::OpenSettings => self.open_settings(event_loop),
            tray::Command::Collapse => self.collapse_mascot(),
            tray::Command::Expand => self.show_mascot(),
            tray::Command::Quit => {
                let _ = self.config.save(&Config::path());
                std::process::exit(0);
            }
        }
        let _ = self.config.save(&Config::path());
        self.sync_tray();
    }

    /// Прячет мордашку в трей.
    fn collapse_mascot(&mut self) {
        self.hidden = true;
        self.fading = false;
        if let Some(unit) = &self.mascot {
            unit.window.set_visible(false);
        }
        self.sync_tray();
        trim_memory();
        self.trim_again_at = Some(Instant::now() + Duration::from_secs(30));
    }

    /// Показывает мордашку, если она спряталась.
    fn show_mascot(&mut self) {
        self.hidden = false;
        self.idle_since = None;
        self.fading = false;
        self.fade = 1.0;
        self.face = Face::Smile;
        self.slept_since = None;
        self.blinking = false;
        self.wink = None;
        self.blink_at = Instant::now() + BLINK_EVERY;
        self.wink_at = Instant::now() + WINK_EVERY;
        if let Some(unit) = &self.mascot {
            unit.window.set_visible(true);
        }
        self.dirty = true;
        self.sync_tray();
    }

    fn tray_state(&self) -> tray::State {
        tray::State {
            collapsed: self.hidden,
        }
    }

    fn sync_tray(&self) {
        if let Some(tray) = &self.tray {
            tray.update(self.tray_state());
        }
    }
    fn open_settings(&mut self, event_loop: &ActiveEventLoop) {
        if let Some(unit) = &mut self.settings {
            unit.window.set_visible(true);
            unit.request_frame();
            return;
        }
        let Some(gl) = self.gl.as_ref().map(|shared| shared.gl.clone()) else {
            return;
        };
        let form = ui::SettingsForm {
            interval: self.config.interval_minutes.to_string(),
            size_percent: ui::percent(self.config.mascot_scale) as f32,
            bubble_percent: ui::percent(self.config.bubble_scale) as f32,
            hide_seconds: self.config.hide_after_seconds.to_string(),
            bubble_seconds: self.config.bubble_seconds.to_string(),
            glass: self.config.glass,
            tusks: self.config.tusks,
            autostart: self.config.autostart,
        };
        // сохранённое место важнее, иначе — рядом с мордашкой
        let saved = self
            .config
            .settings_position
            .as_ref()
            .map(|saved| clamp_to_screen(saved.x, saved.y, SETTINGS_W, SETTINGS_H, PAD as i32));
        let position = saved.or_else(|| {
            self.mascot.as_ref().and_then(|unit| {
                let mascot = unit.window.outer_position().ok()?;
                let mascot_w = (unit.window.outer_size().width as f32 - PAD * 2.0) as i32;
                let mut x = mascot.x - SETTINGS_W as i32 - BUBBLE_GAP as i32;
                if x < 0 {
                    x = mascot.x + mascot_w + BUBBLE_GAP as i32;
                }
                let y = (mascot.y + (unit.window.outer_size().height as f32 - PAD * 2.0) as i32
                    - SETTINGS_H as i32)
                    .max(0);
                Some((x, y))
            })
        });
        let window = match make_window(
            event_loop,
            "Настройки мордашки",
            SETTINGS_W,
            SETTINGS_H,
            position,
        ) {
            Ok(window) => window,
            Err(_) => return,
        };
        if let Ok(unit) = create_unit(window, &gl, Kind::Settings, SETTINGS_W, SETTINGS_H) {
            self.settings = Some(unit);
            self.form = Some(form);
            // Два прохода: первый кадр у egui «разметочный», на нём ширины ещё
            // не устоялись и правый/нижний край уезжает. Показываем уже второй.
            self.redraw(Kind::Settings);
            self.redraw(Kind::Settings);
            if let Some(unit) = &self.settings {
                unit.window.set_visible(true);
                unit.window.focus_window();
            }
        }
    }

    fn close_settings(&mut self) {
        if let Some(unit) = self.settings.take() {
            unit.window.set_visible(false);
        }
        self.form = None;
        // окно закрыто — возвращаем системе занятую под него память
        trim_memory();
    }

    fn apply_settings(&mut self, action: ui::SettingsAction) {
        match action {
            ui::SettingsAction::PreviewSize(percent) => {
                self.config.mascot_scale =
                    (percent / 100.0).clamp(config::SCALE_MIN, config::SCALE_MAX);
                self.resize_mascot();
                self.dirty = true;
            }
            ui::SettingsAction::PreviewBubbleSize(percent) => {
                self.config.bubble_scale =
                    (percent / 100.0).clamp(config::SCALE_MIN, config::SCALE_MAX);
                // окно новостей пересоздастся с новым размером на следующем тике
                self.bubble = None;
                self.dirty = true;
            }
            ui::SettingsAction::Save(values) => {
                self.config.interval_minutes = values.interval.clamp(1, 1440);
                self.config.mascot_scale = values.mascot_scale;
                self.config.bubble_scale = values.bubble_scale;
                self.config.hide_after_seconds = values.hide_after_seconds.min(86_400);
                self.config.bubble_seconds = values.bubble_seconds.min(600);
                self.config.glass = values.glass;
                self.config.tusks = values.tusks;
                self.config.autostart = values.autostart;
                sync_autostart(values.autostart);
                let _ = self.config.save(&Config::path());
                self.resize_mascot();
                self.next_check = Instant::now();
                self.dirty = true;
                // «0 — никогда» должно и возвращать уже спрятавшуюся мордашку
                if self.config.hide_after_seconds == 0 && self.hidden {
                    self.show_mascot();
                }
            }
            ui::SettingsAction::PreviewTusks(tusks) => {
                self.config.tusks = tusks;
                self.dirty = true;
            }
            ui::SettingsAction::PreviewTheme(glass) => {
                self.config.glass = glass;
                self.dirty = true;
            }
            ui::SettingsAction::Close => self.close_settings(),
        }
    }
    fn resize_mascot(&mut self) {
        let (width, height) = self.mascot_size();
        let Some(gl) = self.gl.as_ref().map(|shared| shared.gl.clone()) else {
            return;
        };
        if let Some(unit) = &mut self.mascot {
            let _ = unit
                .window
                .request_inner_size(winit::dpi::PhysicalSize::new(width, height));
            unit.apply_size(&gl, width, height);
        }
    }

    /// Во сколько раз egui_winit делит координаты курсора (zoom × масштаб экрана).
    fn pointer_scale(&self, kind: Kind) -> f64 {
        let window = match kind {
            Kind::Mascot => self.mascot.as_ref().map(|unit| &unit.window),
            Kind::Bubble => self.bubble.as_ref().map(|unit| &unit.window),
            Kind::Settings => self.settings.as_ref().map(|unit| &unit.window),
        };
        let dpi = window.map(|window| window.scale_factor()).unwrap_or(1.0);
        renderer::supersample(kind) as f64 * dpi
    }

    fn kind_of(&self, id: WindowId) -> Kind {
        if self.mascot.as_ref().is_some_and(|u| u.window.id() == id) {
            Kind::Mascot
        } else if self.bubble.as_ref().is_some_and(|u| u.window.id() == id) {
            Kind::Bubble
        } else {
            Kind::Settings
        }
    }

    fn unit_mut(&mut self, kind: Kind) -> Option<&mut Unit> {
        match kind {
            Kind::Mascot => self.mascot.as_mut(),
            Kind::Bubble => self.bubble.as_mut(),
            Kind::Settings => self.settings.as_mut(),
        }
    }

    /// Мордашку тянем за любое место, настройки — за шапку.
    fn begin_drag(&mut self, kind: Kind) {
        let (cursor_x, cursor_y) = cursor_global();
        let Some(unit) = self.unit_mut(kind) else {
            return;
        };
        let origin = unit.window.outer_position().unwrap_or_default();
        if kind == Kind::Settings && (cursor_y - origin.y) as f32 > HEADER_HEIGHT {
            return;
        }
        self.dragging = Some(Drag {
            kind,
            start_global: (cursor_x as f64, cursor_y as f64),
            origin: (origin.x, origin.y),
            moved: false,
        });
    }

    fn drag_move(&mut self) {
        let Some(drag) = self.dragging.as_ref() else {
            return;
        };
        let (kind, start, origin) = (drag.kind, drag.start_global, drag.origin);
        let cursor = cursor_global();
        let dx = cursor.0 as f64 - start.0;
        let dy = cursor.1 as f64 - start.1;
        let Some(unit) = self.unit_mut(kind) else {
            return;
        };
        if dx.abs() <= 3.0 && dy.abs() <= 3.0 {
            return;
        }
        unit.window
            .set_outer_position(winit::dpi::PhysicalPosition::new(
                origin.0 + dx as i32,
                origin.1 + dy as i32,
            ));
        if let Some(drag) = self.dragging.as_mut() {
            drag.moved = true;
        }
    }

    fn end_drag(&mut self, kind: Kind) {
        let Some(drag) = self.dragging.take() else {
            return;
        };
        if !drag.moved {
            if kind == Kind::Mascot {
                self.mascot_clicked();
            }
            return;
        }
        if kind == Kind::Settings {
            if let Some(unit) = &self.settings {
                if let Ok(position) = unit.window.outer_position() {
                    let (x, y) =
                        clamp_to_screen(position.x, position.y, SETTINGS_W, SETTINGS_H, PAD as i32);
                    unit.window
                        .set_outer_position(winit::dpi::PhysicalPosition::new(x, y));
                    self.config.settings_position = Some(config::Position { x, y });
                    let _ = self.config.save(&Config::path());
                }
            }
            return;
        }
        if kind != Kind::Mascot {
            return;
        }
        if let Some(unit) = &self.mascot {
            if let Ok(position) = unit.window.outer_position() {
                self.config.position = Some(config::Position {
                    x: position.x,
                    y: position.y,
                });
                // мордашка переехала — окно новостей снова встаёт рядом с ней
                self.config.bubble_position = None;
                let _ = self.config.save(&Config::path());
            }
        }
    }

    /// Всё, что зависит от времени: лента, моргание, сон, исчезновение.
    fn tick(&mut self, event_loop: &ActiveEventLoop) {
        self.now = Instant::now();
        self.poll_fetch();
        self.ensure_bubble(event_loop);
        if self.now >= self.next_check && self.prefetch.is_none() {
            self.start_fetch();
        }

        if !self.hidden && self.now >= self.blink_at {
            self.blinking = !self.blinking;
            self.blink_at = self.now
                + if self.blinking {
                    BLINK_TIME
                } else {
                    BLINK_EVERY
                };
            self.dirty_mascot = true;
        }

        // в покое время от времени подмигиваем то одним, то другим глазом
        if !self.hidden && self.face == Face::Smile && !self.blinking {
            if self.wink.is_some() {
                if self.now >= self.wink_until {
                    self.wink = None;
                    self.wink_at = self.now + WINK_EVERY;
                    self.dirty_mascot = true;
                }
            } else if self.now >= self.wink_at {
                self.wink = Some(self.wink_side);
                self.wink_side ^= 1;
                self.wink_until = self.now + WINK_TIME;
                self.dirty_mascot = true;
            }
        } else if self.wink.is_some() {
            self.wink = None;
            self.wink_at = self.now + WINK_EVERY;
            self.dirty_mascot = true;
        }

        if let Some(until) = self.bubble_until {
            if self.now >= until {
                self.dismiss_bubble();
            }
        }

        if let Some(at) = self.sleep_at {
            if self.now >= at {
                self.sleep_at = None;
                self.face = Face::Sleeping;
                self.slept_since = Some(self.now);
                self.dirty_mascot = true;
            }
        }

        if let Some(since) = self.idle_since {
            let hide_after = Duration::from_secs(self.config.hide_after_seconds as u64);
            if !self.fading
                && !self.hidden
                && self.config.hide_after_seconds > 0
                && self.now >= since + hide_after
            {
                self.fading = true;
            }
        }

        if self.fading {
            self.fade = (self.fade - 0.02).max(0.0);
            self.dirty_mascot = true;
            if self.fade <= 0.0 {
                self.fading = false;
                self.hidden = true;
                self.slept_since = None;
                if let Some(unit) = &self.mascot {
                    unit.window.set_visible(false);
                }
                // мордашка исчезла сама — состояние трея должно совпасть
                self.sync_tray();
                trim_memory();
                self.trim_again_at = Some(Instant::now() + Duration::from_secs(30));
            }
        }

        // пока окно ни разу не отрисовалось, просим кадр снова:
        // иначе оно останется пустым и клики будут проходить мимо
        for unit in [&mut self.mascot, &mut self.bubble, &mut self.settings]
            .into_iter()
            .flatten()
        {
            if unit.drawn == 0 {
                unit.request_frame();
            }
        }

        // драйвер подтягивает страницы обратно сам — пока спрятаны, обрезаем ещё раз
        if let Some(at) = self.trim_again_at {
            if self.now >= at {
                self.trim_again_at = None;
                trim_memory();
            }
        }

        // говорим будильнику, когда проснуться в следующий раз
        let deadline = self.next_deadline();

        if let Some(ticker) = &self.ticker {
            ticker.set_deadline(deadline);
        }

        // кадры только мордашке — остальные окна не трогаем
        if self.dirty_mascot {
            self.dirty_mascot = false;
            if let Some(unit) = &mut self.mascot {
                unit.request_frame();
            }
        }

        // раздаём кадры всем окнам, у которых что-то изменилось
        if self.dirty {
            self.dirty = false;
            for unit in [&mut self.mascot, &mut self.bubble, &mut self.settings]
                .into_iter()
                .flatten()
            {
                unit.request_frame();
            }
        }
    }
}

// ─── системные мелочи ────────────────────────────────────────────────────

/// Позиция курсора на экране: не зависит от того, какое окно прислало событие.
fn cursor_global() -> (i32, i32) {
    use windows::Win32::Foundation::POINT;
    use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;
    let mut point = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut point);
    }
    (point.x, point.y)
}

fn make_window(
    event_loop: &ActiveEventLoop,
    title: &str,
    width: u32,
    height: u32,
    position: Option<(i32, i32)>,
) -> Result<Window, String> {
    let attrs = Window::default_attributes()
        .with_title(title.to_string())
        .with_inner_size(winit::dpi::PhysicalSize::new(width, height))
        .with_decorations(false)
        .with_transparent(true)
        .with_resizable(false)
        .with_visible(false)
        .with_window_level(winit::window::WindowLevel::AlwaysOnTop);
    let window = event_loop.create_window(attrs).map_err(|e| e.to_string())?;
    match position {
        Some((x, y)) => window.set_outer_position(winit::dpi::PhysicalPosition::new(x, y)),
        None => {
            // по умолчанию — правый нижний угол экрана
            if let Some(monitor) = window.current_monitor() {
                let screen = monitor.size();
                let scale = monitor.scale_factor();
                window.set_outer_position(winit::dpi::LogicalPosition::new(
                    screen.width as f64 / scale - width as f64 - 24.0,
                    screen.height as f64 / scale - height as f64 - 64.0,
                ));
            }
        }
    }
    Ok(window)
}

/// Синхронно выставляет окну нужный размер: winit делает это отложенно.
fn force_window_size(window: &Window, width: u32, height: u32) {
    use windows::Win32::UI::WindowsAndMessaging::{
        SetWindowPos, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOOWNERZORDER, SWP_NOZORDER,
    };
    use winit::raw_window_handle::HasWindowHandle;
    let Ok(handle) = window.window_handle() else {
        return;
    };
    let winit::raw_window_handle::RawWindowHandle::Win32(handle) = handle.as_raw() else {
        return;
    };
    let hwnd = windows::Win32::Foundation::HWND(handle.hwnd.get() as *mut _);
    unsafe {
        let _ = SetWindowPos(
            hwnd,
            None,
            0,
            0,
            width as i32,
            height as i32,
            SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
        );
    }
}

fn create_unit(
    window: Window,
    gl: &std::sync::Arc<glow::Context>,
    kind: Kind,
    width: u32,
    height: u32,
) -> Result<Unit, String> {
    // winit применяет `with_inner_size` отложенно: до этого окно живёт размером
    // по умолчанию (1440×753), и чтение inner_size() сделало бы полотно огромным.
    // Поэтому сначала синхронно ставим окну нужный размер.
    force_window_size(&window, width, height);
    let real = window.inner_size();
    let width = if real.width > 0 { real.width } else { width };
    let height = if real.height > 0 { real.height } else { height };
    let layered = Layered::new(&window, width as i32, height as i32, kind == Kind::Settings);
    let ctx = egui::Context::default();
    // Состояние ввода создаём до включения суперсэмплинга: иначе egui_winit
    // делит координаты курсора на коэффициент увеличения и попадания съезжают.
    let state = egui_winit::State::new(
        ctx.clone(),
        egui::ViewportId::ROOT,
        &window,
        Some(1.0),
        None,
        None,
    );
    // суперсэмплинг: кадр рисуется в увеличенную текстуру и уменьшается
    let ss = renderer::supersample(kind);
    ctx.set_pixels_per_point(ss as f32);
    let painter = egui_glow::Painter::new(gl.clone(), "", None, false)
        .map_err(|error| format!("{error:?}"))?;
    let (framebuffer, texture) = unsafe { renderer::create_target(gl, width, height, ss) };
    Ok(Unit {
        window,
        layered,
        ctx,
        state,
        painter,
        framebuffer,
        texture,
        gl: gl.clone(),
        ss,
        pixels: Vec::new(),
        size: (width, height),
        needs_frame: true,
        drawn: 0,
    })
}

impl ApplicationHandler<UserEvent> for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.mascot.is_some() {
            return;
        }
        let (width, height) = self.mascot_size();
        let position = self.config.position.as_ref().map(|p| (p.x, p.y));
        let Ok(window) = make_window(event_loop, "Мордашка", width, height, position)
        else {
            event_loop.exit();
            return;
        };
        let Some(shared) = renderer::Shared::new(event_loop) else {
            event_loop.exit();
            return;
        };
        match create_unit(window, &shared.gl, Kind::Mascot, width, height) {
            Ok(unit) => {
                unit.window.set_visible(true);
                self.mascot = Some(unit);
            }
            Err(_) => {
                event_loop.exit();
                return;
            }
        }
        self.gl = Some(shared);
        // отсчёт «нет новостей» идёт с запуска, даже если новостей не будет вовсе
        self.idle_since = Some(Instant::now());
        let wake_proxy = self.proxy.clone();
        self.ticker = Some(ticker::Ticker::start(move || {
            wake_proxy.send_event(UserEvent::Wake).is_ok()
        }));
        let state = self.tray_state();
        self.tray = Some(tray::Tray::start(self.proxy.clone(), state));
        event_loop.set_control_flow(ControlFlow::Wait);
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: UserEvent) {
        match event {
            UserEvent::Tray(command) => self.apply_tray(event_loop, command),
            UserEvent::Wake => self.tick(event_loop),
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        let kind = self.kind_of(id);

        // egui_winit делит координаты курсора на коэффициент увеличения:
        // умножаем их заранее, чтобы попадания совпадали с картинкой
        let event = scale_pointer_event(event, self.pointer_scale(kind));
        // RedrawRequested не отдаём в egui: иначе он просит ещё кадр,
        // и получается бесконечная перерисовка
        if !matches!(event, WindowEvent::RedrawRequested) {
            if let Some(unit) = self.unit_mut(kind) {
                let response = unit.state.on_window_event(&unit.window, &event);
                if response.repaint {
                    unit.request_frame();
                }
            }
        }

        match event {
            WindowEvent::CloseRequested => {
                if kind == Kind::Mascot {
                    event_loop.exit();
                } else if kind == Kind::Settings {
                    self.close_settings();
                } else if let Some(unit) = self.unit_mut(kind) {
                    unit.window.set_visible(false);
                }
            }
            WindowEvent::RedrawRequested => {
                let needs_frame = self
                    .unit_mut(kind)
                    .map(|unit| {
                        unit.layered.validate();
                        std::mem::replace(&mut unit.needs_frame, false)
                    })
                    .unwrap_or(false);
                if needs_frame {
                    self.redraw(kind);
                }
            }
            WindowEvent::Resized(size) if kind == Kind::Mascot => {
                let gl = self.gl.as_ref().map(|shared| shared.gl.clone());
                if let (Some(gl), Some(unit)) = (gl, self.mascot.as_mut()) {
                    unit.apply_size(&gl, size.width.max(1), size.height.max(1));
                }
            }
            WindowEvent::CursorMoved { .. } => self.drag_move(),
            WindowEvent::MouseInput { state, button, .. } => match (kind, button, state) {
                (Kind::Mascot, MouseButton::Left, ElementState::Pressed) => self.begin_drag(kind),
                (Kind::Mascot, MouseButton::Left, ElementState::Released) => self.end_drag(kind),
                (Kind::Settings, MouseButton::Left, ElementState::Pressed) => self.begin_drag(kind),
                (Kind::Settings, MouseButton::Left, ElementState::Released) => self.end_drag(kind),
                (Kind::Mascot, MouseButton::Right, ElementState::Released) => {
                    // меню как у значка в трее, но без «Развернуть»: мордашка и так на экране
                    if let Some(tray) = &self.tray {
                        tray.show_mascot_menu();
                    }
                }
                (Kind::Bubble, MouseButton::Left, ElementState::Pressed) => {
                    self.begin_bubble_drag()
                }
                (Kind::Bubble, MouseButton::Left, ElementState::Released) => {
                    if self.dragging.take().is_some_and(|drag| drag.moved) {
                        self.save_bubble_position();
                        return;
                    }
                    match self.bubble_click_target() {
                        BubbleClick::Close => {
                            self.dismiss_bubble();
                        }
                        BubbleClick::Prev => self.step_news(1),
                        BubbleClick::Next => self.step_news(-1),
                        BubbleClick::Footer => {}
                        BubbleClick::Body => self.open_current(),
                    }
                }
                (Kind::Bubble, MouseButton::Right, ElementState::Released) => self.dismiss_bubble(),
                _ => {}
            },
            _ => {}
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        // после любого события доводим таймеры и засыпаем до ближайшего срока
        self.tick(event_loop);
        event_loop.set_control_flow(ControlFlow::Wait);
    }
}

impl App {
    /// Ближайший момент, когда что-то должно произойти само.
    fn next_deadline(&self) -> Instant {
        let now = self.now;
        let mut next = now + Duration::from_secs(3600);
        let mut soon = |at: Instant| {
            if at < next {
                next = at;
            }
        };
        soon(self.blink_at);
        if !self.hidden && self.face == Face::Smile && !self.blinking {
            if self.wink.is_some() {
                soon(self.wink_until);
            } else {
                soon(self.wink_at);
            }
        }
        // пока лента грузится, срок проверки ещё «в прошлом» — его не берём
        if self.prefetch.is_none() {
            soon(self.next_check);
        }
        if let Some(until) = self.bubble_until {
            soon(until);
        }
        if !self.hidden {
            if let Some(at) = self.sleep_at {
                soon(at);
            }
        }
        // таймер скрытия нужен только пока мордашка на экране
        if !self.hidden && !self.fading {
            if let (Some(since), true) = (self.idle_since, self.config.hide_after_seconds > 0) {
                soon(since + Duration::from_secs(self.config.hide_after_seconds as u64));
            }
        }
        // идёт исчезновение — кадры нужны часто
        if self.fading {
            soon(now + Duration::from_millis(40));
        }
        // ждём ответ ленты — проверяем нечасто
        if self.prefetch.is_some() {
            soon(now + Duration::from_millis(120));
        }
        // просроченный срок не должен превращаться в холостой цикл
        next.max(now + Duration::from_millis(30))
    }

    /// Тянем окно новостей за верхнюю часть.
    fn begin_bubble_drag(&mut self) {
        let (Some(unit), (cursor_x, cursor_y)) = (&self.bubble, cursor_global()) else {
            return;
        };
        let Ok(position) = unit.window.outer_position() else {
            return;
        };
        let local = Pos2::new(
            (cursor_x - position.x) as f32,
            (cursor_y - position.y) as f32,
        );
        let size = Vec2::new(unit.size.0 as f32, unit.size.1 as f32);
        let scale = self.config.bubble_scale;
        let header = ui::bubble_header_rect(size, scale);
        if header.contains(local) && !ui::bubble_close_rect(size, scale).contains(local) {
            self.begin_drag(Kind::Bubble);
        }
    }

    /// Запоминает, куда пользователь поставил окно новостей.
    fn save_bubble_position(&mut self) {
        let clamped = self.bubble.as_ref().and_then(|unit| {
            let position = unit.window.outer_position().ok()?;
            let (x, y) =
                clamp_to_screen(position.x, position.y, unit.size.0, unit.size.1, PAD as i32);
            unit.window
                .set_outer_position(winit::dpi::PhysicalPosition::new(x, y));
            Some((x, y))
        });
        if let Some((x, y)) = clamped {
            self.config.bubble_position = Some(config::Position { x, y });
            let _ = self.config.save(&Config::path());
        }
    }

    /// Куда попал клик по окну новостей: крестик, стрелки или тело карточки.
    fn bubble_click_target(&self) -> BubbleClick {
        let (Some(unit), (cursor_x, cursor_y)) = (&self.bubble, cursor_global()) else {
            return BubbleClick::Body;
        };
        let Ok(position) = unit.window.outer_position() else {
            return BubbleClick::Body;
        };
        let local = Pos2::new(
            (cursor_x - position.x) as f32,
            (cursor_y - position.y) as f32,
        );
        let size = Vec2::new(unit.size.0 as f32, unit.size.1 as f32);
        let scale = self.config.bubble_scale;
        if ui::bubble_close_rect(size, scale).contains(local) {
            return BubbleClick::Close;
        }
        let (prev, next) = ui::bubble_arrow_rects(size, scale);
        if prev.contains(local) {
            return BubbleClick::Prev;
        }
        if next.contains(local) {
            return BubbleClick::Next;
        }
        // полоса со стрелками не открывает новость — только сами стрелки
        if ui::bubble_footer_hit_rect(size, scale).contains(local) {
            return BubbleClick::Footer;
        }
        BubbleClick::Body
    }
}

/// Приводит автозапуск в реестре к тому, что записано в конфиге.
/// В тестовом режиме (`MORDA_WOW_DATA_DIR`) реестр не трогаем — иначе прогоны
/// с временным конфигом снимали бы настоящий автозапуск пользователя.
fn sync_autostart(enabled: bool) {
    if std::env::var_os("MORDA_WOW_DATA_DIR").is_some() {
        return;
    }
    // Убираем запись прежнего имени: она ведёт на старый morda.exe.
    if autostart::read_value(LEGACY_AUTOSTART_VALUE).is_some() {
        let _ = autostart::write_value(LEGACY_AUTOSTART_VALUE, None);
    }
    if let Ok(exe) = std::env::current_exe() {
        let _ = autostart::set_enabled(enabled, &exe);
    }
}

/// Как называлось значение автозапуска до переименования в morda-wow.
const LEGACY_AUTOSTART_VALUE: &str = "MordaAssistant";

/// Отдаёт системе рабочий набор: пока мордашка спрятана, память не держим.
fn trim_memory() {
    #[cfg(windows)]
    unsafe {
        use windows::Win32::System::ProcessStatus::EmptyWorkingSet;
        use windows::Win32::System::Threading::GetCurrentProcess;
        let _ = EmptyWorkingSet(GetCurrentProcess());
    }
}

/// Компенсирует суперсэмплинг: egui получает координаты в пикселях окна.
fn scale_pointer_event(event: WindowEvent, factor: f64) -> WindowEvent {
    if (factor - 1.0).abs() < f64::EPSILON {
        return event;
    }
    let factor_f32 = factor as f32;
    match event {
        WindowEvent::CursorMoved {
            device_id,
            position,
        } => WindowEvent::CursorMoved {
            device_id,
            position: winit::dpi::PhysicalPosition::new(position.x * factor, position.y * factor),
        },
        WindowEvent::MouseWheel {
            device_id,
            delta,
            phase,
        } => WindowEvent::MouseWheel {
            device_id,
            delta: match delta {
                winit::event::MouseScrollDelta::LineDelta(x, y) => {
                    winit::event::MouseScrollDelta::LineDelta(x * factor_f32, y * factor_f32)
                }
                winit::event::MouseScrollDelta::PixelDelta(position) => {
                    winit::event::MouseScrollDelta::PixelDelta(winit::dpi::PhysicalPosition::new(
                        position.x * factor,
                        position.y * factor,
                    ))
                }
            },
            phase,
        },
        other => other,
    }
}

/// Прижимает окно к границам монитора. Отступ `margin` — прозрачная тень
/// вокруг карточки: она может уходить за край, а карточка встаёт впритык.
fn clamp_to_screen(x: i32, y: i32, width: u32, height: u32, margin: i32) -> (i32, i32) {
    use windows::Win32::Foundation::POINT;
    use windows::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTONEAREST,
    };
    unsafe {
        let monitor = MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !GetMonitorInfoW(monitor, &mut info).as_bool() {
            return (x.max(-margin), y.max(-margin));
        }
        let screen = info.rcMonitor;
        let min_x = screen.left - margin;
        let min_y = screen.top - margin;
        let max_x = (screen.right - width as i32 + margin).max(min_x);
        let max_y = (screen.bottom - height as i32 + margin).max(min_y);
        (x.clamp(min_x, max_x), y.clamp(min_y, max_y))
    }
}

// ─── запуск ──────────────────────────────────────────────────────────────

/// Не даёт запустить вторую копию: показывает уже работающую мордашку.
fn single_instance() -> bool {
    use windows::core::HSTRING;
    use windows::Win32::Foundation::GetLastError;
    use windows::Win32::System::Threading::CreateMutexW;
    const ERROR_ALREADY_EXISTS: u32 = 183;

    let name = HSTRING::from("MordaWow.SingleInstance");
    let Ok(_handle) = (unsafe { CreateMutexW(None, true, &name) }) else {
        return true;
    };
    if unsafe { GetLastError().0 } != ERROR_ALREADY_EXISTS {
        return true;
    }
    activate_existing();
    false
}

fn activate_existing() {
    use windows::core::w;
    use windows::Win32::UI::WindowsAndMessaging::{
        FindWindowW, SetForegroundWindow, ShowWindow, SW_SHOWNORMAL,
    };
    unsafe {
        if let Ok(window) = FindWindowW(None, w!("Мордашка")) {
            let _ = ShowWindow(window, SW_SHOWNORMAL);
            let _ = SetForegroundWindow(window);
        }
    }
}

fn main() {
    if !single_instance() {
        return;
    }
    let event_loop = EventLoop::<UserEvent>::with_user_event()
        .build()
        .expect("цикл событий");
    let proxy: EventLoopProxy<UserEvent> = event_loop.create_proxy();
    let mut app = App::new(proxy);
    event_loop.run_app(&mut app).expect("запуск");
}
