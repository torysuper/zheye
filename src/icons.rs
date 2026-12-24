use eframe::egui::{
    Color32, Painter, Pos2, Rect, Response, Shape, Stroke, StrokeKind, Ui, pos2, vec2,
};

use crate::theme;

pub fn button(ui: &mut Ui, icon: &str, label: &str, selected: bool) -> Response {
    let p = theme::palette();
    let (rect, response) = ui.allocate_exact_size(vec2(30.0, 30.0), eframe::egui::Sense::click());
    response.widget_info(|| {
        eframe::egui::WidgetInfo::labeled(eframe::egui::Role::Button, ui.is_enabled(), label)
    });
    let hovered = response.hovered() && ui.is_enabled();
    let down = response.is_pointer_button_down_on() && ui.is_enabled();
    let hover_t = ui.ctx().animate_bool_responsive(response.id.with("hover"), hovered);
    let press_t = ui.ctx().animate_bool_responsive(response.id.with("press"), down);
    if hovered || selected || hover_t > 0.01 {
        let base_bg = if selected { p.selected } else { p.hover };
        let alpha = if selected {
            base_bg.a()
        } else {
            (base_bg.a() as f32 * hover_t.clamp(0.0, 1.0)).round() as u8
        };
        let bg = Color32::from_rgba_unmultiplied(base_bg.r(), base_bg.g(), base_bg.b(), alpha);
        let expand = hover_t * 0.8 - press_t * 1.4;
        ui.painter().rect_filled(rect.expand(expand), 7.0, bg);
    }
    let color = if !ui.is_enabled() {
        p.disabled
    } else if selected || hovered {
        p.accent
    } else {
        p.ink
    };
    let scale = 1.0 + 0.08 * hover_t - 0.14 * press_t;
    draw_scaled(ui.painter(), icon, rect.center(), color, scale);
    response.on_hover_text(label)
}

pub fn draw(paint: &Painter, icon: &str, center: Pos2, color: Color32) {
    draw_scaled(paint, icon, center, color, 1.0);
}

pub fn draw_scaled(paint: &Painter, icon: &str, center: Pos2, color: Color32, scale: f32) {
    let stroke = Stroke::new(1.5 * scale, color);
    let point = |x, y| center + vec2(x, y) * scale;
    let line = |points: &[(f32, f32)]| {
        paint.add(Shape::line(
            points.iter().map(|&(x, y)| point(x, y)).collect(),
            stroke,
        ));
    };
    match icon {
        "down" => line(&[(-4., -2.), (0., 2.), (4., -2.)]),
        "refresh" => {
            let arc: Vec<_> = (0..=28)
                .map(|i| {
                    let a = -0.22_f32 + 5.68 * i as f32 / 28.;
                    (5.7 * a.cos(), 5.7 * a.sin())
                })
                .collect();
            line(&arc);
            line(&[(0.5, -4.2), (4., -4.2), (4., -7.7)]);
        }
        "chevrons" => {
            line(&[(-3.0, -1.5), (0.0, -4.5), (3.0, -1.5)]);
            line(&[(-3.0, 1.5), (0.0, 4.5), (3.0, 1.5)]);
        }
        "check" => line(&[(-5.0, 0.0), (-1.5, 3.5), (5.5, -3.7)]),
        "stack" => {
            paint.rect_stroke(
                Rect::from_min_max(point(-3.5, -3.5), point(6.0, 6.0)),
                1.4,
                stroke,
                StrokeKind::Inside,
            );
            line(&[(-6.0, 3.0), (-6.0, -6.0), (3.0, -6.0)]);
            line(&[(-1.0, 0.0), (3.5, 0.0)]);
            line(&[(-1.0, 2.5), (2.0, 2.5)]);
        }
        "keyboard" => {
            paint.rect_stroke(
                Rect::from_center_size(center, vec2(15.0, 10.0) * scale),
                2.1 * scale,
                stroke,
                StrokeKind::Inside,
            );
            for x in [-4.0, 0.0, 4.0] {
                paint.circle_filled(point(x, -1.2), 0.85 * scale, color);
            }
            line(&[(-3.5, 2.1), (3.5, 2.1)]);
        }
        "assistant" => {
            line(&[
                (-1., -6.),
                (0.5, -1.5),
                (5., 0.),
                (0.5, 1.5),
                (-1., 6.),
                (-2.5, 1.5),
                (-7., 0.),
                (-2.5, -1.5),
                (-1., -6.),
            ]);
            line(&[(5., -7.), (5., -3.)]);
            line(&[(3., -5.), (7., -5.)]);
        }
        "app" => {
            paint.rect_stroke(
                Rect::from_center_size(center, vec2(14., 14.) * scale),
                3.,
                stroke,
                StrokeKind::Inside,
            );
            line(&[(-6., -2.5), (6., -2.5)]);
        }
        "search" => {
            paint.circle_stroke(point(-1.5, -1.5), 4.75 * scale, stroke);
            line(&[(2.0, 2.0), (6.0, 6.0)]);
        }
        "add" => {
            line(&[(-5.5, 0.0), (5.5, 0.0)]);
            line(&[(0.0, -5.5), (0.0, 5.5)]);
        }
        "menu" => {
            for x in [-5.0, 0.0, 5.0] {
                paint.circle_filled(point(x, 0.0), 1.15 * scale, color);
            }
        }
        "pin" => {
            line(&[
                (-4.5, -7.0),
                (4.5, -7.0),
                (2.8, -5.0),
                (2.8, -1.3),
                (5.5, 1.6),
                (5.5, 3.0),
                (-5.5, 3.0),
                (-5.5, 1.6),
                (-2.8, -1.3),
                (-2.8, -5.0),
                (-4.5, -7.0),
            ]);
            line(&[(0.0, 3.0), (0.0, 7.5)]);
        }
        "capture" => {
            for (x, y) in [(-6.0, -6.0), (6.0, -6.0), (6.0, 6.0), (-6.0, 6.0)] {
                line(&[(x, y * 0.38), (x, y), (x * 0.38, y)]);
            }
        }
        "select" => {
            line(&[(-6.0, -2.7), (-6.0, -6.0), (-2.7, -6.0)]);
            line(&[(2.7, -6.0), (6.0, -6.0), (6.0, -2.7)]);
            line(&[(-6.0, 2.7), (-6.0, 6.0), (-2.7, 6.0)]);
            line(&[(2.7, 6.0), (6.0, 6.0), (6.0, 2.7)]);
            line(&[(-2.6, 0.0), (2.6, 0.0)]);
            line(&[(0.0, -2.6), (0.0, 2.6)]);
        }
        "rectangle" => {
            paint.rect_stroke(
                Rect::from_center_size(center, vec2(12.0, 10.0) * scale),
                1.6 * scale,
                stroke,
                StrokeKind::Inside,
            );
        }
        "arrow" => {
            line(&[(-5.5, 5.5), (5.5, -5.5), (-0.5, -5.5)]);
            line(&[(5.5, -5.5), (5.5, 0.5)]);
        }
        "line" => {
            line(&[(-5.5, 5.5), (5.5, -5.5)]);
        }
        "text" => {
            line(&[(-5.5, -5.5), (5.5, -5.5)]);
            line(&[(0.0, -5.5), (0.0, 6.0)]);
            line(&[(-2.2, 6.0), (2.2, 6.0)]);
        }
        "scroll" => {
            paint.rect_stroke(
                Rect::from_center_size(center, vec2(12.0, 14.0) * scale),
                2.0 * scale,
                stroke,
                StrokeKind::Inside,
            );
            line(&[(-2.5, -2.5), (0.0, -4.8), (2.5, -2.5)]);
            line(&[(0.0, -4.5), (0.0, 4.5)]);
            line(&[(-2.5, 2.5), (0.0, 4.8), (2.5, 2.5)]);
        }
        "clock" => {
            paint.circle_stroke(center, 6.2 * scale, stroke);
            line(&[(0.0, -3.5), (0.0, 0.2), (2.8, 1.8)]);
        }
        "pause" => {
            line(&[(-2.8, -5.0), (-2.8, 5.0)]);
            line(&[(2.8, -5.0), (2.8, 5.0)]);
        }
        "play" => {
            let pts = vec![point(-3.5, -5.2), point(5.2, 0.0), point(-3.5, 5.2)];
            paint.add(Shape::convex_polygon(pts, color, stroke));
        }
        "compare" => {
            paint.rect_stroke(
                Rect::from_center_size(center, vec2(14.0, 10.5) * scale),
                1.8 * scale,
                stroke,
                StrokeKind::Inside,
            );
            line(&[(0.0, -5.2), (0.0, 5.2)]);
        }
        "note" => {
            paint.rect_stroke(
                Rect::from_center_size(center, vec2(12.0, 13.5) * scale),
                1.8 * scale,
                stroke,
                StrokeKind::Inside,
            );
            line(&[(-3.2, -2.5), (3.2, -2.5)]);
            line(&[(-3.2, 0.5), (3.2, 0.5)]);
            line(&[(-3.2, 3.5), (1.2, 3.5)]);
        }
        "ocr" => {
            for (x, y) in [(-6.0, -6.0), (6.0, -6.0), (6.0, 6.0), (-6.0, 6.0)] {
                line(&[(x, y * 0.45), (x, y), (x * 0.45, y)]);
            }
            line(&[(-3.0, -2.0), (3.0, -2.0)]);
            line(&[(-3.0, 0.5), (3.0, 0.5)]);
            line(&[(-3.0, 3.0), (1.0, 3.0)]);
        }
        "translate" => {
            paint.rect_stroke(
                Rect::from_center_size(point(0.0, -0.8), vec2(13.5, 10.5) * scale),
                2.2 * scale,
                stroke,
                StrokeKind::Inside,
            );
            line(&[(-3.5, -2.5), (3.5, -2.5)]);
            line(&[(0.0, -4.0), (0.0, 2.0)]);
            line(&[(-2.5, 1.8), (2.5, -1.8)]);
        }
        "extract" => {
            paint.rect_stroke(
                Rect::from_center_size(center, vec2(14.0, 11.5) * scale),
                1.8 * scale,
                stroke,
                StrokeKind::Inside,
            );
            for y in [-2.6, 0.0, 2.6] {
                paint.circle_filled(point(-3.8, y), 0.9 * scale, color);
                line(&[(-1.2, y), (4.2, y)]);
            }
        }
        "summarize" => {
            line(&[(-5.5, -3.8), (5.5, -3.8)]);
            line(&[(-5.5, -0.6), (5.5, -0.6)]);
            line(&[(-5.5, 2.6), (2.0, 2.6)]);
        }
        "pin-filled" => {
            let pts = vec![
                point(-4.5, -7.0),
                point(4.5, -7.0),
                point(2.8, -5.0),
                point(2.8, -1.3),
                point(5.5, 1.6),
                point(5.5, 3.0),
                point(-5.5, 3.0),
                point(-5.5, 1.6),
                point(-2.8, -1.3),
                point(-2.8, -5.0),
            ];
            paint.add(Shape::convex_polygon(pts, color, stroke));
            line(&[(0.0, 3.0), (0.0, 7.5)]);
        }
        "pen" => {
            line(&[
                (-6.0, 6.0),
                (-5.1, 1.6),
                (3.8, -7.0),
                (7.0, -3.8),
                (-1.7, 5.1),
                (-6.0, 6.0),
            ]);
            line(&[(1.7, -5.0), (5.0, -1.7)]);
        }
        "marker" => {
            line(&[
                (-6.5, 2.25),
                (-3.2, -1.1),
                (2.85, -7.1),
                (7.1, -2.85),
                (1.1, 3.2),
                (-2.25, 6.5),
                (-6.5, 2.25),
            ]);
            line(&[(-3.2, -1.1), (1.1, 3.2)]);
            line(&[(-7.0, 7.5), (0.5, 7.5)]);
        }
        "mosaic" => {
            for (row, y) in [-4.6, 0.0, 4.6].into_iter().enumerate() {
                for (column, x) in [-4.6, 0.0, 4.6].into_iter().enumerate() {
                    let tile = Rect::from_center_size(point(x, y), vec2(3.2, 3.2) * scale);
                    paint.rect_filled(
                        tile,
                        0.45,
                        color.gamma_multiply(if (row + column) % 2 == 0 { 1.0 } else { 0.62 }),
                    );
                }
            }
        }
        "undo" | "redo" => {
            let d = if icon == "redo" { -1.0 } else { 1.0 };
            line(&[(-1.5 * d, -5.0), (-6.0 * d, -1.5), (-1.5 * d, 2.0)]);
            line(&[
                (-6.0 * d, -1.5),
                (2.0 * d, -1.5),
                (5.0 * d, 0.0),
                (6.2 * d, 2.8),
                (6.2 * d, 5.0),
            ]);
        }
        "save" => {
            line(&[(0.0, -6.0), (0.0, 2.3), (-3.4, -1.0)]);
            line(&[(0.0, 2.3), (3.4, -1.0)]);
            line(&[(-6.0, 2.7), (-6.0, 5.8), (6.0, 5.8), (6.0, 2.7)]);
        }
        "close" => {
            line(&[(-4.5, -4.5), (4.5, 4.5)]);
            line(&[(4.5, -4.5), (-4.5, 4.5)]);
        }
        "copy" => {
            paint.rect_stroke(
                Rect::from_min_max(point(-2.5, -2.5), point(6.0, 6.0)),
                1.5,
                stroke,
                StrokeKind::Inside,
            );
            line(&[
                (2.5, -4.8),
                (2.5, -6.0),
                (-6.0, -6.0),
                (-6.0, 2.5),
                (-4.8, 2.5),
            ]);
        }
        "star" | "star-filled" => {
            let points = (0..10)
                .map(|index| {
                    let angle = index as f32 * std::f32::consts::PI / 5.0;
                    let radius = if index % 2 == 0 { 6.5 } else { 3.0 };
                    let offset = vec2(angle.sin(), -angle.cos()) * radius * scale;
                    pos2(center.x + offset.x, center.y + offset.y)
                })
                .collect();
            paint.add(if icon == "star-filled" {
                Shape::convex_polygon(points, color, stroke)
            } else {
                Shape::closed_line(points, stroke)
            });
        }
        _ => {}
    }
}
