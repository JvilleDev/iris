use crate::log::EventLog;
use crate::model::*;
use std::fs;
use std::path::{Path, PathBuf};
use uuid::Uuid;

/// Carpeta de la app dentro de `base`. La que se creó con el nombre anterior (MacStreamer) se
/// renombra la primera vez; si no se puede, se sigue usando para no perder nada.
pub fn app_dir(base: &Path) -> PathBuf {
    let (dir, old) = (base.join("Iris"), base.join("MacStreamer"));
    if !dir.exists() && old.is_dir() && fs::rename(&old, &dir).is_err() {
        return old;
    }
    dir
}

/// Donde viven hosts, layout e imágenes guardadas. `IRIS_DATA` lo sobrescribe (pruebas).
pub fn data_dir() -> PathBuf {
    let dir = match std::env::var_os("IRIS_DATA") {
        Some(p) => PathBuf::from(p),
        None => app_dir(&dirs::data_dir().unwrap_or_else(|| PathBuf::from("."))),
    };
    let _ = fs::create_dir_all(&dir);
    dir
}

pub struct Store {
    pub hosts: Vec<Host>,
    pub layout: GridLayout,
    pub views: Vec<SavedView>,
    dir: PathBuf,
    log: EventLog,
}

impl Store {
    pub fn load(log: EventLog) -> Self {
        Self::load_from(data_dir(), log)
    }

    pub fn load_from(dir: PathBuf, log: EventLog) -> Self {
        let hosts = fs::read(dir.join("hosts.json")).ok().and_then(|d| serde_json::from_slice(&d).ok()).unwrap_or_default();
        let mut layout: GridLayout = fs::read(dir.join("layout.json")).ok().and_then(|d| serde_json::from_slice(&d).ok()).unwrap_or_else(|| GridLayout::empty(3));
        layout.normalize();
        let views = fs::read(dir.join("views.json")).ok().and_then(|d| serde_json::from_slice(&d).ok()).unwrap_or_default();
        Self { hosts, layout, views, dir, log }
    }

    fn write<T: serde::Serialize>(&self, file: &str, value: &T) {
        let path = self.dir.join(file);
        let tmp = self.dir.join(format!("{file}.tmp"));
        let res = serde_json::to_vec_pretty(value)
            .map_err(|e| e.to_string())
            .and_then(|b| fs::write(&tmp, b).map_err(|e| e.to_string()))
            .and_then(|_| fs::rename(&tmp, &path).map_err(|e| e.to_string()));
        if let Err(e) = res {
            self.log.error(format!("No se pudo guardar {file}: {e}"));
        }
    }

    pub fn save(&self) {
        self.write("hosts.json", &self.hosts);
    }
    fn save_layout(&self) {
        self.write("layout.json", &self.layout);
    }

    pub fn all_channels(&self) -> Vec<ActiveChannel> {
        self.hosts
            .iter()
            .flat_map(|h| {
                h.channels.iter().map(move |c| ActiveChannel {
                    id: c.id,
                    host_id: h.id,
                    channel_number: c.channel_number,
                    quality: c.stream,
                    host_name: h.name.clone(),
                    host_addr: if h.via_serial().is_some() { h.address() } else { h.host.clone() },
                    channel_name: c.name.clone(),
                    sub_url: h.rtsp_url(c, Quality::Sub),
                    main_url: h.rtsp_url(c, Quality::Main),
                })
            })
            .collect()
    }

    /// Cambia la disposición conservando el orden de los canales: los que no caben pasan a
    /// otras páginas. La página visible sigue mostrando lo que encabezaba la anterior.
    pub fn set_layout(&mut self, kind: LayoutKind, size: usize) {
        let size = if kind == LayoutKind::Square { size.max(2) } else { 3 };
        if kind == self.layout.kind && size == self.layout.size {
            return;
        }
        let first = self.layout.page_offset();
        let used = self.layout.slots.iter().rposition(|s| s.is_some()).map_or(0, |i| i + 1);
        self.layout.size = size;
        self.layout.kind = kind;
        let per = self.layout.per_page();
        self.layout.slots.resize(used.div_ceil(per).max(1) * per, None);
        self.layout.page = first / per;
        self.layout.normalize();
        self.save_layout();
    }

    /// Muestra la página `target`; las demás páginas vacías desaparecen.
    pub fn set_page(&mut self, target: usize) {
        let per = self.layout.per_page();
        let target = target.min(self.layout.pages() - 1);
        let mut kept = Vec::with_capacity(self.layout.slots.len());
        let mut page = 0;
        for (i, chunk) in self.layout.slots.chunks(per).enumerate() {
            if i == target {
                page = kept.len() / per;
            }
            if i == target || chunk.iter().any(|s| s.is_some()) {
                kept.extend_from_slice(chunk);
            }
        }
        self.layout.slots = kept;
        self.layout.page = page;
        self.save_layout();
    }

    /// Va a una página vacía al final, creándola si la última tiene cámaras.
    pub fn add_page(&mut self) {
        let per = self.layout.per_page();
        if self.layout.slots.chunks(per).last().is_some_and(|c| c.iter().any(|s| s.is_some())) {
            self.layout.slots.resize(self.layout.slots.len() + per, None);
        }
        self.set_page(self.layout.pages() - 1);
    }

    pub fn clear_page(&mut self) {
        let (from, per) = (self.layout.page_offset(), self.layout.per_page());
        self.layout.slots.iter_mut().skip(from).take(per).for_each(|s| *s = None);
        self.save_layout();
    }

    pub fn clear_grid(&mut self) {
        self.layout.slots = vec![None; self.layout.per_page()];
        self.layout.page = 0;
        self.save_layout();
    }

    pub fn set_fit(&mut self, fit: FitMode) {
        self.layout.fit = fit;
        self.save_layout();
    }

    fn save_views(&self) {
        self.write("views.json", &self.views);
    }

    /// Guarda la rejilla actual como una vista nueva.
    pub fn add_view(&mut self, name: &str) {
        self.views.push(SavedView { id: Uuid::new_v4(), name: name.trim().to_string(), layout: self.layout.clone() });
        self.save_views();
    }

    /// Reemplaza lo guardado en la vista por la rejilla actual.
    pub fn update_view(&mut self, id: Uuid) {
        let Some(v) = self.views.iter_mut().find(|v| v.id == id) else { return };
        v.layout = self.layout.clone();
        self.save_views();
    }

    pub fn rename_view(&mut self, id: Uuid, name: &str) {
        let Some(v) = self.views.iter_mut().find(|v| v.id == id) else { return };
        v.name = name.trim().to_string();
        self.save_views();
    }

    pub fn remove_view(&mut self, id: Uuid) {
        self.views.retain(|v| v.id != id);
        self.save_views();
    }

    /// La rejilla que dejaría la vista: las cámaras que ya no existen quedan como celdas libres
    /// (la vista guardada no se toca, por si el canal vuelve a detectarse).
    pub fn view_layout(&self, id: Uuid) -> Option<GridLayout> {
        let mut layout = self.views.iter().find(|v| v.id == id)?.layout.clone();
        let known: std::collections::HashSet<Uuid> = self.hosts.iter().flat_map(|h| h.channels.iter().map(|c| c.id)).collect();
        for s in &mut layout.slots {
            *s = s.filter(|id| known.contains(id));
        }
        layout.normalize();
        Some(layout)
    }

    pub fn apply_view(&mut self, id: Uuid) {
        let Some(layout) = self.view_layout(id) else { return };
        self.layout = layout;
        self.save_layout();
    }

    /// Primera celda libre: de la página visible, si no de cualquiera, y si no en una página nueva.
    fn free_slot(&mut self) -> usize {
        let (from, per) = (self.layout.page_offset(), self.layout.per_page());
        let here = self.layout.page_slots().iter().position(|s| s.is_none()).map(|i| from + i);
        here.or_else(|| self.layout.slots.iter().position(|s| s.is_none())).unwrap_or_else(|| {
            let end = self.layout.slots.len();
            self.layout.slots.resize(end + per, None);
            end
        })
    }

    /// Coloca un canal que no esté en la rejilla y muestra su página.
    pub fn add_channel(&mut self, id: Uuid) {
        if self.layout.slots.contains(&Some(id)) {
            return;
        }
        let i = self.free_slot();
        self.layout.slots[i] = Some(id);
        self.set_page(i / self.layout.per_page());
    }

    /// Coloca el canal en `index`; si ya estaba en la rejilla, intercambia posiciones.
    pub fn place(&mut self, id: Uuid, index: usize) {
        if index >= self.layout.slots.len() {
            return;
        }
        match self.layout.slots.iter().position(|s| *s == Some(id)) {
            Some(cur) => self.layout.slots.swap(cur, index),
            None => self.layout.slots[index] = Some(id),
        }
        self.save_layout();
    }

    /// Añade a la rejilla los canales que falten sin mover los ya colocados. Con una sola
    /// página la agranda si hace falta (hasta 4×4); lo que aún no quepa va a páginas nuevas.
    pub fn place_all(&mut self, ids: &[Uuid]) {
        let missing: Vec<Uuid> = ids.iter().copied().filter(|id| !self.layout.slots.contains(&Some(*id))).collect();
        let needed = self.layout.slots.iter().flatten().count() + missing.len();
        if self.layout.pages() == 1 && needed > self.layout.per_page() {
            let size = (2..4).find(|n| n * n >= needed).unwrap_or(4);
            self.set_layout(LayoutKind::Square, size);
        }
        let mut first = None;
        for id in missing {
            let i = self.free_slot();
            self.layout.slots[i] = Some(id);
            first.get_or_insert(i);
        }
        if let Some(i) = first {
            self.set_page(i / self.layout.per_page());
        }
    }

    pub fn remove_from_grid(&mut self, id: Uuid) {
        let mut changed = false;
        for s in self.layout.slots.iter_mut().filter(|s| **s == Some(id)) {
            *s = None;
            changed = true;
        }
        if changed {
            self.save_layout();
        }
    }

    pub fn upsert_host(&mut self, host: Host) {
        match self.hosts.iter_mut().find(|h| h.id == host.id) {
            Some(slot) => *slot = host,
            None => self.hosts.push(host),
        }
        self.save();
    }

    pub fn remove_host(&mut self, id: Uuid) {
        if let Some(h) = self.hosts.iter().find(|h| h.id == id) {
            for c in h.channels.clone() {
                self.remove_from_grid(c.id);
            }
        }
        self.hosts.retain(|h| h.id != id);
        self.save();
    }

    pub fn remove_channel(&mut self, host_id: Uuid, ch: Uuid) {
        self.remove_from_grid(ch);
        if let Some(i) = self.hosts.iter().position(|h| h.id == host_id) {
            self.hosts[i].channels.retain(|c| c.id != ch);
            if self.hosts[i].channels.is_empty() {
                self.hosts.remove(i);
            }
        }
        self.save();
    }

    /// Pone nombre a un canal (solo en Iris, no en el equipo). Vacío: vuelve al
    /// genérico y la próxima detección recupera el del equipo.
    pub fn rename_channel(&mut self, host_id: Uuid, ch: Uuid, name: &str) {
        let Some(c) = self.hosts.iter_mut().find(|h| h.id == host_id).and_then(|h| h.channels.iter_mut().find(|c| c.id == ch)) else { return };
        let name = name.trim();
        c.renamed = !name.is_empty();
        c.name = if c.renamed { name.to_string() } else { format!("Canal {}", c.channel_number) };
        self.save();
    }

    /// Alterna todos los canales del host entre sub y main.
    pub fn toggle_quality(&mut self, host_id: Uuid) {
        if let Some(h) = self.hosts.iter_mut().find(|h| h.id == host_id) {
            let target = if h.channels.first().map(|c| c.stream) == Some(Quality::Sub) { Quality::Main } else { Quality::Sub };
            for c in &mut h.channels {
                c.stream = target;
            }
            self.save();
        }
    }

    /// Guarda la info consultada, sin perder lo que ya se sabía (p. ej. el n.º de serie
    /// con el que se activa P2P) si esta consulta no llega a redetectarlo: una
    /// respuesta parcial (o nula, lejos de la red del equipo) no borra datos previos.
    pub fn set_info(&mut self, host_id: Uuid, mut info: crate::deviceinfo::DeviceInfo) {
        if let Some(h) = self.hosts.iter_mut().find(|h| h.id == host_id) {
            if let Some(old) = h.info.clone() {
                info.fill_from(old, "Anterior");
            }
            h.info = if info.is_empty() { None } else { Some(info) };
            self.save();
        }
    }

    /// Reemplaza los canales de un host conservando el id (y la calidad) de los que
    /// mantienen su número, para no romper la rejilla al re-escanear.
    pub fn set_channels(&mut self, host_id: Uuid, channels: Vec<Channel>) {
        let Some(h) = self.hosts.iter_mut().find(|h| h.id == host_id) else { return };
        let old = std::mem::take(&mut h.channels);
        let merged: Vec<Channel> = channels
            .into_iter()
            .map(|mut c| {
                if let Some(o) = old.iter().find(|o| o.channel_number == c.channel_number) {
                    c.id = o.id;
                    c.stream = o.stream;
                    if o.renamed {
                        c.name = o.name.clone();
                        c.renamed = true;
                    }
                }
                c
            })
            .collect();
        let kept: std::collections::HashSet<Uuid> = merged.iter().map(|c| c.id).collect();
        let dropped: Vec<Uuid> = old.iter().map(|c| c.id).filter(|id| !kept.contains(id)).collect();
        h.channels = merged;
        for id in dropped {
            self.remove_from_grid(id);
        }
        self.save();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_old_app_folder_is_renamed_with_its_files() {
        let base = std::env::temp_dir().join(format!("iris-base-{}", Uuid::new_v4()));
        fs::create_dir_all(base.join("MacStreamer")).unwrap();
        fs::write(base.join("MacStreamer/hosts.json"), b"[]").unwrap();
        assert_eq!(app_dir(&base), base.join("Iris"));
        assert!(base.join("Iris/hosts.json").exists() && !base.join("MacStreamer").exists());
        assert_eq!(app_dir(&base), base.join("Iris"));
        let _ = fs::remove_dir_all(base);
    }

    #[test]
    fn set_info_keeps_serial_from_a_later_empty_or_partial_probe() {
        let dir = std::env::temp_dir().join(format!("ms-test-{}", Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let mut s = Store::load_from(dir, EventLog::default());
        let h = Host::new("NVR", Brand::Dahua, "10.0.0.5", "554");
        let id = h.id;
        s.upsert_host(h);

        s.set_info(id, crate::deviceinfo::DeviceInfo { serial: "AB01234PAJ00000".into(), model: "DHI-NVR".into(), ..Default::default() });
        assert_eq!(s.hosts[0].known_serial(), Some("AB01234PAJ00000"));

        // Lejos de su red: la nueva consulta no encuentra nada, pero no debe borrar lo anterior.
        s.set_info(id, crate::deviceinfo::DeviceInfo::default());
        assert_eq!(s.hosts[0].known_serial(), Some("AB01234PAJ00000"));
        assert_eq!(s.hosts[0].info.as_ref().unwrap().model, "DHI-NVR");

        // Una consulta parcial (solo el modelo) tampoco debe perder el serial ya conocido.
        s.set_info(id, crate::deviceinfo::DeviceInfo { model: "DHI-NVR5216".into(), ..Default::default() });
        assert_eq!(s.hosts[0].known_serial(), Some("AB01234PAJ00000"));
        assert_eq!(s.hosts[0].info.as_ref().unwrap().model, "DHI-NVR5216");
    }

    #[test]
    fn a_saved_view_brings_the_grid_back() {
        let dir = std::env::temp_dir().join(format!("ms-test-{}", Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let mut s = Store::load_from(dir.clone(), EventLog::default());
        let mut h = Host::new("NVR", Brand::Dahua, "10.0.0.5", "554");
        h.channels = vec![Channel::new("a", 1), Channel::new("b", 2)];
        let (a, b, host) = (h.channels[0].id, h.channels[1].id, h.id);
        s.upsert_host(h);
        s.set_layout(LayoutKind::OnePlusFive, 3);
        s.place(a, 0);
        s.place(b, 4);
        s.add_view(" Entradas ");
        let saved = s.layout.clone();
        s.clear_grid();
        s.set_layout(LayoutKind::Square, 2);

        // Se recuerda al reabrir y devuelve la misma disposición con cada cámara en su sitio.
        let mut s = Store::load_from(dir, EventLog::default());
        let view = s.views[0].id;
        assert_eq!(s.views[0].name, "Entradas");
        s.apply_view(view);
        assert_eq!(s.layout, saved);

        // Un canal borrado deja su celda libre.
        s.remove_channel(host, b);
        s.apply_view(view);
        assert_eq!(s.layout.slots.iter().flatten().copied().collect::<Vec<_>>(), [a]);

        s.update_view(view);
        assert_eq!(s.views[0].layout, s.layout);
        s.remove_view(view);
        assert!(s.views.is_empty());
    }

    #[test]
    fn grid_place_swap_and_resize() {
        let dir = std::env::temp_dir().join(format!("ms-test-{}", Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let mut s = Store::load_from(dir, EventLog::default());
        let (a, b) = (Uuid::new_v4(), Uuid::new_v4());
        s.place(a, 0);
        s.place(b, 1);
        s.place(a, 1); // swap
        assert_eq!(s.layout.slots[0], Some(b));
        assert_eq!(s.layout.slots[1], Some(a));
        s.set_layout(LayoutKind::Square, 4);
        assert_eq!(s.layout.slots.len(), 16);
        s.set_layout(LayoutKind::Square, 2);
        assert_eq!(s.layout.slots.len(), 4);
        s.set_layout(LayoutKind::OnePlusFive, 3);
        assert_eq!(s.layout.slots.len(), 6);
    }

    #[test]
    fn pages_keep_every_camera() {
        let dir = std::env::temp_dir().join(format!("ms-test-{}", Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let mut s = Store::load_from(dir.clone(), EventLog::default());
        s.set_layout(LayoutKind::Square, 4);
        let ids: Vec<Uuid> = (0..16).map(|_| Uuid::new_v4()).collect();
        s.place_all(&ids);
        s.set_layout(LayoutKind::Square, 3);
        assert_eq!((s.layout.pages(), s.layout.slots.len()), (2, 18));
        s.set_page(1);
        assert_eq!(s.layout.page_slots()[0], Some(ids[9]));
        // La página visible sigue a su primera cámara al cambiar de disposición.
        s.set_layout(LayoutKind::Square, 2);
        assert_eq!((s.layout.pages(), s.layout.page), (4, 2));
        s.set_layout(LayoutKind::Square, 4);
        assert_eq!((s.layout.pages(), s.layout.page), (1, 0));
        assert_eq!(s.layout.slots.iter().flatten().copied().collect::<Vec<_>>(), ids);
        // Una página nueva sin usar desaparece al salir de ella.
        s.add_page();
        assert_eq!((s.layout.pages(), s.layout.page), (2, 1));
        s.add_page();
        assert_eq!(s.layout.pages(), 2);
        s.set_page(0);
        assert_eq!(s.layout.pages(), 1);
        // Con la rejilla llena, añadir crea página y la muestra; se recuerda al reabrir.
        s.add_channel(Uuid::new_v4());
        assert_eq!((s.layout.pages(), s.layout.page), (2, 1));
        assert_eq!(Store::load_from(dir, EventLog::default()).layout, s.layout);
        s.clear_page();
        assert_eq!(s.layout.slots.iter().flatten().count(), 16);
        s.clear_grid();
        assert_eq!((s.layout.pages(), s.layout.slots.iter().flatten().count()), (1, 0));
    }

    #[test]
    fn place_all_grows_grid_and_keeps_positions() {
        let dir = std::env::temp_dir().join(format!("ms-test-{}", Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let mut s = Store::load_from(dir, EventLog::default());
        s.set_layout(LayoutKind::Square, 2);
        let ids: Vec<Uuid> = (0..18).map(|_| Uuid::new_v4()).collect();
        s.place(ids[1], 0);
        s.place_all(&ids[..6]);
        assert_eq!(s.layout.slots.len(), 9);
        assert_eq!(s.layout.slots[..3], [Some(ids[1]), Some(ids[0]), Some(ids[2])]);
        assert_eq!(s.layout.slots.iter().flatten().count(), 6);
        s.place_all(&ids);
        assert_eq!((s.layout.size, s.layout.pages()), (4, 2));
        assert_eq!(s.layout.slots.iter().flatten().count(), 18);
    }
}
