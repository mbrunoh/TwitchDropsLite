//! Log: arquivo app.log com rotação (1 MB × 3) + anel das últimas 500 linhas para a aba Log.

use std::collections::VecDeque;
use std::fs::{File, OpenOptions};
use std::io::Write as _;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

const RING: usize = 500;
const BACKUPS: u32 = 3;
pub const MAX_BYTES: u64 = 1_000_000;

/// SYSTEMTIME do Windows (mesmo layout).
#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
pub struct Stamp {
    pub year: u16,
    pub month: u16,
    pub day_of_week: u16,
    pub day: u16,
    pub hour: u16,
    pub minute: u16,
    pub second: u16,
    pub millis: u16,
}

#[link(name = "kernel32")]
extern "system" {
    fn GetLocalTime(st: *mut Stamp);
    fn GetSystemTime(st: *mut Stamp);
}

pub fn local_now() -> Stamp {
    let mut s = Stamp::default();
    // SAFETY: Stamp tem o layout de SYSTEMTIME.
    unsafe { GetLocalTime(&mut s) };
    s
}

pub fn utc_now() -> Stamp {
    let mut s = Stamp::default();
    // SAFETY: Stamp tem o layout de SYSTEMTIME.
    unsafe { GetSystemTime(&mut s) };
    s
}

pub fn format_line(st: &Stamp, target: &str, msg: &str) -> String {
    format!(
        "[{:02}/{:02} {:02}:{:02}:{:02}] [{}] {}",
        st.day, st.month, st.hour, st.minute, st.second, target, msg
    )
}

pub struct Sink {
    path: PathBuf,
    max: u64,
    file: Option<File>,
    size: u64,
    ring: VecDeque<(u64, String)>,
    seq: u64,
}

impl Sink {
    pub fn new(path: PathBuf, max: u64) -> Sink {
        let file = OpenOptions::new().create(true).append(true).open(&path).ok();
        let size = file.as_ref().and_then(|f| f.metadata().ok()).map(|m| m.len()).unwrap_or(0);
        Sink { path, max, file, size, ring: VecDeque::with_capacity(RING), seq: 0 }
    }

    fn backup(&self, n: u32) -> PathBuf {
        let mut p = self.path.clone().into_os_string();
        p.push(format!(".{n}"));
        p.into()
    }

    fn rotate(&mut self) {
        self.file = None;
        let _ = std::fs::remove_file(self.backup(BACKUPS));
        for n in (1..BACKUPS).rev() {
            let _ = std::fs::rename(self.backup(n), self.backup(n + 1));
        }
        let _ = std::fs::rename(&self.path, self.backup(1));
        self.file = OpenOptions::new().create(true).append(true).open(&self.path).ok();
        self.size = 0;
    }

    pub fn write(&mut self, line: String) {
        let bytes = line.len() as u64 + 2;
        if self.size > 0 && self.size + bytes > self.max {
            self.rotate();
        }
        if let Some(f) = self.file.as_mut() {
            if f.write_all(format!("{line}\r\n").as_bytes()).is_ok() {
                self.size += bytes;
            }
        }
        self.seq += 1;
        if self.ring.len() == RING {
            self.ring.pop_front();
        }
        self.ring.push_back((self.seq, line));
    }

    pub fn since(&self, seq: u64) -> (u64, Vec<String>) {
        (self.seq, self.ring.iter().filter(|(s, _)| *s > seq).map(|(_, l)| l.clone()).collect())
    }

    pub fn clear(&mut self) {
        self.ring.clear();
    }
}

struct Logger {
    sink: Mutex<Sink>,
}

static LOGGER: OnceLock<Logger> = OnceLock::new();

impl log::Log for Logger {
    fn enabled(&self, m: &log::Metadata) -> bool {
        m.level() <= log::Level::Info
    }

    fn log(&self, r: &log::Record) {
        if !self.enabled(r.metadata()) {
            return;
        }
        let line = format_line(&local_now(), r.target(), &r.args().to_string());
        if let Ok(mut s) = self.sink.lock() {
            s.write(line);
        }
    }

    fn flush(&self) {}
}

/// Instala o logger global (INFO+). Chamar uma vez.
pub fn init(path: PathBuf) {
    let logger = LOGGER.get_or_init(|| Logger { sink: Mutex::new(Sink::new(path, MAX_BYTES)) });
    if log::set_logger(logger).is_ok() {
        log::set_max_level(log::LevelFilter::Info);
    }
}

/// Anota no log qualquer erro interno (panic) antes de o programa fechar — no release o
/// panic aborta o processo inteiro sem aviso. Escreve direto no arquivo, sem o Mutex do logger,
/// para não travar se o panic acontecer com ele preso.
pub fn log_panics(path: PathBuf) {
    std::panic::set_hook(Box::new(move |info| {
        let thread = std::thread::current().name().unwrap_or("?").to_string();
        let line = format_line(&local_now(), "app", &format!("ERRO INTERNO na thread {thread}: {info}"));
        if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(&path) {
            let _ = writeln!(f, "{line}");
        }
    }));
}

/// Linhas mais novas que `seq` (para a aba Log) e o novo seq.
pub fn recent_since(seq: u64) -> (u64, Vec<String>) {
    LOGGER.get().and_then(|l| l.sink.lock().ok().map(|s| s.since(seq))).unwrap_or((seq, Vec::new()))
}

pub fn clear_recent() {
    if let Some(mut s) = LOGGER.get().and_then(|l| l.sink.lock().ok()) {
        s.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stamp() -> Stamp {
        Stamp { year: 2026, month: 12, day: 4, hour: 9, minute: 5, second: 7, millis: 0, day_of_week: 0 }
    }

    #[test]
    fn format_matches_python() {
        assert_eq!(format_line(&stamp(), "app", "oi"), "[04/12 09:05:07] [app] oi");
    }

    #[test]
    fn ring_keeps_500() {
        let d = tempfile::tempdir().unwrap();
        let mut s = Sink::new(d.path().join("app.log"), 1_000_000);
        for i in 1..=600 {
            s.write(format!("linha {i}"));
        }
        let (seq, lines) = s.since(0);
        assert_eq!(seq, 600);
        assert_eq!(lines.len(), 500);
        assert_eq!(lines[0], "linha 101");
        let (_, newer) = s.since(598);
        assert_eq!(newer, vec!["linha 599", "linha 600"]);
        s.clear();
        assert!(s.since(0).1.is_empty());
    }

    #[test]
    fn rotation() {
        let d = tempfile::tempdir().unwrap();
        let mut s = Sink::new(d.path().join("app.log"), 100);
        for i in 0..200 {
            s.write(format!("uma linha de log razoavelmente comprida {i}"));
        }
        assert!(d.path().join("app.log").exists());
        assert!(d.path().join("app.log.1").exists());
        assert!(d.path().join("app.log.3").exists());
        assert!(!d.path().join("app.log.4").exists());
        assert!(std::fs::metadata(d.path().join("app.log")).unwrap().len() <= 100);
    }

    #[test]
    fn internal_errors_reach_the_log_file() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("app.log");
        let prev = std::panic::take_hook();
        log_panics(p.clone());
        let _ = std::panic::catch_unwind(|| panic!("teste de falha"));
        std::panic::set_hook(prev);
        let txt = std::fs::read_to_string(&p).unwrap();
        assert!(txt.contains("[app] ERRO INTERNO") && txt.contains("teste de falha"), "{txt}");
    }
}
