//! Iconos vectoriales dibujados con el `Painter` (sin fuente de iconos): espacio de 24×24, trazo redondeado.

use eframe::egui::{Color32, Painter, Pos2, Rect, Shape, Stroke, Vec2};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Icon {
    Camera,
    Drive,
    List,
    Broadcast,
    Search,
    Plus,
    Minus,
    Close,
    Wifi,
    Pen,
    Trash,
    Expand,
    Reset,
    CaretDown,
    CaretRight,
    CaretLeft,
    Grid,
    Warning,
    Info,
    Check,
    Kiosk,
    Copy,
    Refresh,
    Grip,
    Eye,
    EyeOff,
    /// Muñequito: detección de personas.
    Person,
    PersonOff,
    Play,
    Pause,
    History,
    /// Pantalla con «HD»: calidad del video.
    Quality,
    /// Bandeja con flecha hacia fuera.
    Share,
    /// Bandeja con flecha hacia dentro.
    Import,
}

/// Dibuja `icon` centrado en `c`, de `size` px de lado.
pub fn paint(p: &Painter, icon: Icon, c: Pos2, size: f32, color: Color32) {
    let k = size / 24.0;
    let o = c - Vec2::splat(12.0 * k);
    let pt = |x: f32, y: f32| Pos2::new(o.x + x * k, o.y + y * k);
    let w = (1.6 * k).max(1.2);
    let st = Stroke::new(w, color);
    let line = |pts: &[(f32, f32)]| {
        let v: Vec<Pos2> = pts.iter().map(|&(x, y)| pt(x, y)).collect();
        p.add(Shape::line(v, st));
    };
    let closed = |pts: &[(f32, f32)]| {
        let v: Vec<Pos2> = pts.iter().map(|&(x, y)| pt(x, y)).collect();
        p.add(Shape::closed_line(v, st));
    };
    let circle = |x: f32, y: f32, r: f32| {
        p.circle_stroke(pt(x, y), r * k, st);
    };
    let rect = |x: f32, y: f32, w_: f32, h: f32, r: f32| {
        p.rect_stroke(Rect::from_min_size(pt(x, y), Vec2::new(w_ * k, h * k)), r * k, st, eframe::egui::StrokeKind::Middle);
    };
    let dot = |x: f32, y: f32| {
        p.circle_filled(pt(x, y), 1.3 * k.max(0.8), color);
    };
    let arc = |cx: f32, cy: f32, r: f32, a0: f32, a1: f32| {
        let n = 14;
        let v: Vec<Pos2> = (0..=n)
            .map(|i| {
                let a = (a0 + (a1 - a0) * i as f32 / n as f32).to_radians();
                pt(cx + r * a.cos(), cy + r * a.sin())
            })
            .collect();
        p.add(Shape::line(v, st));
    };
    match icon {
        Icon::Camera => {
            rect(3.0, 6.0, 13.0, 12.0, 2.0);
            line(&[(16.0, 10.0), (21.0, 7.0), (21.0, 17.0), (16.0, 14.0)]);
        }
        Icon::Drive => {
            rect(3.0, 4.0, 18.0, 7.0, 2.0);
            rect(3.0, 13.0, 18.0, 7.0, 2.0);
            dot(7.0, 7.5);
            dot(7.0, 16.5);
        }
        Icon::List => {
            for y in [6.0, 12.0, 18.0] {
                line(&[(9.0, y), (20.0, y)]);
                dot(4.5, y);
            }
        }
        Icon::Broadcast => {
            circle(12.0, 12.0, 2.0);
            arc(12.0, 12.0, 6.0, -50.0, 50.0);
            arc(12.0, 12.0, 6.0, 130.0, 230.0);
            arc(12.0, 12.0, 10.0, -50.0, 50.0);
            arc(12.0, 12.0, 10.0, 130.0, 230.0);
        }
        Icon::Search => {
            circle(11.0, 11.0, 6.5);
            line(&[(16.0, 16.0), (20.0, 20.0)]);
        }
        Icon::Plus => {
            line(&[(12.0, 5.0), (12.0, 19.0)]);
            line(&[(5.0, 12.0), (19.0, 12.0)]);
        }
        Icon::Minus => line(&[(5.0, 12.0), (19.0, 12.0)]),
        Icon::Close => {
            line(&[(6.0, 6.0), (18.0, 18.0)]);
            line(&[(18.0, 6.0), (6.0, 18.0)]);
        }
        Icon::Wifi => {
            arc(12.0, 19.0, 15.0, -135.0, -45.0);
            arc(12.0, 19.0, 10.0, -135.0, -45.0);
            arc(12.0, 19.0, 5.0, -135.0, -45.0);
            dot(12.0, 19.0);
        }
        Icon::Pen => {
            line(&[(4.0, 20.0), (5.0, 16.0), (16.5, 4.5), (19.5, 7.5), (8.0, 19.0), (4.0, 20.0)]);
        }
        Icon::Trash => {
            line(&[(4.0, 7.0), (20.0, 7.0)]);
            line(&[(9.0, 7.0), (9.0, 4.0), (15.0, 4.0), (15.0, 7.0)]);
            line(&[(6.0, 7.0), (7.0, 20.0), (17.0, 20.0), (18.0, 7.0)]);
            line(&[(10.0, 11.0), (10.0, 17.0)]);
            line(&[(14.0, 11.0), (14.0, 17.0)]);
        }
        Icon::Expand => {
            line(&[(14.0, 4.0), (20.0, 4.0), (20.0, 10.0)]);
            line(&[(10.0, 20.0), (4.0, 20.0), (4.0, 14.0)]);
            line(&[(20.0, 4.0), (13.0, 11.0)]);
            line(&[(4.0, 20.0), (11.0, 13.0)]);
        }
        Icon::Reset => {
            arc(12.0, 12.0, 8.0, -60.0, 250.0);
            line(&[(8.0, 1.5), (4.5, 4.5), (8.0, 7.5)]);
        }
        Icon::CaretDown => line(&[(6.0, 9.0), (12.0, 15.0), (18.0, 9.0)]),
        Icon::CaretRight => line(&[(9.0, 6.0), (15.0, 12.0), (9.0, 18.0)]),
        Icon::CaretLeft => line(&[(15.0, 6.0), (9.0, 12.0), (15.0, 18.0)]),
        Icon::Grid => {
            for (x, y) in [(4.0, 4.0), (13.5, 4.0), (4.0, 13.5), (13.5, 13.5)] {
                rect(x, y, 6.5, 6.5, 1.5);
            }
        }
        Icon::Warning => {
            closed(&[(12.0, 4.0), (21.0, 20.0), (3.0, 20.0)]);
            line(&[(12.0, 10.0), (12.0, 14.0)]);
            dot(12.0, 17.0);
        }
        Icon::Info => {
            circle(12.0, 12.0, 9.0);
            line(&[(12.0, 11.0), (12.0, 16.0)]);
            dot(12.0, 8.0);
        }
        Icon::Check => line(&[(5.0, 12.5), (9.5, 17.0), (19.0, 7.5)]),
        Icon::Kiosk => {
            rect(3.0, 4.0, 18.0, 13.0, 2.0);
            closed(&[(10.0, 8.5), (14.5, 10.5), (10.0, 12.5)]);
            line(&[(8.0, 21.0), (16.0, 21.0)]);
        }
        Icon::Copy => {
            rect(8.0, 8.0, 12.0, 12.0, 2.0);
            line(&[(16.0, 8.0), (16.0, 6.0), (14.0, 4.0), (6.0, 4.0), (4.0, 6.0), (4.0, 14.0), (6.0, 16.0), (8.0, 16.0)]);
        }
        Icon::Refresh => {
            arc(12.0, 12.0, 8.0, -40.0, 250.0);
            line(&[(20.0, 4.0), (20.0, 9.0), (15.0, 9.0)]);
        }
        Icon::Grip => {
            for x in [9.0, 15.0] {
                for y in [6.0, 12.0, 18.0] {
                    p.circle_filled(pt(x, y), 1.4 * k.max(0.8), color);
                }
            }
        }
        Icon::Eye => {
            line(&[(2.0, 12.0), (6.0, 7.5), (12.0, 5.5), (18.0, 7.5), (22.0, 12.0), (18.0, 16.5), (12.0, 18.5), (6.0, 16.5), (2.0, 12.0)]);
            circle(12.0, 12.0, 3.0);
        }
        Icon::EyeOff => {
            line(&[(2.0, 12.0), (6.0, 7.5), (12.0, 5.5), (18.0, 7.5), (22.0, 12.0), (18.0, 16.5), (12.0, 18.5), (6.0, 16.5), (2.0, 12.0)]);
            line(&[(4.0, 20.0), (20.0, 4.0)]);
        }
        Icon::Person | Icon::PersonOff => {
            circle(12.0, 5.0, 2.8);
            // Tronco, brazos abiertos y piernas.
            line(&[(12.0, 8.0), (12.0, 15.0)]);
            line(&[(6.0, 12.5), (12.0, 10.0), (18.0, 12.5)]);
            line(&[(7.5, 22.0), (12.0, 15.0), (16.5, 22.0)]);
            if icon == Icon::PersonOff {
                line(&[(3.0, 21.0), (21.0, 3.0)]);
            }
        }
        Icon::Play => closed(&[(8.0, 5.0), (19.0, 12.0), (8.0, 19.0)]),
        Icon::Pause => {
            line(&[(9.0, 5.0), (9.0, 19.0)]);
            line(&[(15.0, 5.0), (15.0, 19.0)]);
        }
        Icon::Share | Icon::Import => {
            line(&[(5.0, 13.0), (5.0, 20.0), (19.0, 20.0), (19.0, 13.0)]);
            line(&[(12.0, 3.5), (12.0, 15.0)]);
            if icon == Icon::Share {
                line(&[(7.5, 8.0), (12.0, 3.5), (16.5, 8.0)]);
            } else {
                line(&[(7.5, 10.5), (12.0, 15.0), (16.5, 10.5)]);
            }
        }
        Icon::Quality => {
            rect(2.0, 4.5, 20.0, 15.0, 2.5);
            // H
            line(&[(6.0, 9.0), (6.0, 15.0)]);
            line(&[(10.0, 9.0), (10.0, 15.0)]);
            line(&[(6.0, 12.0), (10.0, 12.0)]);
            // D
            line(&[(13.5, 9.0), (15.5, 9.0), (18.0, 11.0), (18.0, 13.0), (15.5, 15.0), (13.5, 15.0), (13.5, 9.0)]);
        }
        Icon::History => {
            circle(12.0, 12.0, 9.0);
            line(&[(12.0, 7.0), (12.0, 12.0), (15.5, 14.0)]);
        }
    }
}
