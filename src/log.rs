use std::sync::{Arc, Mutex};
use std::time::SystemTime;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Level {
    Info,
    Warning,
    Error,
}

#[derive(Clone, Debug)]
pub struct Event {
    pub level: Level,
    pub message: String,
    pub time: SystemTime,
}

/// Registro de eventos compartido entre hilos (máx. 100, como la versión Swift).
#[derive(Clone, Default)]
pub struct EventLog(Arc<Mutex<Vec<Event>>>);

impl EventLog {
    pub fn add(&self, level: Level, message: impl Into<String>) {
        let message = message.into();
        // `watch.sh` lo activa para ver los eventos en la terminal.
        if std::env::var_os("IRIS_LOG").is_some() {
            eprintln!("{} {level:?}: {message}", chrono::Local::now().format("%H:%M:%S"));
        }
        let mut v = self.0.lock().unwrap();
        v.push(Event { level, message, time: SystemTime::now() });
        if v.len() > 100 {
            let extra = v.len() - 100;
            v.drain(..extra);
        }
    }
    pub fn info(&self, m: impl Into<String>) {
        self.add(Level::Info, m)
    }
    pub fn warn(&self, m: impl Into<String>) {
        self.add(Level::Warning, m)
    }
    pub fn error(&self, m: impl Into<String>) {
        self.add(Level::Error, m)
    }
    pub fn snapshot(&self) -> Vec<Event> {
        self.0.lock().unwrap().clone()
    }
    pub fn len(&self) -> usize {
        self.0.lock().unwrap().len()
    }
    pub fn clear(&self) {
        self.0.lock().unwrap().clear();
    }
}
