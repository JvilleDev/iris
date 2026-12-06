//! Consumo del programa, contando los procesos que lanza (los ffmpeg): CPU, memoria y, donde el
//! sistema lo dice por proceso (macOS), GPU.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System};

const EVERY: Duration = Duration::from_secs(2);

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Usage {
    /// % de todo el procesador (100 = todos los núcleos ocupados).
    pub cpu: f32,
    /// Bytes en total; en macOS, la misma «memoria» que muestra Monitor de Actividad.
    pub ram: u64,
    /// % del tiempo de GPU; `None` si el sistema no lo da.
    pub gpu: Option<f32>,
}

impl Usage {
    pub fn label(&self) -> String {
        let mb = self.ram as f64 / (1024.0 * 1024.0);
        let ram = if mb >= 1024.0 { format!("{:.1} GB", mb / 1024.0) } else { format!("{mb:.0} MB") };
        let gpu = self.gpu.map(|g| format!(" · GPU {g:.0}%")).unwrap_or_default();
        format!("CPU {:.0}% · RAM {ram}{gpu}", self.cpu)
    }
}

/// Memoria propia de un proceso. Los «residentes» (`fallback`) cuentan en cada ffmpeg las
/// bibliotecas que todos comparten, y sumados salen muy por encima de lo que de verdad ocupan.
#[cfg(target_os = "macos")]
fn memory(pid: u32, fallback: u64) -> u64 {
    let mut info = std::mem::MaybeUninit::<libc::rusage_info_v2>::zeroed();
    // SAFETY: el búfer es del tamaño que pide `RUSAGE_INFO_V2`.
    let ok = unsafe { libc::proc_pid_rusage(pid as i32, libc::RUSAGE_INFO_V2, info.as_mut_ptr().cast()) } == 0;
    // SAFETY: inicializado a ceros y, si fue bien, rellenado por el sistema.
    if ok { unsafe { info.assume_init() }.ri_phys_footprint } else { fallback }
}

#[cfg(not(target_os = "macos"))]
fn memory(_pid: u32, fallback: u64) -> u64 {
    fallback
}

/// Última memoria propia de los procesos hijos, compartida con el vigilante de video.
fn process_memories() -> &'static Mutex<HashMap<u32, u64>> {
    static MEMORIES: OnceLock<Mutex<HashMap<u32, u64>>> = OnceLock::new();
    MEMORIES.get_or_init(|| Mutex::new(HashMap::new()))
}

pub fn process_memory(pid: u32) -> Option<u64> {
    process_memories().lock().unwrap().get(&pid).copied()
}

pub struct Monitor(Arc<Mutex<Option<Usage>>>);

impl Monitor {
    pub fn spawn(ctx: eframe::egui::Context) -> Self {
        let latest = Arc::new(Mutex::new(None));
        let out = latest.clone();
        std::thread::spawn(move || {
            let Ok(mut system) = System::new() else { return };
            let own = std::process::id();
            let cores = std::thread::available_parallelism().map_or(1, |n| n.get()) as f32;
            let mut previous: Option<(Instant, HashMap<u32, u64>)> = None;
            // La primera lectura de CPU no vale: hace falta otra contra la que comparar.
            let mut primed = false;
            loop {
                system.refresh_processes_specifics(ProcessesToUpdate::All, true, ProcessRefreshKind::nothing().with_cpu().with_memory());
                let parents: HashMap<u32, u32> = system.processes().iter().filter_map(|(pid, p)| Some((pid.as_u32(), p.parent()?.as_u32()))).collect();
                let ours = family(own, &parents);
                let memories: HashMap<u32, u64> = system.processes().iter().filter(|(pid, _)| ours.contains(&pid.as_u32())).map(|(pid, p)| (pid.as_u32(), memory(pid.as_u32(), p.memory()))).collect();
                let (cpu, ram) = system.processes().iter().filter(|(pid, _)| ours.contains(&pid.as_u32())).fold((0.0, 0), |(c, m), (pid, p)| (c + p.cpu_usage(), m + memories.get(&pid.as_u32()).copied().unwrap_or(0)));
                *process_memories().lock().unwrap() = memories;
                let now = Instant::now();
                let times = gpu_times(&ours);
                let gpu = previous.as_ref().zip(times.as_ref()).map(|((at, before), after)| gpu_percent(before, after, now - *at));
                previous = times.map(|t| (now, t));
                if primed {
                    *out.lock().unwrap() = Some(Usage { cpu: cpu / cores, ram, gpu });
                    ctx.request_repaint();
                }
                primed = true;
                std::thread::sleep(EVERY);
            }
        });
        Self(latest)
    }

    pub fn latest(&self) -> Option<Usage> {
        *self.0.lock().unwrap()
    }
}

/// `root` y todos sus descendientes.
fn family(root: u32, parents: &HashMap<u32, u32>) -> HashSet<u32> {
    let mut ours = HashSet::from([root]);
    loop {
        let before = ours.len();
        let children: Vec<u32> = parents.iter().filter(|(_, parent)| ours.contains(parent)).map(|(pid, _)| *pid).collect();
        ours.extend(children);
        if ours.len() == before {
            return ours;
        }
    }
}

/// Nanosegundos de GPU gastados por cada uno de `pids`, según el registro de E/S de macOS.
fn gpu_times(pids: &HashSet<u32>) -> Option<HashMap<u32, u64>> {
    if !cfg!(target_os = "macos") {
        return None;
    }
    let out = std::process::Command::new("/usr/sbin/ioreg").args(["-r", "-c", "AGXDeviceUserClient", "-w", "0"]).output().ok()?;
    let times = parse_gpu_times(&String::from_utf8_lossy(&out.stdout), pids);
    (!times.is_empty()).then_some(times)
}

/// Cada cliente de la GPU lista su `AppUsage` y después quién lo creó (`pid N, nombre`).
fn parse_gpu_times(text: &str, pids: &HashSet<u32>) -> HashMap<u32, u64> {
    let mut times = HashMap::new();
    let mut spent: Option<u64> = None;
    for line in text.lines() {
        if line.contains("\"AppUsage\"") {
            spent = Some(line.split("\"accumulatedGPUTime\"=").skip(1).filter_map(|s| s.split(|c: char| !c.is_ascii_digit()).next()?.parse::<u64>().ok()).sum());
        } else if let Some((_, creator)) = line.split_once("\"IOUserClientCreator\" = \"pid ") {
            let pid = creator.split(',').next().and_then(|p| p.parse::<u32>().ok());
            if let (Some(pid), Some(ns)) = (pid.filter(|p| pids.contains(p)), spent.take()) {
                *times.entry(pid).or_insert(0) += ns;
            }
            spent = None;
        }
    }
    times
}

fn gpu_percent(before: &HashMap<u32, u64>, after: &HashMap<u32, u64>, elapsed: Duration) -> f32 {
    // Un proceso nuevo o un cliente que se cerró no cuentan en esta vuelta.
    let spent: u64 = after.iter().filter_map(|(pid, now)| Some(now.saturating_sub(*before.get(pid)?))).sum();
    (spent as f32 / elapsed.as_nanos().max(1) as f32 * 100.0).min(100.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_our_processes_count() {
        let parents = HashMap::from([(11, 10), (12, 11), (20, 1)]);
        assert_eq!(family(10, &parents), HashSet::from([10, 11, 12]));
    }

    #[test]
    fn gpu_time_is_read_per_process() {
        let text = r#"
      "AppUsage" = ({"API"="Metal","accumulatedGPUTime"=1000},{"API"="Metal","accumulatedGPUTime"=500})
      "IOUserClientCreator" = "pid 10, iris"
      "AppUsage" = ({"API"="Metal","accumulatedGPUTime"=9000})
      "IOUserClientCreator" = "pid 99, WindowServer"
"#;
        let times = parse_gpu_times(text, &HashSet::from([10]));
        assert_eq!(times, HashMap::from([(10, 1500)]));
        let later = HashMap::from([(10, 1500 + 100_000_000)]);
        assert_eq!(gpu_percent(&times, &later, Duration::from_secs(1)), 10.0);
    }

    #[test]
    fn the_label_skips_the_gpu_when_unknown() {
        let usage = Usage { cpu: 12.4, ram: 1536 * 1024 * 1024, gpu: None };
        assert_eq!(usage.label(), "CPU 12% · RAM 1.5 GB");
        assert_eq!(Usage { gpu: Some(7.0), ram: 300 * 1024 * 1024, ..usage }.label(), "CPU 12% · RAM 300 MB · GPU 7%");
    }

    #[test]
    fn the_own_memory_can_be_read() {
        assert!(memory(std::process::id(), 0) > 0 || !cfg!(target_os = "macos"));
    }
}
