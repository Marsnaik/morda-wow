//! Отрисовка мордашки, окна новостей и окна настроек.

use crate::face::{Face, Mood};
use crate::feed;
use chrono::{DateTime, FixedOffset, Local};
use egui::{self, Color32, Pos2, Rect, Stroke, Vec2};

use crate::config::{SCALE_MAX, SCALE_MIN};
use crate::{ACCENT, BUBBLE_PAD, BUBBLE_W, HEADER_HEIGHT, PAD, SETTINGS_PAD};

#[derive(Clone, Copy)]
pub(crate) struct Look {
    pub(crate) scale: f32,
    pub(crate) face: Face,
    pub(crate) mood: Mood,
    pub(crate) blinking: bool,
    /// Подмигивание одним глазом: 0 — левый, 1 — правый.
    pub(crate) wink: Option<u8>,
    pub(crate) fade: f32,
    /// Стеклянная тема: подложка просвечивает. Выключено — сплошная чёрная.
    pub(crate) glass: bool,
    /// Небольшие орочьи клыки у рта.
    pub(crate) tusks: bool,
    /// Плотность стеклянной подложки: чем больше, тем меньше просвечивает фон.
    pub(crate) card_alpha: u8,
}

/// Умножает альфу цвета: так карточка плавно исчезает.
fn with_alpha(color: Color32, alpha: f32) -> Color32 {
    let [r, g, b, a] = color.to_array();
    Color32::from_rgba_unmultiplied(r, g, b, (a as f32 * alpha) as u8)
}

/// Стеклянная карточка: только полупрозрачная подложка и мягкая тень.
///
/// Тень рисуется кольцами *снаружи* карточки: тогда она не просвечивает
/// сквозь стекло и не даёт тёмной каймы по внутреннему краю.
fn draw_card(painter: &egui::Painter, tile: Rect, radius: f32, look: Look) {
    let alpha = look.fade;
    let scale = look.scale;
    const RINGS: f32 = 16.0;
    let shift = Vec2::new(0.0, 2.5 * scale);
    for ring in (1..=RINGS as i32).rev() {
        let step = ring as f32;
        let t = step / RINGS;
        // у самой карточки плотнее, к внешнему краю сходит на нет
        let layer = (1.0 - t) * 4.2 + 0.7;
        // тень не должна вылезать за поле окна, иначе её обрежет край
        let expand = step * scale.min(1.0);
        painter.rect_stroke(
            tile.translate(shift).expand(expand),
            radius + expand,
            Stroke::new(
                1.0 * scale,
                Color32::from_black_alpha((layer * alpha) as u8),
            ),
            egui::StrokeKind::Middle,
        );
    }
    // стекло просвечивает, чёрная тема — сплошная
    let fill = if look.glass {
        Color32::from_rgba_unmultiplied(26, 28, 34, look.card_alpha)
    } else {
        Color32::from_rgb(38, 38, 43)
    };
    painter.rect_filled(tile, radius, with_alpha(fill, alpha));
}

/// Радиус лица при масштабе 100 %.
pub(crate) const FACE_RADIUS: f32 = 38.0;

pub(crate) fn draw_mascot(ctx: &egui::Context, look: Look, size: Vec2) {
    egui::CentralPanel::default()
        .frame(egui::Frame::NONE)
        .show(ctx, |ui| {
            let center = Pos2::new(size.x * 0.5, size.y * 0.5);
            // радиус не может вылезти за окно: иначе на мониторах с нестандартным
            // масштабом морда обрезалась и выглядела квадратной
            let side = size.x.min(size.y) * 0.5 - 2.0;
            let radius = (FACE_RADIUS * look.scale).min(side).max(4.0);
            draw_face(ui.painter(), center, radius, look);
        });
}

/// Дуга: `lift` 0 — прямая, 1 — заметный изгиб вверх (закрытый радостный глаз).
/// Рисуется одной ломаной, а не кучей отрезков: у egui так аккуратные стыки.
fn arc(painter: &egui::Painter, center: Pos2, half: f32, lift: f32, width: f32, ink: Color32) {
    let mut points = Vec::with_capacity(25);
    for step in 0..=24 {
        let t = step as f32 / 24.0;
        points.push(Pos2::new(
            center.x - half + 2.0 * half * t,
            center.y - (t * std::f32::consts::PI).sin() * half * 0.55 * lift,
        ));
    }
    painter.add(egui::Shape::line(points, Stroke::new(width, ink)));
}

/// Линия с круглыми концами — мягче смотрится на мелком размере.
fn capped_line(painter: &egui::Painter, from: Pos2, to: Pos2, width: f32, ink: Color32) {
    painter.line_segment([from, to], Stroke::new(width, ink));
    let radius = width * 0.5;
    painter.circle_filled(from, radius, ink);
    painter.circle_filled(to, radius, ink);
}

/// Небольшие орочьи клыки у рта: два треугольника вверх от линии губ.
/// Один клык: основание повторяет линию губы, поэтому кажется, что он
/// растёт из-под неё. Сама губа рисуется поверх основания.
fn draw_tusk_on_lip(
    painter: &egui::Painter,
    look: Look,
    x: f32,
    height: f32,
    sign: f32,
    lip_y: &dyn Fn(f32) -> f32,
) {
    let alpha = look.fade;
    let ivory = Color32::from_rgba_unmultiplied(250, 245, 230, (245.0 * alpha) as u8);
    let width = height * 0.44;
    let left = x - width * 0.5;
    let right = x + width * 0.5;
    let mut points = Vec::with_capacity(10);
    // основание вдоль губы, чуть ниже её середины — стык незаметен
    for step in 0..=6 {
        let u = step as f32 / 6.0;
        let px = left + (right - left) * u;
        points.push(Pos2::new(px, lip_y(px) + height * 0.06));
    }
    // кончик с лёгким наклоном наружу
    points.push(Pos2::new(x + sign * width * 0.30, lip_y(x) - height));
    painter.add(egui::Shape::Path(egui::epaint::PathShape {
        points,
        closed: true,
        fill: ivory,
        stroke: egui::epaint::PathStroke::NONE,
    }));
}

fn draw_face(painter: &egui::Painter, center: Pos2, face_r: f32, look: Look) {
    let scale = look.scale;
    let alpha = look.fade;
    painter.circle_filled(
        center,
        face_r,
        with_alpha(Color32::from_rgb(150, 205, 160), alpha),
    );

    let ink = Color32::from_black_alpha((230.0 * alpha) as u8);
    let eye_r = face_r * 0.14;
    let closed = look.face == Face::Sleeping || look.blinking;
    let joyful = look.face == Face::Happy;
    for (index, sign) in [-1.0f32, 1.0].into_iter().enumerate() {
        let eye = center + Vec2::new(sign * face_r * 0.38, -face_r * 0.12);
        if joyful {
            // радостно зажмуренные глаза: дуга вверх
            arc(painter, eye, eye_r * 1.15, 0.55, 1.7 * scale, ink);
        } else if closed || look.wink == Some(index as u8) {
            capped_line(
                painter,
                eye - Vec2::new(eye_r, 0.0),
                eye + Vec2::new(eye_r, 0.0),
                1.8 * scale,
                ink,
            );
        } else {
            painter.circle_filled(eye, eye_r, ink);
        }
    }

    let mouth_y = center.y + face_r * 0.30;
    match look.face {
        Face::Happy => {
            // открытая улыбка: полумесяц, верх мягко изогнут вниз
            let half = face_r * 0.32;
            let depth = face_r * 0.36;
            let upper = depth * 0.16;
            let mouth = |top: bool| -> Vec<Pos2> {
                let mut points = Vec::with_capacity(25);
                for step in 0..=24 {
                    let t = step as f32 / 24.0;
                    points.push(Pos2::new(
                        center.x - half + 2.0 * half * t,
                        mouth_y
                            + (t * std::f32::consts::PI).sin() * if top { upper } else { depth },
                    ));
                }
                points
            };
            let mut points = mouth(true);
            points.extend(mouth(false).into_iter().rev());
            painter.add(egui::Shape::convex_polygon(
                points,
                Color32::from_black_alpha((225.0 * alpha) as u8),
                Stroke::NONE,
            ));
            if look.tusks {
                // клыки растут от нижней губы вверх, поверх чёрного рта
                let lip_y = |x: f32| {
                    let t = ((x - (center.x - half)) / (2.0 * half)).clamp(0.0, 1.0);
                    mouth_y + (t * std::f32::consts::PI).sin() * depth
                };
                for sign in [-1.0f32, 1.0] {
                    let x = center.x + sign * half * 0.62;
                    draw_tusk_on_lip(painter, look, x, face_r * 0.26, sign, &lip_y);
                }
            }
        }
        Face::Sleeping => {
            let from = Pos2::new(center.x - face_r * 0.13, mouth_y);
            let to = Pos2::new(center.x + face_r * 0.13, mouth_y);
            if look.tusks {
                let flat = |_: f32| mouth_y;
                for sign in [-1.0f32, 1.0] {
                    let x = center.x + sign * face_r * 0.12;
                    draw_tusk_on_lip(painter, look, x, face_r * 0.17, sign, &flat);
                }
            }
            capped_line(painter, from, to, 1.8 * scale, ink);
        }
        Face::Smile => {
            let depth = if look.mood == Mood::Happy {
                face_r * 0.26
            } else {
                face_r * 0.19
            };
            let width = face_r * 0.34;
            let curve = |step: usize| -> Pos2 {
                let t = step as f32 / 24.0;
                Pos2::new(
                    center.x - width + 2.0 * width * t,
                    mouth_y + (t * std::f32::consts::PI).sin() * depth,
                )
            };
            let points: Vec<Pos2> = (0..=24).map(curve).collect();
            if look.tusks {
                // клык лежит на губе основанием и уходит вверх: губа рисуется
                // поверх, поэтому кажется, что клык выходит из-за неё
                let lip_y = |x: f32| {
                    let t = ((x - (center.x - width)) / (2.0 * width)).clamp(0.0, 1.0);
                    mouth_y + (t * std::f32::consts::PI).sin() * depth
                };
                for sign in [-1.0f32, 1.0] {
                    let t = if sign < 0.0 { 0.2 } else { 0.8 };
                    let x = center.x - width + 2.0 * width * t;
                    draw_tusk_on_lip(painter, look, x, face_r * 0.26, sign, &lip_y);
                }
            }
            painter.add(egui::Shape::line(points, Stroke::new(1.9 * scale, ink)));
        }
    }

    if look.face == Face::Sleeping {
        let font = egui::FontId::proportional(13.0 * scale);
        painter.text(
            center + Vec2::new(face_r * 0.70, -face_r * 0.90),
            egui::Align2::LEFT_BOTTOM,
            "z",
            font.clone(),
            Color32::from_black_alpha(190),
        );
        painter.text(
            center + Vec2::new(face_r * 1.05, -face_r * 1.20),
            egui::Align2::LEFT_BOTTOM,
            "Z",
            font,
            Color32::from_black_alpha(150),
        );
    }
}

fn format_when(published: DateTime<FixedOffset>) -> String {
    let local = published.with_timezone(&Local);
    if local.date_naive() == Local::now().date_naive() {
        local.format("%H:%M").to_string()
    } else {
        local.format("%-d %b · %H:%M").to_string()
    }
}

/// Прямоугольник карточки внутри окна новостей.
fn bubble_card_rect(size: Vec2) -> Rect {
    Rect::from_min_size(
        Pos2::new(PAD, PAD),
        Vec2::new(size.x - PAD * 2.0, size.y - PAD * 2.0),
    )
}

pub(crate) fn bubble_close_rect(size: Vec2, scale: f32) -> Rect {
    let card = bubble_card_rect(size);
    let button = 22.0 * scale;
    Rect::from_min_size(
        Pos2::new(
            card.right() - button - 8.0 * scale,
            card.top() + 8.0 * scale,
        ),
        Vec2::splat(button),
    )
}

fn draw_close_button(painter: &egui::Painter, rect: Rect, look: Look) {
    let ink = Color32::from_white_alpha(150);
    let background = Color32::from_white_alpha(24);
    painter.circle_filled(
        rect.center(),
        rect.width() * 0.5,
        with_alpha(background, look.fade),
    );
    let arm = rect.width() * 0.22;
    let center = rect.center();
    let stroke = Stroke::new(1.6 * look.scale, with_alpha(ink, look.fade));
    painter.line_segment(
        [center + Vec2::new(-arm, -arm), center + Vec2::new(arm, arm)],
        stroke,
    );
    painter.line_segment(
        [center + Vec2::new(arm, -arm), center + Vec2::new(-arm, arm)],
        stroke,
    );
}

/// Нижняя полоса окна новостей: дата, подсказка и стрелки листания.
pub(crate) fn bubble_footer_rect(size: Vec2, scale: f32) -> Rect {
    let card = bubble_card_rect(size);
    let height = 22.0 * scale;
    Rect::from_min_size(
        egui::pos2(
            card.left() + BUBBLE_PAD * scale,
            card.bottom() - BUBBLE_PAD * scale - height - 8.0 * scale,
        ),
        egui::vec2(card.width() - 2.0 * BUBBLE_PAD * scale, height),
    )
}

/// Верхняя часть окна новостей, за которую его можно перетащить.
pub(crate) fn bubble_header_rect(size: Vec2, scale: f32) -> Rect {
    let card = bubble_card_rect(size);
    Rect::from_min_size(card.min, egui::vec2(card.width(), 30.0 * scale))
}

/// Кнопки «назад» и «вперёд» в нижней полосе (слева и справа).
/// Полоса под стрелками чуть шире самой полосы — чтобы промах не открывал новость.
pub(crate) fn bubble_footer_hit_rect(size: Vec2, scale: f32) -> Rect {
    bubble_footer_rect(size, scale).expand2(egui::vec2(6.0 * scale, 8.0 * scale))
}

pub(crate) fn bubble_arrow_rects(size: Vec2, scale: f32) -> (Rect, Rect) {
    let footer = bubble_footer_rect(size, scale);
    let side = 32.0 * scale;
    let prev = Rect::from_center_size(
        egui::pos2(footer.left() + side * 0.5, footer.center().y),
        egui::vec2(side, side),
    );
    let next = Rect::from_center_size(
        egui::pos2(footer.right() - side * 0.5, footer.center().y),
        egui::vec2(side, side),
    );
    (prev, next)
}

/// Рисует «галочку» стрелки: влево или вправо.
fn draw_chevron(painter: &egui::Painter, rect: Rect, forward: bool, ink: Color32, scale: f32) {
    let center = rect.center();
    let dx = if forward { 3.5 * scale } else { -3.5 * scale };
    let dy = 5.0 * scale;
    let stroke = Stroke::new(1.8 * scale, ink);
    painter.line_segment(
        [center + Vec2::new(-dx, -dy), center + Vec2::new(dx, 0.0)],
        stroke,
    );
    painter.line_segment(
        [center + Vec2::new(dx, 0.0), center + Vec2::new(-dx, dy)],
        stroke,
    );
}

pub(crate) fn draw_bubble(
    ctx: &egui::Context,
    news: Option<&feed::Item>,
    look: Look,
    size: Vec2,
    measured: Option<&std::cell::Cell<f32>>,
) {
    egui::CentralPanel::default()
        .frame(egui::Frame::NONE)
        .show(ctx, |ui| {
            let Some(news) = news else { return };
            let painter = ui.painter().clone();
            let card = bubble_card_rect(size);
            draw_card(&painter, card, 16.0 * look.scale, look);

            let title_color = Color32::from_rgb(242, 242, 245);
            let lead_color = Color32::from_rgb(180, 180, 188);
            let foot_color = Color32::from_rgb(130, 130, 140);

            let mut ui =
                ui.new_child(egui::UiBuilder::new().max_rect(card.shrink(BUBBLE_PAD * look.scale)));
            // место под крестик в правом верхнем углу
            ui.add_space(14.0 * look.scale);
            ui.label(
                egui::RichText::new(&news.title)
                    .size(16.5 * look.scale)
                    .color(title_color)
                    .strong(),
            );
            if !news.lead.is_empty() {
                ui.add_space(4.0 * look.scale);
                ui.label(
                    egui::RichText::new(&news.lead)
                        .size(14.5 * look.scale)
                        .color(lead_color),
                );
            }
            ui.add_space(4.0 * look.scale);
            draw_close_button(&painter, bubble_close_rect(size, look.scale), look);

            // нижняя полоса: место под стрелки, дата слева, подсказка справа
            let footer = bubble_footer_rect(size, look.scale);
            ui.allocate_space(footer.size());
            let (prev, next) = bubble_arrow_rects(size, look.scale);
            let arrow_ink = Color32::from_rgb(190, 190, 200);
            draw_chevron(&painter, prev, false, arrow_ink, look.scale);
            draw_chevron(&painter, next, true, arrow_ink, look.scale);
            let font = egui::FontId::proportional(12.5 * look.scale);
            let when = format_when(news.published);
            let hint = "клик — открыть";
            let gap = 18.0 * look.scale;
            let when_width = painter
                .layout_no_wrap(when.clone(), font.clone(), foot_color)
                .size()
                .x;
            let hint_width = painter
                .layout_no_wrap(hint.to_string(), font.clone(), foot_color)
                .size()
                .x;
            let total = when_width + gap + hint_width;
            let start = footer.center().x - total * 0.5;
            painter.text(
                egui::pos2(start, footer.center().y),
                egui::Align2::LEFT_CENTER,
                when,
                font.clone(),
                foot_color,
            );
            painter.text(
                egui::pos2(start + when_width + gap, footer.center().y),
                egui::Align2::LEFT_CENTER,
                hint,
                font,
                foot_color,
            );
            if let Some(cell) = measured {
                // поля карточки и отступ текста плюс небольшой запас
                cell.set(ui.min_rect().height() + 2.0 * (PAD + BUBBLE_PAD * look.scale) + 2.0);
            }
        });
}

/// Настоящая высота окна новостей: раскладываем текст в отдельном контексте egui.
pub(crate) fn measure_bubble(item: &feed::Item, look: Look) -> f32 {
    use std::cell::Cell;
    let ctx = egui::Context::default();
    let width = BUBBLE_W * look.scale + BUBBLE_PAD * 2.0 + PAD * 2.0;
    let raw = egui::RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(width, 2000.0))),
        ..Default::default()
    };
    let height = Cell::new(0.0f32);
    let _ = ctx.run(raw, |ctx| {
        draw_bubble(
            ctx,
            Some(item),
            look,
            egui::vec2(width, 2000.0),
            Some(&height),
        );
    });
    height.get().max(60.0 * look.scale)
}

pub(crate) fn bubble_window_size(item: &feed::Item, look: Look) -> (u32, u32) {
    let width = BUBBLE_W * look.scale + BUBBLE_PAD * 2.0 + PAD * 2.0;
    let height = measure_bubble(item, look) + PAD * 2.0;
    (width.round() as u32, height.round() as u32)
}

// ─── настройки ───────────────────────────────────────────────────────────

/// Проценты для меню трея.
pub(crate) fn percent(scale: f32) -> u32 {
    (scale * 100.0).round() as u32
}

// ─── окно настроек ───────────────────────────────────────────────────────

#[derive(Clone)]
pub(crate) struct SettingsForm {
    pub(crate) interval: String,
    pub(crate) size_percent: f32,
    pub(crate) bubble_percent: f32,
    pub(crate) hide_seconds: String,
    pub(crate) bubble_seconds: String,
    pub(crate) autostart: bool,
    pub(crate) glass: bool,
    pub(crate) tusks: bool,
}

pub(crate) struct SettingsValues {
    pub(crate) interval: u32,
    pub(crate) mascot_scale: f32,
    pub(crate) bubble_scale: f32,
    pub(crate) hide_after_seconds: u32,
    pub(crate) bubble_seconds: u32,
    pub(crate) autostart: bool,
    pub(crate) glass: bool,
    pub(crate) tusks: bool,
}

pub(crate) enum SettingsAction {
    Save(SettingsValues),
    /// Ползунок размера двигают: меняем размер сразу, без сохранения.
    PreviewSize(f32),
    PreviewBubbleSize(f32),
    /// Переключение темы применяется сразу.
    PreviewTheme(bool),
    /// Клыки включаются сразу, без сохранения.
    PreviewTusks(bool),
    Close,
}

/// Компактное окно настроек: группы с заголовками, подписи слева, контролы справа.
pub(crate) fn draw_settings(
    ctx: &egui::Context,
    form: &mut SettingsForm,
    fallback_interval: u32,
) -> Option<SettingsAction> {
    let look = Look {
        glass: form.glass,
        ..SETTINGS_LOOK
    };
    let ink = SETTINGS_INK;
    let controls = Controls::new(form.glass);
    let mut action = None;
    egui::CentralPanel::default()
        .frame(egui::Frame::NONE)
        .show(ctx, |ui| {
            let card = ui.max_rect().shrink(SETTINGS_PAD);
            draw_card(ui.painter(), card, 14.0, look);

            let header = Rect::from_min_size(
                card.min + egui::vec2(12.0, 0.0),
                egui::vec2(card.width() - 24.0, HEADER_HEIGHT),
            );
            ui.painter().text(
                header.left_center(),
                egui::Align2::LEFT_CENTER,
                "Настройки",
                egui::FontId::proportional(18.0),
                ink,
            );
            let close_rect = Rect::from_center_size(
                egui::pos2(header.right() - 8.0, header.center().y),
                egui::vec2(24.0, 24.0),
            );
            if ui
                .allocate_rect(close_rect, egui::Sense::click())
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .clicked()
            {
                action = Some(SettingsAction::Close);
            }
            draw_close_button(ui.painter(), close_rect, look);

            let body = Rect::from_min_max(
                egui::pos2(card.left() + 12.0, header.bottom() + 2.0),
                egui::pos2(card.right() - 12.0, card.bottom() - 8.0),
            );
            let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(body));

            section(&mut ui, "Проверка новостей");
            row_field(&mut ui, "Интервал", &mut form.interval, "мин", None);

            divider(&mut ui);
            section(&mut ui, "Мордашка");
            let size = slider_row(&mut ui, "Размер", &mut form.size_percent, &controls);
            if size {
                action = Some(SettingsAction::PreviewSize(form.size_percent));
            }

            if check_row(&mut ui, &mut form.tusks, "Орочьи клыки", &controls) {
                action = Some(SettingsAction::PreviewTusks(form.tusks));
            }

            divider(&mut ui);
            section(&mut ui, "Новости");
            let bubble = slider_row(&mut ui, "Размер окна", &mut form.bubble_percent, &controls);
            if bubble {
                action = Some(SettingsAction::PreviewBubbleSize(form.bubble_percent));
            }
            row_field(
                &mut ui,
                "Скрывать",
                &mut form.hide_seconds,
                "сек",
                Some("Через сколько секунд без новостей скрыть мордашку. 0 — никогда"),
            );
            row_field(
                &mut ui,
                "Показывать",
                &mut form.bubble_seconds,
                "сек",
                Some("Через сколько секунд скрыть окно новостей. 0 — не скрывать"),
            );

            divider(&mut ui);
            section(&mut ui, "Система");
            if check_row(&mut ui, &mut form.glass, "Стеклянная тема", &controls) {
                action = Some(SettingsAction::PreviewTheme(form.glass));
            }
            check_row(&mut ui, &mut form.autostart, "Автозапуск", &controls);

            divider(&mut ui);

            let buttons = Rect::from_min_size(
                egui::pos2(card.right() - 12.0 - 104.0, card.bottom() - 36.0),
                egui::vec2(104.0, 26.0),
            );
            let mut buttons_ui = ui.new_child(egui::UiBuilder::new().max_rect(buttons));
            buttons_ui.horizontal(|ui| {
                if ui.add(primary_button("Сохранить")).clicked() {
                    action = Some(SettingsAction::Save(SettingsValues {
                        interval: form.interval.parse().unwrap_or(fallback_interval),
                        mascot_scale: clamp_scale(form.size_percent / 100.0),
                        bubble_scale: clamp_scale(form.bubble_percent / 100.0),
                        hide_after_seconds: form.hide_seconds.parse().unwrap_or(0),
                        bubble_seconds: form.bubble_seconds.parse().unwrap_or(20),
                        glass: form.glass,
                        tusks: form.tusks,
                        autostart: form.autostart,
                    }));
                }
            });
        });
    action
}

/// Заголовок группы: мелкий, капсом, приглушённый.
fn section(ui: &mut egui::Ui, title: &str) {
    ui.add_space(1.0);
    ui.label(
        egui::RichText::new(title.to_uppercase())
            .size(10.0)
            .strong()
            .color(Color32::from_rgb(120, 122, 132)),
    );
}

/// Тонкая линия между группами.
fn divider(ui: &mut egui::Ui) {
    ui.add_space(2.0);
    let (rect, _) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 1.0), egui::Sense::hover());
    ui.painter().hline(
        rect.x_range(),
        rect.center().y,
        Stroke::new(1.0, Color32::from_rgb(56, 57, 63)),
    );
    ui.add_space(2.0);
}

/// Строка «подпись слева, поле и единицы справа».
///
/// Геометрия считается явно от ширины строки: поле со значением и единицы
/// измерения стоят в одних и тех же колонках во всех строках.
fn row_field(
    ui: &mut egui::Ui,
    label: &str,
    value: &mut String,
    unit_text: &str,
    tooltip: Option<&str>,
) {
    let row = row_rect(ui);
    paint_label(ui, row, label);
    paint_unit(ui, row, unit_text);
    let box_rect = value_box_rect(row);
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(box_rect)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    let response = child.add(
        egui::TextEdit::singleline(value)
            .desired_width(f32::INFINITY)
            .font(egui::FontId::proportional(14.0)),
    );
    if let Some(text) = tooltip {
        response.on_hover_text(text);
    }
}

/// Ширина колонки с подписью в строках настроек.
const LABEL_WIDTH: f32 = 80.0;
/// Ширина поля (или плашки) со значением — одна на все строки.
const VALUE_WIDTH: f32 = 48.0;
/// Колонка единиц измерения справа: «мин», «сек», «%».
const UNIT_WIDTH: f32 = 24.0;
/// Зазор между полем значения и единицами.
const VALUE_GAP: f32 = 4.0;
/// Высота строки настроек.
const ROW_HEIGHT: f32 = 19.0;

/// Занимает строку настроек фиксированной высоты и возвращает её прямоугольник.
fn row_rect(ui: &mut egui::Ui) -> Rect {
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, ROW_HEIGHT), egui::Sense::hover());
    rect
}

/// Прямоугольник поля со значением: одинаковый для полей ввода и плашек ползунков.
fn value_box_rect(row: Rect) -> Rect {
    Rect::from_min_size(
        egui::pos2(
            row.right() - UNIT_WIDTH - VALUE_GAP - VALUE_WIDTH,
            row.center().y - 10.0,
        ),
        egui::vec2(VALUE_WIDTH, 20.0),
    )
}

fn paint_label(ui: &egui::Ui, row: Rect, label: &str) {
    ui.painter().text(
        egui::pos2(row.left(), row.center().y),
        egui::Align2::LEFT_CENTER,
        label,
        egui::FontId::proportional(13.5),
        SETTINGS_INK,
    );
}

fn paint_unit(ui: &egui::Ui, row: Rect, text: &str) {
    ui.painter().text(
        egui::pos2(row.right(), row.center().y),
        egui::Align2::RIGHT_CENTER,
        text,
        egui::FontId::proportional(13.0),
        Color32::from_rgb(150, 152, 162),
    );
}

/// Цвета контролов: в стекле полупрозрачные, в чёрной теме сплошные.
struct Controls {
    field: Color32,
    border: Color32,
    rail: Color32,
    knob: Color32,
    knob_border: Color32,
}

impl Controls {
    fn new(glass: bool) -> Self {
        if glass {
            Self {
                field: Color32::from_rgba_unmultiplied(0, 0, 0, 52),
                border: Color32::from_white_alpha(38),
                rail: Color32::from_white_alpha(36),
                // кружок непрозрачный, иначе сквозь него видно дорожку
                knob: Color32::from_rgb(214, 216, 226),
                knob_border: Color32::from_black_alpha(80),
            }
        } else {
            Self {
                field: Color32::from_rgb(48, 48, 54),
                border: Color32::from_rgb(95, 95, 105),
                rail: Color32::from_rgb(62, 63, 71),
                knob: Color32::from_rgb(198, 200, 212),
                knob_border: Color32::from_rgb(40, 40, 46),
            }
        }
    }
}

/// Галочка: рамка того же цвета, что поля ввода, и зелёная отметка.
fn check_row(ui: &mut egui::Ui, checked: &mut bool, label: &str, controls: &Controls) -> bool {
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 18.0), egui::Sense::click());
    let mut changed = false;
    if response.clicked() {
        *checked = !*checked;
        changed = true;
    }
    let size = 15.0;
    let box_rect = Rect::from_min_size(
        egui::pos2(rect.left(), rect.center().y - size * 0.5),
        egui::vec2(size, size),
    );
    let border = if response.hovered() {
        Color32::from_rgb(150, 152, 162)
    } else {
        controls.border
    };
    let painter = ui.painter();
    painter.rect_filled(box_rect, 3.0, controls.field);
    painter.rect_stroke(
        box_rect,
        3.0,
        Stroke::new(1.0, border),
        egui::StrokeKind::Inside,
    );
    if *checked {
        let start = egui::pos2(box_rect.left() + 3.4, box_rect.center().y + 0.4);
        let middle = egui::pos2(box_rect.left() + 6.2, box_rect.bottom() - 3.6);
        let end = egui::pos2(box_rect.right() - 3.0, box_rect.top() + 4.0);
        let check = Stroke::new(1.7, Color32::from_rgb(150, 205, 160));
        painter.line_segment([start, middle], check);
        painter.line_segment([middle, end], check);
    }
    painter.text(
        egui::pos2(box_rect.right() + 8.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        label,
        egui::FontId::proportional(13.5),
        SETTINGS_INK,
    );
    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    changed
}

/// Дорожка ползунка с кружком: кружок непрозрачный, значение — целые проценты.
fn slider_value(
    ui: &mut egui::Ui,
    value: &mut f32,
    range: (f32, f32),
    width: f32,
    controls: &Controls,
) -> bool {
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(width, 18.0), egui::Sense::click_and_drag());
    let knob_r = 7.0;
    let rail = Rect::from_center_size(
        rect.center(),
        egui::vec2((width - knob_r * 2.0).max(10.0), 4.0),
    );
    let mut changed = false;
    if response.dragged() || response.clicked() {
        if let Some(pos) = response.interact_pointer_pos() {
            let t = ((pos.x - rail.left()) / rail.width()).clamp(0.0, 1.0);
            let next = (range.0 + t * (range.1 - range.0)).round();
            if (next - *value).abs() > f32::EPSILON {
                *value = next;
                changed = true;
            }
        }
    }
    let t = ((*value - range.0) / (range.1 - range.0)).clamp(0.0, 1.0);
    let knob = egui::pos2(rail.left() + t * rail.width(), rect.center().y);
    let painter = ui.painter();
    painter.rect_filled(rail, 2.0, controls.rail);
    painter.circle_filled(knob, knob_r, controls.knob);
    painter.circle_stroke(knob, knob_r, Stroke::new(1.0, controls.knob_border));
    ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
    changed
}

/// Значение в рамке — как поле ввода.
fn draw_value_chip(painter: &egui::Painter, rect: Rect, text: &str, controls: &Controls) {
    painter.rect_filled(rect, 4.0, controls.field);
    painter.rect_stroke(
        rect,
        4.0,
        Stroke::new(1.0, controls.border),
        egui::StrokeKind::Inside,
    );
    painter.text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        text,
        egui::FontId::proportional(13.0),
        SETTINGS_INK,
    );
}

/// Строка с ползунком: подпись слева, дорожка, значение и «%» — в тех же
/// колонках, что поля и единицы в строках с цифрами.
fn slider_row(ui: &mut egui::Ui, label: &str, value: &mut f32, controls: &Controls) -> bool {
    let row = row_rect(ui);
    paint_label(ui, row, label);
    paint_unit(ui, row, "%");

    let box_rect = value_box_rect(row);
    let track_left = row.left() + LABEL_WIDTH;
    let track_width = (box_rect.left() - 6.0 - track_left).max(40.0);
    let mut track_ui = ui.new_child(egui::UiBuilder::new().max_rect(Rect::from_min_size(
        egui::pos2(track_left, row.center().y - 9.0),
        egui::vec2(track_width, 18.0),
    )));
    let changed = slider_value(&mut track_ui, value, (60.0, 200.0), track_width, controls);
    draw_value_chip(
        ui.painter(),
        box_rect,
        &format!("{}", value.round() as i32),
        controls,
    );
    changed
}

/// Оформление окна настроек: светлая или тёмная тема плюс видимая рамка полей.
pub(crate) fn settings_style(ctx: &egui::Context, glass: bool) {
    ctx.set_visuals(egui::Visuals::dark());
    // стекло — полупрозрачные контролы, чёрная тема — сплошные
    let (fill, border, hover, rail, chip) = if glass {
        (
            Color32::from_rgba_unmultiplied(0, 0, 0, 52),
            Color32::from_white_alpha(38),
            Color32::from_white_alpha(86),
            Color32::from_rgba_unmultiplied(255, 255, 255, 26),
            Color32::from_rgba_unmultiplied(0, 0, 0, 96),
        )
    } else {
        (
            Color32::from_rgb(48, 48, 54),
            Color32::from_rgb(95, 95, 105),
            Color32::from_rgb(130, 130, 145),
            Color32::from_rgb(62, 63, 71),
            Color32::from_rgb(62, 63, 71),
        )
    };
    ctx.style_mut(|style| {
        style.spacing.item_spacing = egui::vec2(5.0, 2.0);
        style.visuals.extreme_bg_color = fill;
        style.visuals.widgets.inactive.bg_fill = rail;
        style.visuals.widgets.inactive.weak_bg_fill = chip;
        style.visuals.widgets.inactive.bg_stroke = egui::Stroke::new(1.0, border);
        style.visuals.widgets.hovered.bg_stroke = egui::Stroke::new(1.0, hover);
        style.visuals.widgets.active.bg_stroke = egui::Stroke::new(1.0, hover);
        style.visuals.widgets.inactive.fg_stroke.color = style.visuals.text_color();
        style.visuals.widgets.hovered.fg_stroke.color = style.visuals.text_color();
    });
}

fn primary_button(text: &str) -> egui::Button<'static> {
    egui::Button::new(
        egui::RichText::new(text.to_string())
            .size(14.0)
            .color(Color32::from_rgb(20, 40, 24)),
    )
    .fill(ACCENT)
    .stroke(Stroke::NONE)
    .min_size(egui::vec2(0.0, 28.0))
}

fn clamp_scale(scale: f32) -> f32 {
    scale.clamp(SCALE_MIN, SCALE_MAX)
}

const SETTINGS_INK: Color32 = Color32::from_rgb(236, 236, 240);

const SETTINGS_LOOK: Look = Look {
    scale: 1.0,
    glass: true,
    tusks: false,
    card_alpha: 196,
    face: Face::Smile,
    mood: Mood::Calm,
    blinking: false,
    wink: None,
    fade: 1.0,
};
