//! Compartir la configuración: uno o varios hosts, con sus credenciales y serie P2P, en un
//! archivo `.iris`. Al abrirlo se enseña qué va a cambiar y no se toca nada sin confirmar.

use crate::app::{App, ToastKind};
use crate::icons::Icon;
use crate::model::{Channel, Host};
use crate::theme::{self, c};
use crate::widgets;
use eframe::egui::{self, RichText};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::Path;
use uuid::Uuid;

pub const EXTENSION: &str = "iris";
const VERSION: u32 = 1;
/// Cientos de hosts caben de sobra; más que esto no es una configuración.
const MAX_BYTES: u64 = 4 * 1024 * 1024;

#[derive(Serialize, Deserialize)]
struct File {
    iris: u32,
    hosts: Vec<Host>,
}

pub fn encode(hosts: &[Host]) -> Vec<u8> {
    serde_json::to_vec_pretty(&File { iris: VERSION, hosts: hosts.to_vec() }).unwrap_or_default()
}

pub fn decode(bytes: &[u8]) -> Result<Vec<Host>, String> {
    const NOT_OURS: &str = "No es un archivo de configuración de Iris, o está dañado";
    let value: serde_json::Value = serde_json::from_slice(bytes).map_err(|_| NOT_OURS)?;
    let version = value.get("iris").and_then(|v| v.as_u64()).ok_or(NOT_OURS)?;
    if version > u64::from(VERSION) {
        return Err("El archivo es de una versión más nueva de Iris: actualiza la app".into());
    }
    let file: File = serde_json::from_value(value).map_err(|_| NOT_OURS)?;
    if file.hosts.is_empty() {
        return Err("El archivo no trae ningún host".into());
    }
    Ok(file.hosts)
}

pub fn read(path: &Path) -> Result<Vec<Host>, String> {
    let size = std::fs::metadata(path).map_err(|e| format!("No se pudo leer el archivo: {e}"))?.len();
    if size > MAX_BYTES {
        return Err("El archivo es demasiado grande para ser una configuración de Iris".into());
    }
    decode(&std::fs::read(path).map_err(|e| format!("No se pudo leer el archivo: {e}"))?)
}

#[derive(Debug, PartialEq)]
pub enum Change {
    New,
    /// Ya existe: nombre que tiene aquí y qué cambiaría.
    Update(String, Vec<&'static str>),
    Same,
}

#[derive(Debug)]
pub struct Item {
    /// El host tal como quedaría guardado.
    pub host: Host,
    pub change: Change,
}

/// El mismo equipo: mismo registro, mismo número de serie o, sin serie con que comparar, la misma
/// dirección y usuario (dos redes distintas repiten IP, así que la serie manda).
fn same_device(a: &Host, b: &Host) -> bool {
    if a.id == b.id {
        return true;
    }
    match (a.known_serial(), b.known_serial()) {
        (Some(x), Some(y)) => x.eq_ignore_ascii_case(y),
        _ => !a.p2p && !b.p2p && !a.host.is_empty() && a.host.eq_ignore_ascii_case(&b.host) && a.port == b.port && a.username == b.username,
    }
}

fn same_channel(a: &Channel, b: &Channel) -> bool {
    a.channel_number == b.channel_number && a.path == b.path
}

/// Lo importado manda, pero sin perder lo que solo se sabe aquí: los ids de canal (rejilla y
/// vistas), los nombres puestos a mano, los canales que el archivo no trae y los datos vacíos.
fn merge(local: &Host, incoming: &Host) -> Host {
    let mut host = incoming.clone();
    host.id = local.id;
    if host.username.is_empty() {
        host.username = local.username.clone();
    }
    if host.password.is_empty() {
        host.password = local.password.clone();
    }
    if host.known_serial().is_none() && (host.info.is_none() || local.known_serial().is_some()) {
        host.info = local.info.clone();
    }
    for ch in &mut host.channels {
        if let Some(mine) = local.channels.iter().find(|m| same_channel(m, ch)) {
            ch.id = mine.id;
            if mine.renamed && !ch.renamed {
                ch.name = mine.name.clone();
                ch.renamed = true;
            }
        }
    }
    let extra: Vec<Channel> = local.channels.iter().filter(|m| !host.channels.iter().any(|ch| same_channel(m, ch))).cloned().collect();
    host.channels.extend(extra);
    host.channels.sort_by_key(|ch| ch.channel_number);
    host
}

fn differences(local: &Host, merged: &Host) -> Vec<&'static str> {
    let mut out = vec![];
    if local.name != merged.name {
        out.push("nombre");
    }
    let serial = |h: &Host| h.known_serial().map(str::to_uppercase);
    if (&local.host, &local.port, local.brand, local.p2p, serial(local)) != (&merged.host, &merged.port, merged.brand, merged.p2p, serial(merged)) {
        out.push("conexión");
    }
    if (&local.username, &local.password) != (&merged.username, &merged.password) {
        out.push("credenciales");
    }
    if local.channels != merged.channels {
        out.push("canales");
    }
    out
}

/// Qué pasaría al importar `incoming` sobre `existing`.
pub fn plan(existing: &[Host], incoming: &[Host]) -> Vec<Item> {
    let mut known: Vec<Host> = existing.to_vec();
    incoming
        .iter()
        .map(|new| {
            if let Some(i) = known.iter().position(|k| same_device(k, new)) {
                let host = merge(&known[i], new);
                let changes = differences(&known[i], &host);
                let change = if changes.is_empty() { Change::Same } else { Change::Update(known[i].name.clone(), changes) };
                known[i] = host.clone();
                Item { host, change }
            } else {
                let mut host = new.clone();
                // Un archivo retocado a mano puede repetir ids de canales de otro equipo.
                let mut used: HashSet<Uuid> = known.iter().flat_map(|k| k.channels.iter().map(|ch| ch.id)).collect();
                for ch in &mut host.channels {
                    if !used.insert(ch.id) {
                        ch.id = Uuid::new_v4();
                        used.insert(ch.id);
                    }
                }
                known.push(host.clone());
                Item { host, change: Change::New }
            }
        })
        .collect()
}

/// Nombre propuesto para el archivo.
fn file_name(hosts: &[Host]) -> String {
    let base = match hosts {
        [one] => one.name.chars().map(|c| if c.is_alphanumeric() || " -_".contains(c) { c } else { '-' }).collect::<String>().trim().to_string(),
        _ => format!("Iris - {} hosts", hosts.len()),
    };
    format!("{}.{EXTENSION}", if base.is_empty() { "Iris" } else { &base })
}

/// Hosts de un archivo abierto, pendientes de confirmar.
pub struct Import {
    source: String,
    incoming: Vec<(Host, bool)>,
}

impl App {
    /// Abre un `.iris`: solo prepara la confirmación.
    pub fn open_config(&mut self, path: &Path) {
        let source = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        match read(path) {
            Ok(hosts) => {
                self.log.info(format!("{source}: {} hosts por confirmar", hosts.len()));
                let incoming = hosts.into_iter().map(|h| (h, true));
                match &mut self.importing {
                    // Varios archivos a la vez se confirman juntos.
                    Some(open) => open.incoming.extend(incoming),
                    None => self.importing = Some(Import { source, incoming: incoming.collect() }),
                }
            }
            Err(e) => {
                self.log.error(format!("{source}: {e}"));
                self.toast(ToastKind::Error, e, true);
            }
        }
    }

    pub fn pick_config(&mut self) {
        if let Some(path) = rfd::FileDialog::new().set_title("Importar configuración").add_filter("Configuración de Iris", &[EXTENSION]).pick_file() {
            self.open_config(&path);
        }
    }

    pub fn export_modal(&mut self, ctx: &egui::Context) {
        let Some(mut selected) = self.exporting.take() else { return };
        let (mut save, mut cancel) = (false, false);
        let modal = Self::modal(ctx, "export-config").show(ctx, |ui| {
            ui.set_width(420.0);
            ui.label(RichText::new("Compartir configuración").font(theme::font_title()).color(c::TEXT));
            ui.add_space(8.0);
            egui::ScrollArea::vertical().max_height(280.0).show(ui, |ui| {
                for host in &self.store.hosts {
                    let mut on = selected.contains(&host.id);
                    if ui.checkbox(&mut on, format!("{} · {} canales", host.name, host.channels.len())).changed() {
                        if on {
                            selected.insert(host.id);
                        } else {
                            selected.remove(&host.id);
                        }
                    }
                }
            });
            ui.add_space(8.0);
            ui.label(RichText::new("El archivo lleva los usuarios, las contraseñas y los números de serie P2P sin cifrar: quien lo tenga puede ver las cámaras.").font(theme::font_small()).color(c::WARNING));
            ui.add_space(12.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.add_enabled_ui(!selected.is_empty(), |ui| {
                    save = widgets::button(ui, widgets::Kind::Primary, Some(Icon::Share), "Guardar archivo…", 32.0).clicked();
                });
                cancel = widgets::button(ui, widgets::Kind::Ghost, None, "Cancelar", 32.0).clicked();
            });
        });
        cancel |= modal.should_close();
        if save {
            let hosts: Vec<Host> = self.store.hosts.iter().filter(|h| selected.contains(&h.id)).cloned().collect();
            let target = rfd::FileDialog::new().set_title("Guardar configuración").add_filter("Configuración de Iris", &[EXTENSION]).set_file_name(file_name(&hosts)).save_file();
            // Cancelar el diálogo del sistema vuelve a la selección.
            let Some(path) = target else {
                self.exporting = Some(selected);
                return;
            };
            match write_private(&path, &encode(&hosts)) {
                Ok(()) => {
                    self.toast(ToastKind::Success, format!("Configuración guardada ({} hosts)", hosts.len()), false);
                    crate::export::reveal(&path);
                }
                Err(e) => self.toast(ToastKind::Error, format!("No se pudo guardar: {e}"), false),
            }
        } else if !cancel {
            self.exporting = Some(selected);
        }
    }

    pub fn import_modal(&mut self, ctx: &egui::Context) {
        let Some(mut import) = self.importing.take() else { return };
        let incoming: Vec<Host> = import.incoming.iter().map(|(h, _)| h.clone()).collect();
        let items = plan(&self.store.hosts, &incoming);
        let (mut confirm, mut cancel) = (false, false);
        let modal = Self::modal(ctx, "import-config").show(ctx, |ui| {
            ui.set_width(480.0);
            ui.label(RichText::new("Importar configuración").font(theme::font_title()).color(c::TEXT));
            widgets::muted(ui, import.source.clone());
            ui.add_space(8.0);
            egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                for (item, (_, on)) in items.iter().zip(&mut import.incoming) {
                    let h = &item.host;
                    let (what, color) = match &item.change {
                        Change::New => ("Se añade".to_string(), c::LIVE),
                        Change::Update(name, changes) => (format!("Actualiza «{name}»: {}", changes.join(", ")), c::WARNING),
                        Change::Same => ("Ya lo tienes igual".to_string(), c::TEXT2),
                    };
                    ui.add_enabled_ui(item.change != Change::Same, |ui| {
                        let mut checked = *on && item.change != Change::Same;
                        if ui.checkbox(&mut checked, RichText::new(&h.name).font(theme::font_strong())).changed() {
                            *on = checked;
                        }
                    });
                    ui.indent(("import", h.id), |ui| {
                        let user = if h.username.is_empty() { "sin usuario".to_string() } else { format!("usuario {}", h.username) };
                        let password = if h.password.is_empty() { "sin contraseña" } else { "con contraseña" };
                        ui.label(RichText::new(format!("{} · {user} · {password}", h.address())).font(theme::font_mono_small()).color(c::TEXT2));
                        let names: Vec<&str> = h.channels.iter().map(|ch| ch.name.as_str()).collect();
                        ui.add(egui::Label::new(RichText::new(format!("{} canales: {}", names.len(), names.join(", "))).font(theme::font_small()).color(c::TEXT2)).truncate());
                        ui.label(RichText::new(what).font(theme::font_small()).color(color));
                    });
                    ui.add_space(8.0);
                }
            });
            ui.add_space(8.0);
            let chosen = chosen(&items, &import);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.add_enabled_ui(chosen > 0, |ui| {
                    let label = if chosen == 1 { "Importar 1 host".to_string() } else { format!("Importar {chosen} hosts") };
                    confirm = widgets::button(ui, widgets::Kind::Primary, None, &label, 32.0).clicked();
                });
                cancel = widgets::button(ui, widgets::Kind::Secondary, None, "Cancelar", 32.0).clicked();
            });
        });
        cancel |= modal.should_close();
        if confirm {
            // Se vuelve a planear solo con lo marcado: dos entradas del mismo equipo se encadenan.
            let marked: Vec<Host> = import.incoming.iter().filter(|(_, on)| *on).map(|(h, _)| h.clone()).collect();
            let hosts: Vec<Host> = plan(&self.store.hosts, &marked).into_iter().filter(|i| i.change != Change::Same).map(|i| i.host).collect();
            let n = hosts.len();
            for host in hosts {
                // Los flujos abiertos se relanzan con las credenciales nuevas.
                self.retry.extend(host.channels.iter().map(|ch| ch.id));
                self.store.upsert_host(host);
            }
            self.log.info(format!("{}: {n} hosts importados", import.source));
            self.toast(ToastKind::Success, if n == 1 { "1 host importado".to_string() } else { format!("{n} hosts importados") }, false);
        } else if !cancel {
            self.importing = Some(import);
        }
    }
}

fn chosen(items: &[Item], import: &Import) -> usize {
    items.iter().zip(&import.incoming).filter(|(item, (_, on))| *on && item.change != Change::Same).count()
}

/// El archivo lleva contraseñas: en Unix solo lo lee su dueño.
fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    std::fs::write(path, bytes)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::deviceinfo::DeviceInfo;
    use crate::model::Brand;

    fn nvr(name: &str, serial: &str) -> Host {
        let mut h = Host::new(name, Brand::Dahua, "192.168.1.108", "554");
        h.username = "admin".into();
        h.password = "clave".into();
        h.channels = vec![Channel::new("Entrada", 1), Channel::new("Patio", 2)];
        if !serial.is_empty() {
            h.info = Some(DeviceInfo { serial: serial.into(), ..Default::default() });
            h.p2p = true;
            h.host = String::new();
        }
        h
    }

    #[test]
    fn a_shared_file_carries_credentials_and_serial() {
        let hosts = vec![nvr("Casa", "ABC123")];
        let back = decode(&encode(&hosts)).unwrap();
        assert_eq!(back, hosts);
        assert_eq!((back[0].password.as_str(), back[0].via_serial()), ("clave", Some("ABC123")));
        assert!(decode(b"{}").is_err());
        assert!(decode(b"hola").is_err());
        assert!(decode(br#"{"iris":99,"hosts":[]}"#).unwrap_err().contains("más nueva"));
        assert!(decode(br#"{"iris":1,"hosts":[]}"#).is_err());
    }

    #[test]
    fn importing_twice_changes_nothing() {
        let file = vec![nvr("Casa", "ABC123")];
        assert_eq!(plan(&[], &file)[0].change, Change::New);
        assert_eq!(plan(&file, &file)[0].change, Change::Same);
    }

    #[test]
    fn updating_keeps_channel_ids_and_local_names() {
        let mut mine = nvr("Mi casa", "ABC123");
        mine.channels[0].name = "Portón".into();
        mine.channels[0].renamed = true;
        mine.channels.push(Channel::new("Solo aquí", 3));
        let mut theirs = nvr("Casa", "abc123");
        theirs.password = "nueva".into();

        let item = plan(std::slice::from_ref(&mine), &[theirs]).remove(0);
        assert_eq!(item.change, Change::Update("Mi casa".into(), vec!["nombre", "credenciales"]));
        assert_eq!(item.host.id, mine.id);
        assert_eq!(item.host.password, "nueva");
        assert_eq!(item.host.channels.iter().map(|c| c.id).collect::<Vec<_>>(), mine.channels.iter().map(|c| c.id).collect::<Vec<_>>());
        assert_eq!(item.host.channels[0].name, "Portón");
        assert_eq!(item.host.channels.len(), 3);
    }

    #[test]
    fn another_device_on_the_same_address_is_not_overwritten() {
        let direct = |serial: &str| {
            let mut h = nvr("NVR", serial);
            h.p2p = false;
            h.host = "192.168.1.108".into();
            h
        };
        assert_eq!(plan(&[direct("AAA")], &[direct("BBB")])[0].change, Change::New);
        assert_ne!(plan(&[direct("")], &[direct("")])[0].change, Change::New);
    }

    #[test]
    fn repeated_channel_ids_from_another_device_are_replaced() {
        let mine = nvr("Casa", "AAA");
        let mut other = mine.clone();
        other.id = Uuid::new_v4();
        other.info = Some(DeviceInfo { serial: "BBB".into(), ..Default::default() });
        let item = plan(std::slice::from_ref(&mine), &[other]).remove(0);
        assert_eq!(item.change, Change::New);
        assert!(item.host.channels.iter().all(|c| mine.channels.iter().all(|m| m.id != c.id)));
    }

    #[test]
    fn the_file_is_named_after_its_content() {
        assert_eq!(file_name(&[nvr("Casa / Patio", "")]), "Casa - Patio.iris");
        assert_eq!(file_name(&[nvr("a", ""), nvr("b", "")]), "Iris - 2 hosts.iris");
    }
}
