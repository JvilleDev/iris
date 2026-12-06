use crate::anim;
use crate::app::{App, Tab, ToastKind};
use crate::discovery::Category;
use crate::icons::{self, Icon};
use crate::live::truncated;
use crate::model::*;
use crate::theme::{self, c, r};
use crate::widgets::{self, idn, State};
use eframe::egui::{self, Align2, Pos2, Rect, RichText, Sense, Stroke, Vec2};
use uuid::Uuid;

fn count(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// Validación en vivo del formulario de host. Devuelve (nombre, host, puerto).
pub fn validate(name: &str, host: &str, port: &str) -> [Option<&'static str>; 3] {
    let n = if name.trim().is_empty() { Some("Introduce un nombre") } else { None };
    let h = host.trim();
    let valid_host = !h.is_empty()
        && !h.contains(char::is_whitespace)
        && !h.contains("://")
        && h.chars().all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '-' | '_'))
        && (h.parse::<std::net::Ipv4Addr>().is_ok() || !h.chars().all(|ch| ch.is_ascii_digit() || ch == '.'));
    let hv = if valid_host { None } else { Some("IP o host no válido") };
    let p = port.trim();
    let pv = if p.is_empty() || p.parse::<u16>().map(|v| v >= 1).unwrap_or(false) { None } else { Some("Puerto entre 1 y 65535") };
    [n, hv, pv]
}

/// Validación del alta por P2P: (nombre, número de serie, —). `serial` ya normalizado.
pub fn validate_p2p(name: &str, serial: &str) -> [Option<&'static str>; 3] {
    let n = validate(name, "x", "")[0];
    // Los de fábrica tienen 15; se admite margen para derivados. Va dentro de una ruta: solo letras y cifras.
    let valid = (10..=32).contains(&serial.len()) && serial.chars().all(|ch| ch.is_ascii_alphanumeric());
    [n, (!valid).then_some("Serial no válido"), None]
}

/// El host tal como se guardará (o se probará) con lo escrito en el formulario.
fn form_host(host: &Host, port_text: &str, serial: &str, mac: &str, info: Option<&crate::deviceinfo::DeviceInfo>) -> Host {
    let mut host = host.clone();
    host.name = host.name.trim().to_string();
    host.host = host.host.trim().to_string();
    if host.p2p {
        host.brand = Brand::Dahua;
    }
    host.port = if host.p2p || port_text.trim().is_empty() { host.brand.default_port().to_string() } else { port_text.trim().to_string() };
    // Modo híbrido: se guardan MAC + serie + credenciales. Serie escrita; si no, la detectada en `info`.
    let serial = normalize_serial(serial);
    host.serial = if !serial.is_empty() { serial.clone() } else { info.map(|i| normalize_serial(&i.serial)).unwrap_or_default() };
    let mac_norm = crate::deviceinfo::normalize_mac(mac);
    host.mac = if !mac_norm.is_empty() { mac_norm } else { info.map(|i| i.mac.clone()).unwrap_or_default() };
    host.info = if host.p2p {
        // La información de otro serie no vale para este.
        let mut info = info.filter(|i| i.serial == serial).cloned().unwrap_or_default();
        info.serial = serial;
        Some(info)
    } else {
        info.filter(|i| !i.is_empty()).cloned()
    };
    host
}

fn kind_label(kind: crate::deviceinfo::DeviceKind) -> &'static str {
    match kind {
        crate::deviceinfo::DeviceKind::Nvr => "NVR / Grabador",
        crate::deviceinfo::DeviceKind::Camera => "Cámara IP",
    }
}

fn kind_chip(ui: &mut egui::Ui, kind: Option<crate::deviceinfo::DeviceKind>) {
    if let Some(k) = kind {
        let color = if k == crate::deviceinfo::DeviceKind::Nvr { c::NVR } else { c::ACCENT };
        widgets::chip(ui, kind_label(k), color);
    }
}

/// Datos conocidos del equipo, como pares etiqueta/valor.
fn info_fields(info: &crate::deviceinfo::DeviceInfo) -> Vec<(&'static str, String)> {
    let fields = [("Modelo", info.model.clone()), ("Firmware", info.firmware.clone()), ("N.º de serie", info.serial.clone()), ("MAC", info.mac.clone()), ("Nombre", info.name.clone())];
    fields.into_iter().filter(|(_, v)| !v.is_empty()).collect()
}

/// Lo que muestra la ventana «Información» de un host guardado. Nunca la contraseña.
fn host_fields(host: &Host) -> Vec<(&'static str, String)> {
    let mut out = vec![("Marca", host.brand.label().to_string()), ("Dirección", host.address())];
    if !host.username.is_empty() {
        out.push(("Usuario", host.username.clone()));
    }
    out.extend(host.info.as_ref().map(info_fields).unwrap_or_default());
    out
}

/// Botón de copiar; tras pulsarlo muestra un visto durante un momento.
fn copy_button(ui: &mut egui::Ui, key: &str, value: &str) {
    let id = idn(("copied", key));
    let now = ui.input(|i| i.time);
    let copied = ui.data(|d| d.get_temp::<f64>(id)).is_some_and(|t| now - t < 1.5);
    let (icon, tip) = if copied { (Icon::Check, "Copiado") } else { (Icon::Copy, "Copiar") };
    if widgets::icon_button(ui, icon, tip).clicked() {
        ui.ctx().copy_text(value.to_string());
        ui.data_mut(|d| d.insert_temp(id, now));
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(1600));
    }
}

/// Bloque «Información del dispositivo» del formulario: tipo y fabricante, y los datos en columnas iguales.
fn info_block(ui: &mut egui::Ui, info: Option<&crate::deviceinfo::DeviceInfo>, loading: bool) {
    let Some(info) = info.filter(|i| !i.is_empty()) else {
        ui.horizontal(|ui| {
            if loading {
                widgets::spinner(ui, 14.0, c::CONNECTING);
                ui.label(RichText::new("Obteniendo información del dispositivo…").font(theme::font_small()).color(c::CONNECTING));
            } else {
                widgets::muted(ui, "Sin información del dispositivo. Revisa usuario y contraseña y pulsa ↻ para consultarla (ONVIF, API del fabricante y ARP).");
            }
        });
        return;
    };
    if info.kind.is_some() || !info.manufacturer.is_empty() || loading {
        ui.horizontal(|ui| {
            kind_chip(ui, info.kind);
            if !info.manufacturer.is_empty() {
                widgets::chip(ui, &info.manufacturer, c::TEXT2);
            }
            if loading {
                widgets::spinner(ui, 12.0, c::CONNECTING);
            }
        });
        ui.add_space(6.0);
    }
    let fields = info_fields(info);
    let source = (!info.sources.is_empty()).then(|| format!("Fuente: {}", info.sources.join(" · ")));
    egui::Frame::new().fill(c::PANEL).corner_radius(r::MD).inner_margin(12).show(ui, |ui| {
        ui.set_width(ui.available_width());
        let gap = 16.0;
        // Tantas columnas como quepan; con sitio de sobra, una sola fila.
        let cols = (((ui.available_width() + gap) / (150.0 + gap)).floor() as usize).clamp(2, fields.len().max(2));
        let w = (ui.available_width() - gap * (cols as f32 - 1.0)) / cols as f32;
        ui.spacing_mut().item_spacing = Vec2::new(gap, 10.0);
        for row in fields.chunks(cols) {
            ui.horizontal_top(|ui| {
                for (label, value) in row {
                    ui.allocate_ui_with_layout(Vec2::new(w, 32.0), egui::Layout::top_down(egui::Align::Min), |ui| {
                        ui.set_width(w);
                        ui.spacing_mut().item_spacing.y = 2.0;
                        widgets::muted(ui, *label);
                        let r = ui.add(egui::Label::new(RichText::new(value.as_str()).font(theme::font_mono()).color(c::TEXT)).truncate().sense(Sense::click()));
                        let tip = match &source {
                            Some(s) => format!("{value}\nClic para copiar · {s}"),
                            None => format!("{value}\nClic para copiar"),
                        };
                        if r.on_hover_text(tip).clicked() {
                            ui.ctx().copy_text(value.to_string());
                        }
                    });
                }
            });
        }
    });
    for n in &info.notes {
        ui.add_space(4.0);
        ui.label(RichText::new(n).font(theme::font_small()).color(c::WARNING));
    }
}

/// Qué pidió el usuario sobre la ficha de un canal.
enum TileAction {
    Open,
    Rename,
    Remove,
}

/// Ficha de canal: estado, nombre y número; al pasar el cursor, «Renombrar» y «Quitar canal».
fn channel_tile(ui: &mut egui::Ui, ch: &Channel, size: Vec2, state: State) -> Option<TileAction> {
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    if !ui.is_rect_visible(rect) {
        return None;
    }
    let hovered = ui.rect_contains_pointer(rect);
    let h = anim::toggle(ui.ctx(), idn(("ch-tile", ch.id)), hovered, anim::FAST);
    let p = ui.painter_at(rect);
    p.rect(rect, r::MD, anim::mix(c::PANEL, c::OVERLAY, h), Stroke::new(1.0, anim::mix(c::B_SUBTLE, c::B_STRONG, h)), egui::StrokeKind::Inside);
    let y = rect.center().y;
    widgets::paint_state(ui, Pos2::new(rect.min.x + 16.0, y), state, false);
    // El número deja sitio al lápiz y la `x` al pasar el cursor.
    let number = format!("CH {:02}", ch.channel_number);
    let nw = widgets::text_width(ui, &number, &theme::font_mono_small());
    p.text(Pos2::new(rect.max.x - 12.0 - 48.0 * h, y), Align2::RIGHT_CENTER, number, theme::font_mono_small(), c::TEXT2);
    let name = truncated(&p, &ch.name, theme::font_body(), c::TEXT, size.x - nw - 50.0 - 48.0 * h);
    p.galley(Pos2::new(rect.min.x + 30.0, y - name.size().y / 2.0), name, c::TEXT);
    widgets::focus_ring(ui, &resp, r::MD);

    let mut action = None;
    let xr = Rect::from_center_size(Pos2::new(rect.max.x - 18.0, y), Vec2::splat(22.0));
    let mut over_x = false;
    if hovered {
        let er = xr.translate(Vec2::new(-24.0, 0.0));
        let eresp = ui.interact(er, idn(("rename", ch.id)), Sense::click());
        let over_e = eresp.hovered();
        icons::paint(&p, Icon::Pen, er.center(), 12.0, if over_e { c::TEXT } else { c::TEXT2.gamma_multiply(h) });
        if eresp.on_hover_text("Renombrar canal").clicked() {
            action = Some(TileAction::Rename);
        }
        let xresp = ui.interact(xr, idn(("rm", ch.id)), Sense::click());
        over_x = xresp.hovered();
        icons::paint(&p, Icon::Close, xr.center(), 12.0, if over_x { c::ERROR } else { c::TEXT2.gamma_multiply(h) });
        if xresp.on_hover_text("Quitar canal").clicked() {
            action = Some(TileAction::Remove);
        }
        // Sobre un botón no hay mano genérica, aviso de la ficha ni doble clic.
        over_x |= over_e;
    }
    if hovered && !over_x {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    let resp = resp.on_hover_text(format!("{} · {}\nDoble clic: pantalla completa", ch.name, state.label()));
    if resp.double_clicked() && !over_x {
        action = Some(TileAction::Open);
    }
    action
}

impl App {
    pub fn devices_ui(&mut self, ui: &mut egui::Ui) {
        egui::CentralPanel::default().frame(egui::Frame::new().fill(c::BASE).inner_margin(egui::Margin::same(24))).show(ui, |ui| {
            let avail = ui.available_width();
            let content_w = avail.min(1280.0);
            ui.add_space(0.0);
            let side = ((avail - content_w) / 2.0).max(0.0);
            ui.horizontal_top(|ui| {
                ui.add_space(side);
                ui.vertical(|ui| {
                    ui.set_width(content_w);
                    self.devices_content(ui);
                });
            });
        });
    }

    fn devices_content(&mut self, ui: &mut egui::Ui) {
        let hosts = self.store.hosts.clone();
        let n_ch: usize = hosts.iter().map(|h| h.channels.len()).sum();
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.label(RichText::new("Dispositivos").font(theme::font_display()).color(c::TEXT));
                widgets::muted(ui, format!("{} · {}", count(hosts.len(), "host", "hosts"), count(n_ch, "canal", "canales")));
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if widgets::primary(ui, Some(Icon::Plus), "Añadir host").clicked() {
                    self.open_host_form(None, false);
                }
                if widgets::secondary(ui, Some(Icon::Wifi), "Escanear red").clicked() {
                    self.start_discovery();
                }
                if !hosts.is_empty() && widgets::secondary(ui, Some(Icon::Share), "Exportar").on_hover_text("Guarda hosts en un archivo .iris para compartirlos").clicked() {
                    self.exporting = Some(hosts.iter().map(|h| h.id).collect());
                }
                if widgets::secondary(ui, Some(Icon::Import), "Importar").on_hover_text("Abre un archivo .iris (también puedes soltarlo en la ventana)").clicked() {
                    self.pick_config();
                }
            });
        });
        ui.add_space(8.0);
        if hosts.is_empty() {
            ui.add_space(64.0);
            ui.vertical_centered(|ui| {
                let (ir, _) = ui.allocate_exact_size(Vec2::splat(48.0), Sense::hover());
                icons::paint(ui.painter(), Icon::Drive, ir.center(), 48.0, c::TEXT3);
                ui.add_space(8.0);
                ui.label(RichText::new("Sin dispositivos").font(theme::font_display()).color(c::TEXT));
                ui.label(RichText::new("Añade un NVR o una cámara IP manualmente, o busca dispositivos ONVIF y RTSP en tu red.").font(theme::font_body()).color(c::TEXT2));
            });
            return;
        }
        let mut edit: Option<Host> = None;
        let mut delete: Option<Uuid> = None;
        let mut rescan: Option<Host> = None;
        let mut remove_ch: Option<(Uuid, Uuid)> = None;
        let mut open_ch: Option<Uuid> = None;
        let mut rename_ch: Option<(Uuid, Uuid, String)> = None;
        let mut mosaic: Option<Vec<Uuid>> = None;
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            for host in &hosts {
                let scanning = self.scanning_hosts.contains(&host.id);
                let in_grid: Vec<Uuid> = self.store.layout.slots.iter().flatten().copied().collect();
                let states: Vec<State> = host.channels.iter().map(|ch| if in_grid.contains(&ch.id) { self.channel_state(ch.id) } else { State::Idle }).collect();
                let opacity = ui.opacity();
                ui.set_opacity(opacity * anim::appear(ui.ctx(), idn(("host-card", host.id)), anim::SLOW));
                widgets::card(ui, false, |ui| {
                    ui.set_width(ui.available_width());
                    ui.spacing_mut().item_spacing.y = 8.0;
                    ui.horizontal(|ui| {
                        ui.set_height(40.0);
                        let (ir, _) = ui.allocate_exact_size(Vec2::splat(40.0), Sense::hover());
                        ui.painter().rect_filled(ir, r::MD, c::OVERLAY);
                        icons::paint(ui.painter(), if host.channels.len() > 1 { Icon::Drive } else { Icon::Camera }, ir.center(), 22.0, c::TEXT2);
                        ui.add_space(4.0);
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 2.0;
                            ui.spacing_mut().interact_size.y = 20.0;
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(&host.name).font(theme::font_title()).color(c::TEXT));
                                // El nombre autogenerado ya suele decir el tipo.
                                let kind = host.info.as_ref().and_then(|i| i.kind).filter(|k| !host.name.contains(kind_label(*k)));
                                kind_chip(ui, kind);
                                if scanning {
                                    widgets::spinner(ui, 14.0, c::CONNECTING);
                                    ui.label(RichText::new("Detectando canales…").font(theme::font_small()).color(c::CONNECTING));
                                } else if self.info_hosts.contains(&host.id) {
                                    widgets::spinner(ui, 12.0, c::CONNECTING);
                                } else {
                                    let live = states.iter().filter(|s| **s == State::Live).count();
                                    let active = states.iter().filter(|s| **s != State::Idle).count();
                                    if active > 0 {
                                        let worst = if states.contains(&State::Error) { State::Error } else if states.contains(&State::Connecting) { State::Connecting } else { State::Live };
                                        ui.add_space(4.0);
                                        widgets::state_dot(ui, worst);
                                        ui.label(RichText::new(format!("{live}/{active} en vivo")).font(theme::font_small()).color(worst.color()));
                                    }
                                }
                            });
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 4.0;
                                ui.label(RichText::new(format!("{} ·", host.brand.label())).font(theme::font_small()).color(c::TEXT2));
                                if let Some(serial) = host.via_serial() {
                                    widgets::chip(ui, "P2P", c::ACCENT);
                                    ui.label(RichText::new(serial).font(theme::font_mono()).color(c::TEXT));
                                } else {
                                    ui.label(RichText::new(format!("{}:{}", host.host, host.port)).font(theme::font_mono()).color(c::TEXT));
                                }
                                if host.username.is_empty() {
                                    ui.label(RichText::new("· sin credenciales").font(theme::font_small()).color(c::WARNING));
                                }
                            });
                        });
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if widgets::icon_button(ui, Icon::Trash, "Borrar").clicked() {
                                delete = Some(host.id);
                            }
                            if widgets::icon_button(ui, Icon::Pen, "Editar").clicked() {
                                edit = Some(host.clone());
                            }
                            if widgets::icon_button(ui, Icon::Refresh, "Volver a detectar canales e información").clicked() {
                                rescan = Some(host.clone());
                            }
                            if widgets::icon_button(ui, Icon::Info, "Información del dispositivo").clicked() {
                                self.info_view = Some(host.id);
                            }
                            if widgets::icon_button(ui, Icon::Share, "Compartir este host").clicked() {
                                self.exporting = Some([host.id].into());
                            }
                            if !host.channels.is_empty() {
                                ui.add_space(4.0);
                                if widgets::secondary(ui, Some(Icon::Grid), "Ver en mosaico").on_hover_text("Abre todos sus canales en En vivo").clicked() {
                                    mosaic = Some(host.channels.iter().map(|ch| ch.id).collect());
                                }
                            }
                        });
                    });
                    ui.add_space(4.0);
                    if !host.channels.is_empty() {
                        widgets::overline(ui, &format!("Canales · {}", host.channels.len()));
                    }
                    if scanning && host.channels.is_empty() {
                        for w in [0.6, 0.45, 0.52] {
                            let (rc, _) = ui.allocate_exact_size(Vec2::new(ui.available_width() * w, 12.0), Sense::hover());
                            let t = (ui.input(|i| i.time) as f32 * 2.6).sin() * 0.2 + 0.8;
                            ui.painter().rect_filled(rc, r::SM, c::OVERLAY.gamma_multiply(t));
                        }
                    } else if host.channels.is_empty() {
                        widgets::muted(ui, "No se detectaron canales. Comprueba las credenciales o añade un canal manualmente.");
                    } else {
                        // Columnas iguales que llenan la tarjeta.
                        let gap = 10.0;
                        let cols = (((ui.available_width() + gap) / (260.0 + gap)).floor() as usize).max(1);
                        let w = ((ui.available_width() - gap * (cols as f32 - 1.0)) / cols as f32).floor();
                        ui.spacing_mut().item_spacing = Vec2::splat(gap);
                        for (row, chunk) in host.channels.chunks(cols).enumerate() {
                            ui.horizontal(|ui| {
                                for (i, ch) in chunk.iter().enumerate() {
                                    match channel_tile(ui, ch, Vec2::new(w, 40.0), states[row * cols + i]) {
                                        Some(TileAction::Open) => open_ch = Some(ch.id),
                                        Some(TileAction::Rename) => rename_ch = Some((host.id, ch.id, ch.name.clone())),
                                        Some(TileAction::Remove) => remove_ch = Some((host.id, ch.id)),
                                        None => {}
                                    }
                                }
                            });
                        }
                    }
                });
                ui.set_opacity(opacity);
                ui.add_space(12.0);
            }
        });
        if let Some(h) = edit {
            self.open_host_form(Some(h), false);
        }
        if let Some(id) = delete {
            self.confirm_delete = Some(id);
        }
        if let Some(h) = rescan {
            self.save_host_and_discover(h);
        }
        if rename_ch.is_some() {
            self.renaming = rename_ch;
        }
        if let Some((h, ch)) = remove_ch {
            self.store.remove_channel(h, ch);
        }
        if let Some(a) = open_ch.and_then(|id| self.store.all_channels().into_iter().find(|a| a.id == id)) {
            self.tab = Tab::Live;
            self.open_fullscreen(a);
        }
        if let Some(ids) = mosaic {
            let slots = &self.store.layout.slots;
            if ids.iter().all(|id| slots.contains(&Some(*id))) {
                // Ya están todos: ir a la página del primero.
                let first = slots.iter().position(|s| *s == ids.first().copied()).unwrap_or(0);
                self.go_page(first / self.store.layout.per_page());
            } else {
                self.store.place_all(&ids);
                self.selected_slot = None;
            }
            self.fullscreen = None;
            self.tab = Tab::Live;
        }
    }

    pub fn form_modal(&mut self, ctx: &egui::Context) {
        let Some(mut form) = self.form.take() else { return };
        let Some(mut host) = form.host.take() else { return };
        let mut save = false;
        let mut cancel = false;
        let mut probe = false;
        let errors = if host.p2p { validate_p2p(&host.name, &normalize_serial(&form.serial)) } else { validate(&host.name, &host.host, &form.port_text) };
        let show = |i: usize, form: &crate::app::HostForm| form.touched[i] || form.submitted;
        let title = if form.existing { "Editar host" } else { "Añadir host" };

        let modal = Self::modal(ctx, "host-form").show(ctx, |ui| {
            ui.set_width(432.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new(title).font(theme::font_title()).color(c::TEXT));
                if form.from_discovery {
                    widgets::chip(ui, "Encontrado en red", c::ACCENT);
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if widgets::icon_button(ui, Icon::Close, "Cerrar  (Esc)").clicked() {
                        cancel = true;
                    }
                });
            });
            ui.add_space(4.0);
            widgets::overline(ui, "Conexión");
            widgets::field_label(ui, "Nombre");
            let first = !form.existing && host.name.is_empty() && !form.touched[0];
            let r1 = widgets::text_input(ui, &mut host.name, "NVR Oficina", None, false, 32.0, show(0, &form) && errors[0].is_some(), false);
            if first {
                r1.request_focus();
            }
            if r1.lost_focus() {
                form.touched[0] = true;
            }
            if let (true, Some(e)) = (show(0, &form), errors[0]) {
                widgets::field_error(ui, e);
            }
            widgets::field_label(ui, "Conectar por");
            if widgets::choice(ui, idn("conn-mode"), &mut host.p2p, &[(false, "Dirección IP", Icon::Drive), (true, "Serial (P2P)", Icon::Broadcast)]) {
                form.touched[1] = false;
                form.submitted = false;
                form.probe_error = None;
            }
            if host.p2p {
                widgets::field_label(ui, "Serial");
                let serial_err = show(1, &form) && errors[1].is_some();
                let r2 = widgets::text_input(ui, &mut form.serial, "El de la etiqueta del equipo", None, true, 32.0, serial_err, false);
                if r2.changed() {
                    form.probe_error = None;
                    form.info = form.info.take().filter(|i| i.serial == normalize_serial(&form.serial));
                }
                if r2.lost_focus() {
                    form.touched[1] = true;
                }
                if let (true, Some(e)) = (show(1, &form), errors[1]) {
                    widgets::field_error(ui, e);
                }
                widgets::muted(ui, "NVR Dahua y derivados, con P2P activado. No hace falta estar en su red ni abrir puertos.");
            } else {
                widgets::field_label(ui, "Serial (P2P / híbrido)");
                let r = widgets::text_input(ui, &mut form.serial, "El de la etiqueta del equipo", None, true, 32.0, false, false);
                if r.changed() { form.probe_error = None; }
                widgets::field_label(ui, "Marca / protocolo");
                let before = host.brand;
                egui::ComboBox::from_id_salt("brand").width(ui.available_width()).selected_text(host.brand.label()).show_ui(ui, |ui| {
                    for b in Brand::ALL {
                        ui.selectable_value(&mut host.brand, b, b.label());
                    }
                });
                if host.brand != before && (form.port_text.is_empty() || form.port_text == before.default_port()) {
                    form.port_text.clear();
                }
                ui.columns_const(|[a, b]| {
                    a.set_width(a.available_width());
                    widgets::field_label(a, "Dirección IP / host");
                    let r2 = widgets::text_input(a, &mut host.host, "192.168.1.40", None, true, 32.0, show(1, &form) && errors[1].is_some(), false);
                    if r2.lost_focus() {
                        form.touched[1] = true;
                    }
                    if let (true, Some(e)) = (show(1, &form), errors[1]) {
                        widgets::field_error(a, e);
                    }
                    widgets::field_label(b, "Puerto");
                    let hint = host.brand.default_port().to_string();
                    let port_err = show(2, &form) && errors[2].is_some();
                    let r3 = widgets::text_input(b, &mut form.port_text, &hint, None, true, 32.0, port_err, false);
                    if r3.lost_focus() {
                        form.touched[2] = true;
                    }
                    if let (true, Some(e)) = (show(2, &form), errors[2]) {
                        widgets::field_error(b, e);
                    }
                });
            }
            widgets::field_label(ui, "MAC (híbrido · buscar en red local)");
            widgets::text_input(ui, &mut form.mac, "aa:bb:cc:dd:ee:ff", None, true, 32.0, false, false);
            ui.add_space(4.0);
            widgets::overline(ui, "Credenciales");
            ui.columns_const(|[a, b]| {
                a.horizontal(|ui| {
                    ui.set_min_height(20.0);
                    widgets::field_label(ui, "Usuario");
                });
                widgets::text_input(a, &mut host.username, "admin", None, false, 32.0, false, false);
                b.horizontal(|ui| {
                    widgets::field_label(ui, "Contraseña");
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let tip = if form.show_password { "Ocultar contraseña" } else { "Mostrar contraseña" };
                        if widgets::button(ui, widgets::Kind::Ghost, Some(if form.show_password { Icon::EyeOff } else { Icon::Eye }), "", 20.0).on_hover_text(tip).clicked() {
                            form.show_password = !form.show_password;
                        }
                    });
                });
                let pw = !form.show_password;
                widgets::text_input(b, &mut host.password, "", None, false, 32.0, false, pw);
            });
            ui.add_space(8.0);
            // Información del equipo antes de guardar: ¿es un NVR/DVR o una cámara?
            ui.horizontal(|ui| {
                let can = !form.probing && if host.p2p { errors[1].is_none() } else { !host.host.trim().is_empty() };
                let (label, tip) = match (host.p2p, form.info.is_some()) {
                    (true, _) => ("Probar conexión", "Abre el túnel P2P y consulta el equipo sin guardarlo; puede tardar unos segundos"),
                    (false, true) => ("Volver a consultar", "Consulta el equipo (ONVIF, API del fabricante, ARP y puertos) sin guardarlo"),
                    (false, false) => ("Obtener información", "Consulta el equipo (ONVIF, API del fabricante, ARP y puertos) sin guardarlo"),
                };
                ui.add_enabled_ui(can, |ui| {
                    if widgets::secondary(ui, Some(Icon::Search), label).on_hover_text(tip).clicked() {
                        probe = true;
                    }
                });
                if form.probing {
                    widgets::spinner(ui, 14.0, c::CONNECTING);
                    ui.label(RichText::new(if host.p2p { "Abriendo túnel…" } else { "Consultando…" }).font(theme::font_small()).color(c::CONNECTING));
                }
            });
            if let Some(e) = &form.probe_error {
                widgets::field_error(ui, e);
            }
            if let Some(info) = form.info.clone() {
                ui.add_space(4.0);
                egui::Frame::new().fill(c::RAISED).stroke(Stroke::new(1.0, c::B_SUBTLE)).corner_radius(r::LG).inner_margin(12).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    info_block(ui, Some(&info), form.probing);
                });
                // Sugerir la marca correcta si el equipo se identificó como Dahua/Hikvision/Reolink.
                let m = info.manufacturer.to_lowercase();
                let suggested = [("dahua", Brand::Dahua), ("hikvision", Brand::Hikvision), ("reolink", Brand::Reolink)].into_iter().find(|(k, _)| m.starts_with(k)).map(|(_, b)| b);
                if let Some(b) = suggested.filter(|b| *b != host.brand && !host.p2p) {
                    ui.horizontal(|ui| {
                        widgets::muted(ui, format!("Parece un equipo {}.", b.label()));
                        if widgets::small(ui, None, &format!("Usar {}", b.label())).clicked() {
                            if form.port_text.is_empty() || form.port_text == host.brand.default_port() {
                                form.port_text.clear();
                            }
                            host.brand = b;
                        }
                    });
                }
            } else {
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    let (ir, _) = ui.allocate_exact_size(Vec2::splat(14.0), Sense::hover());
                    icons::paint(ui.painter(), Icon::Info, ir.center(), 14.0, c::TEXT2);
                    widgets::muted(ui, "Al guardar se detectan los canales y la información del equipo en segundo plano.");
                });
            }
            ui.add_space(8.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let valid = errors.iter().all(|e| e.is_none());
                let label = if form.existing { "Guardar cambios" } else { "Añadir host" };
                ui.add_enabled_ui(valid, |ui| {
                    if widgets::button(ui, widgets::Kind::Primary, None, label, 32.0).clicked() {
                        save = true;
                    }
                });
                if !valid && ui.input(|i| i.pointer.any_click()) {
                    form.submitted = true;
                }
                if widgets::button(ui, widgets::Kind::Ghost, None, "Cancelar", 32.0).clicked() {
                    cancel = true;
                }
            });
        });
        if modal.should_close() {
            cancel = true;
        }
        if ctx.input(|i| i.key_pressed(egui::Key::Enter)) && errors.iter().all(|e| e.is_none()) && !cancel {
            save = true;
        }
        if save {
            self.save_host_and_discover(form_host(&host, &form.port_text, &form.serial, &form.mac, form.info.as_ref()));
        } else if !cancel {
            let probe_h = probe.then(|| form_host(&host, &form.port_text, &form.serial, &form.mac, form.info.as_ref()));
            form.host = Some(host);
            self.form = Some(form);
            if let Some(h) = probe_h {
                self.probe_host(h);
            }
        }
    }

    /// Datos del equipo, cada uno con su botón de copiar.
    pub fn info_modal(&mut self, ctx: &egui::Context) {
        let Some(id) = self.info_view else { return };
        let Some(host) = self.store.hosts.iter().find(|h| h.id == id).cloned() else {
            self.info_view = None;
            return;
        };
        let loading = self.info_hosts.contains(&id);
        let fields = host_fields(&host);
        let mut close = false;
        let modal = Self::modal(ctx, "host-info").show(ctx, |ui| {
            ui.set_width(432.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("Información").font(theme::font_title()).color(c::TEXT));
                if loading {
                    widgets::spinner(ui, 14.0, c::CONNECTING);
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if widgets::icon_button(ui, Icon::Close, "Cerrar  (Esc)").clicked() {
                        close = true;
                    }
                });
            });
            widgets::muted(ui, host.name.as_str());
            ui.add_space(8.0);
            ui.spacing_mut().item_spacing.y = 2.0;
            for (label, value) in &fields {
                ui.horizontal(|ui| {
                    ui.set_height(28.0);
                    ui.allocate_ui_with_layout(Vec2::new(120.0, 28.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        ui.set_width(120.0);
                        widgets::muted(ui, *label);
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        copy_button(ui, label, value);
                        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            ui.add(egui::Label::new(RichText::new(value.as_str()).font(theme::font_mono()).color(c::TEXT)).truncate()).on_hover_text(value.as_str());
                        });
                    });
                });
            }
            let info = host.info.as_ref();
            if info.is_none_or(|i| i.is_empty()) && !loading {
                ui.add_space(8.0);
                widgets::muted(ui, "Aún no hay información del equipo. Pulsa ↻ en su tarjeta para consultarla.");
            }
            for n in info.map(|i| i.notes.as_slice()).unwrap_or_default() {
                ui.add_space(6.0);
                ui.label(RichText::new(n).font(theme::font_small()).color(c::WARNING));
            }
            ui.add_space(12.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if widgets::secondary(ui, Some(Icon::Copy), "Copiar todo").clicked() {
                    let all: Vec<String> = fields.iter().map(|(l, v)| format!("{l}: {v}")).collect();
                    ui.ctx().copy_text(all.join("\n"));
                    close = true;
                    self.toast(ToastKind::Success, "Información copiada", false);
                }
            });
        });
        if close || modal.should_close() {
            self.info_view = None;
        }
    }

    pub fn delete_modal(&mut self, ctx: &egui::Context) {
        let Some(id) = self.confirm_delete else { return };
        let Some(host) = self.store.hosts.iter().find(|h| h.id == id).cloned() else {
            self.confirm_delete = None;
            return;
        };
        let mut confirm = false;
        let mut cancel = false;
        let modal = Self::modal(ctx, "confirm-delete").show(ctx, |ui| {
            ui.set_width(352.0);
            ui.label(RichText::new(format!("¿Borrar {}?", host.name)).font(theme::font_title()).color(c::TEXT));
            ui.add_space(4.0);
            ui.label(RichText::new(format!("Se quitarán sus {} canales de la rejilla. Esta acción no se puede deshacer.", host.channels.len())).font(theme::font_body()).color(c::TEXT2));
            ui.add_space(12.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if widgets::button(ui, widgets::Kind::Destructive, None, "Borrar host", 32.0).clicked() {
                    confirm = true;
                }
                let cancel_btn = widgets::button(ui, widgets::Kind::Secondary, None, "Cancelar", 32.0);
                if !ui.memory(|m| m.focused().is_some()) {
                    cancel_btn.request_focus();
                }
                if cancel_btn.clicked() {
                    cancel = true;
                }
            });
        });
        if modal.should_close() {
            cancel = true;
        }
        if confirm {
            self.store.remove_host(id);
            self.confirm_delete = None;
            self.toast(ToastKind::Info, format!("{} borrado", host.name), false);
        } else if cancel {
            self.confirm_delete = None;
        }
    }

    pub fn rename_modal(&mut self, ctx: &egui::Context) {
        let Some((host_id, ch_id, mut name)) = self.renaming.take() else { return };
        let mut save = false;
        let mut cancel = false;
        let modal = Self::modal(ctx, "rename-channel").show(ctx, |ui| {
            ui.set_width(352.0);
            ui.label(RichText::new("Renombrar canal").font(theme::font_title()).color(c::TEXT));
            ui.add_space(8.0);
            let input = widgets::text_input(ui, &mut name, "Vacío: nombre del equipo", None, false, 32.0, false, false);
            // Es el único campo: tiene el foco mientras el diálogo esté abierto.
            if !ui.memory(|m| m.focused().is_some()) {
                input.request_focus();
            }
            ui.add_space(4.0);
            widgets::muted(ui, "El nombre se guarda solo en Iris. Si lo dejas vacío, pulsa ↻ para recuperar el del equipo.");
            ui.add_space(12.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if widgets::button(ui, widgets::Kind::Primary, None, "Guardar", 32.0).clicked() {
                    save = true;
                }
                if widgets::button(ui, widgets::Kind::Ghost, None, "Cancelar", 32.0).clicked() {
                    cancel = true;
                }
            });
        });
        cancel |= modal.should_close();
        save |= !cancel && ctx.input(|i| i.key_pressed(egui::Key::Enter));
        if save {
            self.store.rename_channel(host_id, ch_id, &name);
        } else if !cancel {
            self.renaming = Some((host_id, ch_id, name));
        }
    }

    /// Modal del sistema: aparece fundiéndose mientras sube 12 px.
    pub fn modal(ctx: &egui::Context, name: &'static str) -> egui::Modal {
        let id = idn(name);
        let t = anim::appear(ctx, id.with("in"), anim::SLOW);
        let area = egui::Modal::default_area(id).anchor(Align2::CENTER_CENTER, Vec2::new(0.0, 12.0 * (1.0 - t)));
        egui::Modal::new(id).area(area).backdrop_color(c::SCRIM).frame(Self::modal_frame(ctx))
    }

    pub fn modal_frame(ctx: &egui::Context) -> egui::Frame {
        egui::Frame::new()
            .fill(c::OVERLAY)
            .stroke(Stroke::new(1.0, c::B_DEFAULT))
            .corner_radius(r::XL)
            .shadow(ctx.global_style().visuals.window_shadow)
            .inner_margin(egui::Margin::same(24))
    }

    pub fn discovery_window(&mut self, ctx: &egui::Context) {
        if self.discovery.is_none() {
            return;
        }
        let existing: Vec<String> = self.store.hosts.iter().map(|h| h.host.clone()).collect();
        let mut open = true;
        let mut rescan = false;
        let mut pick: Option<crate::discovery::Discovered> = None;
        let mut probe_creds = false;
        let d = self.discovery.as_mut().unwrap();
        Self::floating(ctx, egui::Window::new("Descubrimiento de red"))
            .title_bar(false)
            .collapsible(false)
            .frame(Self::window_frame_pub(ctx))
            .default_size([780.0, 480.0])
            .min_size([600.0, 340.0])
            .show(ctx, |ui| {
                ui.spacing_mut().item_spacing.y = 6.0;
                ui.horizontal(|ui| {
                    ui.add(egui::Label::new(RichText::new("Descubrimiento de red").font(theme::font_title()).color(c::TEXT)).selectable(false));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if widgets::icon_button(ui, Icon::Close, "Cerrar  (Esc)").clicked() {
                            open = false;
                        }
                    });
                });
                ui.horizontal(|ui| {
                    if d.searching {
                        widgets::spinner(ui, 14.0, c::CONNECTING);
                    }
                    let msg = if d.searching { format!("Buscando… {} encontrados", d.devices.len()) } else { format!("{} dispositivo(s) encontrado(s)", d.devices.len()) };
                    ui.label(RichText::new(msg).font(theme::font_body()).color(c::TEXT));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.add_enabled_ui(!d.searching, |ui| {
                            if widgets::secondary(ui, Some(Icon::Refresh), if d.searching { "Buscando…" } else { "Escanear red" }).clicked() {
                                rescan = true;
                            }
                        });
                    });
                });
                widgets::muted(ui, "ONVIF (WS-Discovery) y puertos RTSP en la subred local");
                if d.searching {
                    widgets::indeterminate_bar(ui);
                }
                // Identificar los equipos sin guardarlos: con usuario y contraseña se obtiene el modelo
                // y se distingue un NVR/DVR de una cámara.
                ui.add_space(2.0);
                widgets::overline(ui, "Consultar con credenciales (no se guardan)");
                ui.horizontal(|ui| {
                    ui.add_sized([150.0, 28.0], |ui: &mut egui::Ui| widgets::text_input(ui, &mut d.user, "Usuario", None, false, 28.0, false, false));
                    ui.add_sized([150.0, 28.0], |ui: &mut egui::Ui| widgets::text_input(ui, &mut d.pass, "Contraseña", None, false, 28.0, false, true));
                    ui.add_enabled_ui(!d.user.trim().is_empty() && !d.devices.is_empty(), |ui| {
                        if widgets::secondary(ui, Some(Icon::Search), "Identificar equipos").on_hover_text("Consulta modelo, firmware, serie y tipo de cada equipo con estas credenciales").clicked() {
                            probe_creds = true;
                        }
                    });
                    if !d.pending.is_empty() {
                        widgets::spinner(ui, 14.0, c::CONNECTING);
                        ui.label(RichText::new(format!("{} en curso", d.pending.len())).font(theme::font_small()).color(c::CONNECTING));
                    }
                });
                ui.add_space(2.0);
                if d.devices.is_empty() && !d.searching {
                    ui.add_space(24.0);
                    ui.vertical_centered(|ui| {
                        ui.label(RichText::new("No se encontraron dispositivos").font(theme::font_strong()).color(c::TEXT));
                        widgets::muted(ui, "Comprueba que el equipo está en la misma subred y que ONVIF está activado.");
                    });
                }
                egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    for dev in &d.devices {
                        let (rc, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 60.0), Sense::hover());
                        // Las filas nuevas entran con un fundido.
                        let opacity = ui.opacity();
                        ui.set_opacity(opacity * anim::appear(ui.ctx(), idn(("disc-in", &dev.ip)), anim::SLOW));
                        let h = anim::toggle(ui.ctx(), idn(("disc-h", &dev.ip)), resp.hovered(), anim::INSTANT);
                        if h > 0.0 {
                            ui.painter().rect_filled(rc, 0.0, c::ACTIVE.gamma_multiply(h));
                        }
                        resp.on_hover_text(&dev.extra);
                        ui.painter().hline(rc.x_range(), rc.max.y, Stroke::new(1.0, c::B_SUBTLE));
                        let y1 = rc.min.y + 20.0; // primera línea
                        let y2 = rc.min.y + 42.0; // detalle
                        icons::paint(ui.painter(), if dev.category == Category::Nvr { Icon::Drive } else { Icon::Camera }, Pos2::new(rc.min.x + 20.0, rc.center().y), 16.0, c::TEXT2);
                        // Nombre truncado + distintivo + IP en la misma línea; el resto del ancho es para el nombre.
                        let name_w = (rc.width() - 40.0 - 120.0 - 100.0 - 190.0).max(120.0);
                        let name_g = crate::live::truncated(ui.painter(), &dev.name, theme::font_strong(), c::TEXT, name_w);
                        let name_end = rc.min.x + 40.0 + name_g.size().x;
                        ui.painter().galley(Pos2::new(rc.min.x + 40.0, y1 - name_g.size().y / 2.0), name_g, c::TEXT);
                        let (badge, col) = if dev.category == Category::Nvr { ("NVR / DVR", c::NVR) } else { ("Cámara", c::TEXT2) };
                        let bx = name_end + 10.0;
                        let g = ui.painter().layout_no_wrap(badge.into(), theme::font_mono_small(), col);
                        let br = Rect::from_min_size(Pos2::new(bx, y1 - 10.0), Vec2::new(g.size().x + 12.0, 20.0));
                        ui.painter().rect_filled(br, r::SM, if dev.category == Category::Nvr { c::tint(c::NVR, 14) } else { c::ACTIVE });
                        ui.painter().galley(Pos2::new(br.min.x + 6.0, br.center().y - g.size().y / 2.0), g, col);
                        ui.painter().text(Pos2::new(br.max.x + 12.0, y1), Align2::LEFT_CENTER, format!("{} : {}", dev.ip, dev.port), theme::font_mono(), c::TEXT);
                        // Detalle: fabricante · puertos · web · MAC (o «Consultando…» mientras llega).
                        let pending = d.pending.contains(&dev.ip);
                        match dev.info.as_ref().filter(|_| !pending) {
                            None => {
                                widgets::paint_spinner(ui, Pos2::new(rc.min.x + 46.0, y2), 12.0, c::CONNECTING);
                                ui.painter().text(Pos2::new(rc.min.x + 58.0, y2), Align2::LEFT_CENTER, "Identificando equipo…", theme::font_small(), c::CONNECTING);
                            }
                            Some(i) => {
                                let mut parts: Vec<String> = vec![];
                                if !i.manufacturer.is_empty() {
                                    parts.push(i.manufacturer.clone());
                                }
                                if !i.model.is_empty() {
                                    parts.push(i.model.clone());
                                }
                                if !i.ports.is_empty() {
                                    parts.push(format!("puertos {}", i.ports.iter().map(|p| p.to_string()).collect::<Vec<_>>().join(", ")));
                                }
                                if !i.web_title.is_empty() {
                                    parts.push(format!("web «{}»", i.web_title));
                                }
                                if !i.firmware.is_empty() {
                                    parts.push(format!("fw {}", i.firmware));
                                }
                                if !i.serial.is_empty() {
                                    parts.push(format!("S/N {}", i.serial));
                                }
                                if !i.mac.is_empty() {
                                    parts.push(i.mac.clone());
                                }
                                if i.notes.iter().any(|n| n.contains("rechazó")) {
                                    parts.push("⚠ usuario o contraseña rechazados".to_string());
                                }
                                let text = if parts.is_empty() { "Sin datos adicionales (ni ONVIF ni puertos abiertos)".to_string() } else { parts.join(" · ") };
                                let max_w = rc.width() - 40.0 - 120.0;
                                let g = crate::live::truncated(ui.painter(), &text, theme::font_small(), c::TEXT2, max_w);
                                let detail_rect = Rect::from_min_size(Pos2::new(rc.min.x + 40.0, y2 - 8.0), Vec2::new(max_w, 16.0));
                                ui.painter().galley(Pos2::new(rc.min.x + 40.0, y2 - g.size().y / 2.0), g, c::TEXT2);
                                // El texto completo, al pasar el ratón por la línea de detalle.
                                ui.interact(detail_rect, idn(("disc-detail", &dev.ip)), Sense::hover()).on_hover_text(text);
                            }
                        }
                        let added = existing.iter().any(|h| *h == dev.ip);
                        let action = Rect::from_center_size(Pos2::new(rc.max.x - 52.0, rc.center().y), Vec2::new(88.0, 22.0));
                        if added {
                            icons::paint(ui.painter(), Icon::Check, Pos2::new(action.min.x + 8.0, rc.center().y), 12.0, c::LIVE);
                            ui.painter().text(Pos2::new(action.min.x + 20.0, rc.center().y), Align2::LEFT_CENTER, "Ya añadido", theme::font_small(), c::LIVE);
                        } else {
                            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(action));
                            if widgets::small(&mut child, None, "Añadir").clicked() {
                                pick = Some(dev.clone());
                            }
                        }
                        ui.set_opacity(opacity);
                    }
                });
            });
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            open = false;
        }
        if probe_creds {
            self.probe_discovered();
        }
        if rescan {
            self.start_discovery();
            return;
        }
        if let Some(dev) = pick {
            self.discovery = None;
            let host = Host::new(dev.name.clone(), dev.brand, dev.ip.clone(), dev.port.clone());
            self.open_host_form(Some(host), true);
        } else if !open {
            self.discovery = None;
        }
    }

    pub fn window_frame_pub(ctx: &egui::Context) -> egui::Frame {
        egui::Frame::new()
            .fill(c::OVERLAY)
            .stroke(Stroke::new(1.0, c::B_DEFAULT))
            .corner_radius(r::XL)
            .shadow(ctx.global_style().visuals.window_shadow)
            .inner_margin(egui::Margin::same(16))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_info_lists_known_data_without_the_password() {
        let mut h = Host::new("NVR", Brand::Dahua, "10.0.0.2", "554");
        h.username = "admin".into();
        h.password = "secreta".into();
        h.info = Some(crate::deviceinfo::DeviceInfo { serial: "ABC123".into(), ..Default::default() });
        let fields = host_fields(&h);
        assert!(fields.contains(&("N.º de serie", "ABC123".into())));
        assert!(fields.iter().all(|(l, v)| *l != "Modelo" && !v.contains("secreta")));
    }

    #[test]
    fn a_host_can_be_added_by_serial_alone() {
        assert_eq!(validate_p2p("NVR", &normalize_serial(" ab01234-paj00000 ")), [None, None, None]);
        assert!(validate_p2p("NVR", "ABC")[1].is_some());
        assert!(validate_p2p("NVR", "AB01234PAJ0/..00")[1].is_some());

        let mut typed = Host::new(" Finca ", Brand::Onvif, "", "");
        typed.p2p = true;
        typed.username = "admin".into();
        typed.password = "p".into();
        // La información de otro equipo no se arrastra.
        let stale = crate::deviceinfo::DeviceInfo { serial: "ZZ99999PAJ99999".into(), model: "otro".into(), ..Default::default() };
        let h = form_host(&typed, "", "ab01234paj00000", "", Some(&stale));
        assert_eq!((h.name.as_str(), h.brand), ("Finca", Brand::Dahua));
        assert_eq!(h.via_serial(), Some("AB01234PAJ00000"));
        assert!(h.info.as_ref().unwrap().model.is_empty());
        assert_eq!(h.address(), "P2P · AB01234PAJ00000");
        assert!(h.rtsp_url(&Channel::new("c", 1), Quality::Sub).starts_with("dahuap2p://admin:p@AB01234PAJ00000/cam/"));
    }

    #[test]
    fn form_validation() {
        assert_eq!(validate("NVR", "192.168.1.40", ""), [None, None, None]);
        assert_eq!(validate(" ", "192.168.1.40", "554")[0], Some("Introduce un nombre"));
        assert_eq!(validate("a", "192.168.1.999", "")[1], Some("IP o host no válido"));
        assert_eq!(validate("a", "cam.local", "8000"), [None, None, None]);
        assert_eq!(validate("a", "http://x", "")[1], Some("IP o host no válido"));
        assert_eq!(validate("a", "1.2.3.4", "70000")[2], Some("Puerto entre 1 y 65535"));
        assert_eq!(validate("a", "1.2.3.4", "0")[2], Some("Puerto entre 1 y 65535"));
    }
}
