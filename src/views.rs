//! Vistas: rejillas guardadas con nombre, en la barra lateral de «En vivo».

use crate::anim;
use crate::app::{App, ToastKind};
use crate::icons::{self, Icon};
use crate::live::truncated;
use crate::theme::{self, c, r};
use crate::widgets::{self, idn};
use eframe::egui::{self, Align2, Pos2, Rect, RichText, Sense, Vec2};
use uuid::Uuid;

enum Action {
    Open(Uuid),
    Update(Uuid),
    Rename(Uuid, String),
    Remove(Uuid),
}

impl App {
    pub fn views_section(&mut self, ui: &mut egui::Ui) {
        let mut save_new = false;
        ui.horizontal(|ui| {
            widgets::overline(ui, "Vistas");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                save_new = widgets::icon_button(ui, Icon::Plus, "Guardar la rejilla actual como vista").clicked();
            });
        });
        let mut action = None;
        if self.store.views.is_empty() {
            widgets::muted(ui, "Organiza la rejilla y guárdala con +.");
        } else {
            egui::ScrollArea::vertical().id_salt("views").max_height(144.0).auto_shrink([false, true]).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                for view in &self.store.views {
                    // Marcada la que coincide con lo que hay ahora en la rejilla.
                    let current = self.store.view_layout(view.id).is_some_and(|l| (l.kind, l.size, &l.slots) == (self.store.layout.kind, self.store.layout.size, &self.store.layout.slots));
                    let cameras = view.layout.slots.iter().flatten().count();
                    let (rr, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 28.0), Sense::click());
                    let h = anim::toggle(ui.ctx(), idn(("view-hover", view.id)), resp.hovered(), anim::INSTANT);
                    let s = anim::toggle(ui.ctx(), idn(("view-current", view.id)), current, anim::BASE);
                    if h > 0.0 && !current {
                        ui.painter().rect_filled(rr, r::MD, c::RAISED.gamma_multiply(h));
                    }
                    if s > 0.0 {
                        ui.painter().rect_filled(rr, r::MD, c::tint(c::ACCENT, 14).gamma_multiply(s));
                        ui.painter().rect_filled(Rect::from_center_size(Pos2::new(rr.min.x + 1.0, rr.center().y), Vec2::new(2.0, rr.height() * s)), 0.0, c::ACCENT);
                    }
                    icons::paint(ui.painter(), Icon::Grid, Pos2::new(rr.min.x + 20.0, rr.center().y), 14.0, c::TEXT2);
                    let name = truncated(ui.painter(), &view.name, theme::font_body(), c::TEXT, rr.width() - 96.0);
                    ui.painter().galley(Pos2::new(rr.min.x + 34.0, rr.center().y - name.size().y / 2.0), name, c::TEXT);
                    ui.painter().text(Pos2::new(rr.max.x - 8.0, rr.center().y), Align2::RIGHT_CENTER, format!("{cameras} cám."), theme::font_mono_small(), c::TEXT2);
                    widgets::focus_ring(ui, &resp, r::MD);
                    if resp.hovered() {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                    let resp = resp.on_hover_text(format!("{}\nDoble clic: abrir · Clic derecho: más opciones", view.name));
                    if resp.double_clicked() {
                        action = Some(Action::Open(view.id));
                    }
                    resp.context_menu(|ui| {
                        if widgets::menu_item(ui, Some(Icon::Grid), "Abrir").clicked() {
                            action = Some(Action::Open(view.id));
                            ui.close();
                        }
                        if widgets::menu_item(ui, Some(Icon::Refresh), "Actualizar con la rejilla actual").clicked() {
                            action = Some(Action::Update(view.id));
                            ui.close();
                        }
                        if widgets::menu_item(ui, Some(Icon::Pen), "Renombrar…").clicked() {
                            action = Some(Action::Rename(view.id, view.name.clone()));
                            ui.close();
                        }
                        if widgets::menu_item(ui, Some(Icon::Trash), "Borrar vista").clicked() {
                            action = Some(Action::Remove(view.id));
                            ui.close();
                        }
                    });
                }
            });
        }
        ui.add_space(8.0);

        let empty_grid = self.store.layout.slots.iter().all(|s| s.is_none());
        if save_new {
            if empty_grid {
                self.toast(ToastKind::Info, "Añade cámaras a la rejilla antes de guardarla", false);
            } else {
                self.naming_view = Some((None, format!("Vista {}", self.store.views.len() + 1)));
            }
        }
        match action {
            Some(Action::Open(id)) => {
                self.store.apply_view(id);
                self.selected_slot = None;
            }
            Some(Action::Update(_)) if empty_grid => self.toast(ToastKind::Info, "La rejilla está vacía: la vista se deja como estaba", false),
            Some(Action::Update(id)) => {
                self.store.update_view(id);
                self.toast(ToastKind::Success, "Vista actualizada", false);
            }
            Some(Action::Rename(id, name)) => self.naming_view = Some((Some(id), name)),
            Some(Action::Remove(id)) => self.store.remove_view(id),
            None => {}
        }
    }

    /// Nombre de una vista nueva (`id` vacío) o de una que se renombra.
    pub fn view_name_modal(&mut self, ctx: &egui::Context) {
        let Some((id, mut name)) = self.naming_view.take() else { return };
        let mut save = false;
        let mut cancel = false;
        let modal = Self::modal(ctx, "view-name").show(ctx, |ui| {
            ui.set_width(352.0);
            let title = if id.is_some() { "Renombrar vista" } else { "Guardar vista" };
            ui.label(RichText::new(title).font(theme::font_title()).color(c::TEXT));
            ui.add_space(8.0);
            let input = widgets::text_input(ui, &mut name, "Entradas", None, false, 32.0, false, false);
            // Es el único campo: tiene el foco mientras el diálogo esté abierto.
            if !ui.memory(|m| m.focused().is_some()) {
                input.request_focus();
            }
            if id.is_none() {
                ui.add_space(4.0);
                widgets::muted(ui, "Se guardan la disposición, las cámaras de todas las páginas y el encaje de imagen.");
            }
            ui.add_space(12.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.add_enabled_ui(!name.trim().is_empty(), |ui| {
                    if widgets::button(ui, widgets::Kind::Primary, None, "Guardar", 32.0).clicked() {
                        save = true;
                    }
                });
                if widgets::button(ui, widgets::Kind::Ghost, None, "Cancelar", 32.0).clicked() {
                    cancel = true;
                }
            });
        });
        cancel |= modal.should_close();
        save |= !cancel && !name.trim().is_empty() && ctx.input(|i| i.key_pressed(egui::Key::Enter));
        if save {
            match id {
                Some(id) => self.store.rename_view(id, &name),
                None => self.store.add_view(&name),
            }
        } else if !cancel {
            self.naming_view = Some((id, name));
        }
    }
}
