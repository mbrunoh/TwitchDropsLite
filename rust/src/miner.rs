//! Um "minerador" por conta: escolhe o canal, mantém a visualização e resgata baús de pontos.

use crate::config::{decrypt, Config, Settings};
use crate::twitch::{self, Api, Refreshed, StreamInfo, Tick, TokenInfo, TwitchError, WatchSession};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

const WATCH_INTERVAL: f64 = 20.0;
const POINTS_INTERVAL: f64 = 90.0;
const SPADE_INTERVAL: f64 = 60.0;
const VALIDATE_INTERVAL: f64 = 3600.0;
/// O RubinOT paga as Live Coins nas marcas de 5 min do relógio (:00, :05, :10…). Como todo fuso
/// horário é múltiplo de 15 min, essas marcas são os múltiplos de 300 s do horário Unix.
pub const COIN_MARK: f64 = 300.0;
const COINS_PER_MARK: u32 = 10;

/// Quantas marcas de 5 min do relógio caem em (a, b].
fn marks_between(a: f64, b: f64) -> u32 {
    ((b / COIN_MARK).floor() - (a / COIN_MARK).floor()).max(0.0) as u32
}

fn words(s: &str) -> Vec<String> {
    s.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_string).collect()
}

/// 3 ou 2 se o título tem uma palavra-chave de 3x/2x das configurações; 0 caso contrário
/// (ou se a opção estiver desligada). Compara palavras inteiras; frases, palavra por palavra em sequência.
pub fn title_boost(title: &str, st: &Settings) -> u8 {
    if !st.title_boost {
        return 0;
    }
    let t = words(title);
    let has = |list: &str| list.split(',').map(words).filter(|k| !k.is_empty()).any(|k| t.windows(k.len()).any(|w| w == k.as_slice()));
    if has(&st.boost_words_3x) {
        3
    } else if has(&st.boost_words_2x) {
        2
    } else {
        0
    }
}

pub trait ChatLink: Send {
    fn set_channel(&self, ch: Option<&str>);
    fn joined(&self) -> Option<String>;
    fn auth_failed(&self) -> bool;
    fn stop(&self);
}

pub trait Backend: Send + Sync {
    fn validate(&self, token: &str) -> Result<Option<TokenInfo>, TwitchError>;
    fn refresh(&self, refresh: &str) -> Option<Refreshed>;
    fn client(&self, token: &str, device_id: &str, user_id: &str, hashes: &HashMap<String, String>) -> Box<dyn Api>;
    fn chat(&self, login: &str, token: Arc<Mutex<String>>) -> Box<dyn ChatLink>;
    /// device_id novo para uma conta (cookie unique_id da twitch.tv).
    fn new_device_id(&self) -> String {
        twitch::new_device_id()
    }
}

/// Backend real (rede da Twitch).
pub struct LiveBackend;

impl Backend for LiveBackend {
    fn validate(&self, token: &str) -> Result<Option<TokenInfo>, TwitchError> {
        twitch::validate_token(token)
    }
    fn refresh(&self, refresh: &str) -> Option<Refreshed> {
        twitch::refresh_token(refresh)
    }
    fn client(&self, token: &str, device_id: &str, user_id: &str, hashes: &HashMap<String, String>) -> Box<dyn Api> {
        Box::new(twitch::TwitchClient::new(token, device_id, user_id, hashes))
    }
    fn chat(&self, login: &str, token: Arc<Mutex<String>>) -> Box<dyn ChatLink> {
        Box::new(crate::chat::ChatPresence::start(login, token))
    }
}

#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    pub user_id: String,
    pub login: String,
    pub state: String,
    pub text: String,
    pub channel: Option<String>,
    pub channel_info: StreamInfo,
    pub mode: String,
    pub watched_sec: u64,
    pub total_sec: u64,
    /// Instante do último tick bom; a GUI soma o tempo desde ele (até 20 s) para o contador andar a cada segundo.
    pub live_since: Option<f64>,
    /// Marcas de 5 min do relógio que passaram com a conta assistindo.
    pub coin_marks: u32,
    pub paused: bool,
    pub chat: &'static str,
    pub channels: HashMap<String, StreamInfo>,
    pub skipped: HashMap<String, f64>,
}

impl Snapshot {
    fn since(&self, now: f64) -> u64 {
        self.live_since.map(|t| (now - t).clamp(0.0, WATCH_INTERVAL) as u64).unwrap_or(0)
    }
    pub fn watched_at(&self, now: f64) -> u64 {
        self.watched_sec + self.since(now)
    }
    pub fn total_at(&self, now: f64) -> u64 {
        self.total_sec + self.since(now)
    }
    /// Estimativa de Live Coins: 10 por marca de 5 min do relógio assistida.
    pub fn coins_at(&self, now: f64) -> u32 {
        let extra = self.live_since.map(|t| marks_between(t, now.min(t + WATCH_INTERVAL))).unwrap_or(0);
        (self.coin_marks + extra) * COINS_PER_MARK
    }
}

pub(crate) struct Sess {
    pub(crate) mode: String,
    pub(crate) watched: f64,
    last_ok: Option<f64>,
    channel_id: Option<String>,
    watch: WatchSession,
}

impl Sess {
    /// Soma o tempo desde o último tick bom (no máximo um intervalo) e devolve
    /// (segundos somados, marcas de 5 min do relógio que caíram nesse trecho).
    fn advance(&mut self, now: f64) -> (f64, u32) {
        let Some(t) = self.last_ok else { return (0.0, 0) };
        let dt = (now - t).clamp(0.0, WATCH_INTERVAL);
        self.watched += dt;
        (dt, marks_between(t, t + dt))
    }
}

#[derive(Default)]
struct Timers {
    online: f64,
    watch: f64,
    points: f64,
    validate: f64,
    spade: f64,
}

pub struct Miner {
    cfg: Arc<Config>,
    user_id: String,
    login: String,
    paused: Arc<AtomicBool>,
    backend: Arc<dyn Backend>,
    now: Box<dyn Fn() -> f64 + Send>,
    client: Option<Box<dyn Api>>,
    token: Arc<Mutex<String>>,
    chat: Option<Box<dyn ChatLink>>,
    pub(crate) auth_failed: bool,
    stopped: bool,
    retry_at: f64,
    channels: HashMap<String, StreamInfo>,
    pub(crate) skipped: HashMap<String, f64>,
    pub(crate) current: Option<String>,
    pub(crate) sess: Option<Sess>,
    total_watched: f64,
    coin_marks: u32,
    state: String,
    state_text: String,
    t: Timers,
}

impl Miner {
    pub fn new(cfg: Arc<Config>, user_id: &str, paused: Arc<AtomicBool>, backend: Arc<dyn Backend>, clock: Box<dyn Fn() -> f64 + Send>) -> Miner {
        let login = cfg.get_account(user_id).map(|a| a.login).filter(|l| !l.is_empty()).unwrap_or_else(|| user_id.to_string());
        Miner {
            cfg,
            user_id: user_id.into(),
            login,
            paused,
            backend,
            now: clock,
            client: None,
            token: Arc::new(Mutex::new(String::new())),
            chat: None,
            auth_failed: false,
            stopped: false,
            retry_at: 0.0,
            channels: HashMap::new(),
            skipped: HashMap::new(),
            current: None,
            sess: None,
            total_watched: 0.0,
            coin_marks: 0,
            state: "iniciando".into(),
            state_text: "Iniciando…".into(),
            t: Timers::default(),
        }
    }

    // ------------------------------------------------------------ API p/ GUI
    pub fn snapshot(&self) -> Snapshot {
        let s = self.sess.as_ref();
        Snapshot {
            user_id: self.user_id.clone(),
            login: self.login.clone(),
            state: self.state.clone(),
            text: self.state_text.clone(),
            channel: self.current.clone(),
            channel_info: self.current.as_ref().and_then(|c| self.channels.get(c)).cloned().unwrap_or_default(),
            mode: s.map(|s| s.mode.clone()).unwrap_or_default(),
            watched_sec: s.map(|s| s.watched as u64).unwrap_or(0),
            total_sec: self.total_watched as u64,
            live_since: s.and_then(|s| s.last_ok),
            coin_marks: self.coin_marks,
            paused: self.paused.load(Ordering::Relaxed),
            chat: self.chat_state(),
            channels: self.channels.clone(),
            skipped: self.skipped.clone(),
        }
    }

    pub fn is_stopped(&self) -> bool {
        self.stopped
    }

    pub fn shutdown(&mut self) {
        self.stopped = true;
        if let Some(c) = self.chat.take() {
            c.stop();
        }
    }

    fn chat_state(&self) -> &'static str {
        let Some(chat) = &self.chat else { return "desligado" };
        if chat.auth_failed() {
            return "recusado";
        }
        if self.current.is_some() && chat.joined() == self.current {
            return "conectado";
        }
        if self.current.is_some() { "conectando" } else { "aguardando" }
    }

    fn sync_chat(&mut self, st: &Settings) {
        if st.join_chat && self.client.is_some() {
            if self.chat.is_none() {
                self.chat = Some(self.backend.chat(&self.login, self.token.clone()));
            }
            let want = if self.paused.load(Ordering::Relaxed) { None } else { self.current.clone() };
            if let Some(c) = &self.chat {
                c.set_channel(want.as_deref());
            }
        } else if let Some(c) = self.chat.take() {
            c.stop();
        }
    }

    pub fn skip_current(&mut self, hours: Option<f64>) {
        if let Some(cur) = self.current.clone() {
            let hours = hours.unwrap_or_else(|| self.cfg.settings().skip_hours);
            self.skipped.insert(cur.clone(), (self.now)() + hours * 3600.0);
            log::info!(target: self.login.as_str(), "Canal {cur} pulado manualmente por {hours}h.");
            self.t.online = 0.0;
        }
    }

    pub fn clear_skips(&mut self) {
        self.skipped.clear();
        self.t.online = 0.0;
    }

    /// Pede reavaliação imediata (ex.: ordem dos canais mudou).
    pub fn poke(&mut self) {
        self.t.online = 0.0;
    }

    fn set_state(&mut self, state: &str, text: impl Into<String>) {
        self.state = state.into();
        self.state_text = text.into();
    }

    // ------------------------------------------------------------ loop
    /// Uma iteração; erros viram estado/log como no `run()` do Python (sem bloquear).
    pub fn step(&mut self) {
        if self.stopped || (self.now)() < self.retry_at {
            return;
        }
        match self.try_step() {
            Ok(()) => {}
            Err(TwitchError::Auth(m)) => {
                log::warn!(target: self.login.as_str(), "Problema de autenticação: {m}");
                self.client = None;
            }
            Err(e) => {
                log::error!(target: self.login.as_str(), "Erro: {e}");
                self.retry_at = (self.now)() + 10.0;
            }
        }
    }

    fn try_step(&mut self) -> Result<(), TwitchError> {
        let now = (self.now)();
        if self.client.is_none() && (self.auth_failed || !self.authenticate()) {
            return Ok(());
        }
        let st = self.cfg.settings();
        self.sync_chat(&st);

        if now >= self.t.validate {
            self.t.validate = now + VALIDATE_INTERVAL;
            if !self.revalidate() {
                return Ok(());
            }
        }
        if now >= self.t.online {
            self.t.online = now + st.check_online_sec.max(30.0).floor();
            self.refresh_online()?;
            self.select_channel();
        }
        if self.paused.load(Ordering::Relaxed) {
            if let Some(s) = self.sess.as_mut() {
                let (dt, marks) = s.advance(now);
                self.total_watched += dt;
                self.coin_marks += marks;
                s.last_ok = None;
            }
            self.set_state("pausado", "Pausado");
            return Ok(());
        }
        if self.current.is_none() {
            return Ok(());
        }
        let desired = if st.watch_mode == "reserva" { "reserva" } else { "leve" };
        if let Some(s) = self.sess.as_mut().filter(|s| s.mode != desired) {
            s.mode = desired.into();
            s.watch.playlist = None;
            log::info!(target: self.login.as_str(), "Modo de visualização: {desired}.");
        }
        if now >= self.t.watch {
            self.t.watch = now + WATCH_INTERVAL;
            self.watch()?;
            if self.current.is_none() {
                return Ok(());
            }
        }
        if now >= self.t.spade {
            self.t.spade = now + SPADE_INTERVAL;
            let info = self.current.as_ref().and_then(|c| self.channels.get(c)).cloned().unwrap_or_default();
            if let Some(c) = self.client.as_mut() {
                c.minute_watched(&info);
            }
        }
        if st.auto_claim_points && now >= self.t.points {
            self.t.points = now + POINTS_INTERVAL;
            self.check_points()?;
        }
        self.update_watch_text();
        Ok(())
    }

    // ------------------------------------------------------------ auth
    fn authenticate(&mut self) -> bool {
        let Some(acc) = self.cfg.get_account(&self.user_id) else {
            self.shutdown();
            return false;
        };
        let Some(mut token) = decrypt(acc.token.as_deref()) else {
            return self.auth_fail("Não foi possível ler o token salvo. Faça login novamente.");
        };
        match self.backend.validate(&token) {
            Err(e) => {
                self.set_state("erro", format!("Sem conexão com a Twitch ({e}). Tentando de novo…"));
                self.retry_at = (self.now)() + 30.0;
                return false;
            }
            Ok(None) => {
                let refresh = decrypt(acc.refresh.as_deref()).unwrap_or_default();
                let Some(r) = self.backend.refresh(&refresh) else {
                    return self.auth_fail("Sessão expirada. Faça login novamente na aba Contas.");
                };
                token = r.access_token;
                self.cfg.update_tokens(&self.user_id, &token, r.refresh_token.as_deref());
                log::info!(target: self.login.as_str(), "Token renovado.");
            }
            Ok(Some(_)) => {}
        }
        *self.token.lock().unwrap_or_else(|e| e.into_inner()) = token.clone();
        self.client = Some(self.backend.client(&token, &acc.device_id, &self.user_id, &self.cfg.gql_hashes()));
        self.t.validate = (self.now)() + VALIDATE_INTERVAL;
        self.set_state("ocioso", "Conectado.");
        log::info!(target: self.login.as_str(), "Conectado como {}.", self.login);
        true
    }

    fn revalidate(&mut self) -> bool {
        let token = self.client.as_ref().map(|c| c.token()).unwrap_or_default();
        if let Ok(None) = self.backend.validate(&token) {
            self.client = None;
            return false;
        }
        true // rede instável: tenta na próxima
    }

    fn auth_fail(&mut self, msg: &str) -> bool {
        self.auth_failed = true;
        self.set_state("auth", msg);
        log::error!(target: self.login.as_str(), "{msg}");
        false
    }

    // ------------------------------------------------------------ canais
    fn refresh_online(&mut self) -> Result<(), TwitchError> {
        let wanted = self.cfg.channels();
        if wanted.is_empty() {
            self.channels.clear();
            return Ok(());
        }
        let Some(client) = self.client.as_mut() else { return Ok(()) };
        let mut infos = client.streams(&wanted)?;
        self.channels = wanted
            .iter()
            .map(|c| {
                let info = infos.remove(c).unwrap_or_else(|| StreamInfo { login: c.clone(), display: c.clone(), ..Default::default() });
                (c.clone(), info)
            })
            .collect();
        for c in &wanted {
            if !self.channels[c].exists {
                log::warn!(target: self.login.as_str(), "Canal '{c}' não existe na Twitch.");
            }
        }
        Ok(())
    }

    fn select_channel(&mut self) {
        let now = (self.now)();
        let order = self.cfg.channels();
        let expired: Vec<String> = self.skipped.iter().filter(|(_, u)| **u <= now).map(|(c, _)| c.clone()).collect();
        for c in expired {
            self.skipped.remove(&c);
            log::info!(target: self.login.as_str(), "Canal {c} voltou a ser elegível.");
        }
        let st = self.cfg.settings();
        let boosts = self.cfg.boosts();
        let target = self.pick(&order, &st, &boosts);
        if target == self.current {
            if target.is_none() {
                self.idle_text(&order, &st);
            }
            return;
        }
        let Some(target) = target else {
            log::info!(target: self.login.as_str(), "Parou de assistir {} (offline/pulado/removido).", self.current.as_deref().unwrap_or(""));
            self.current = None;
            self.sess = None;
            self.idle_text(&order, &st);
            return;
        };
        let prev = self.current.replace(target.clone());
        self.sess = Some(Sess {
            mode: if st.watch_mode == "reserva" { "reserva" } else { "leve" }.into(),
            watched: 0.0,
            last_ok: None,
            channel_id: self.channels.get(&target).and_then(|i| i.id.clone()).filter(|i| !i.is_empty()),
            watch: WatchSession { login: target.clone(), ..Default::default() },
        });
        let prio = order.iter().position(|c| *c == target).map(|i| i + 1).unwrap_or(0);
        let why = match self.rank(&target, &boosts, &st) {
            0 => ", boost manual",
            1 => ", 3x no título",
            2 => ", 2x no título",
            _ => "",
        };
        match prev {
            Some(p) => log::info!(target: self.login.as_str(), "Trocando {p} -> {target} (prioridade {prio}{why})."),
            None => log::info!(target: self.login.as_str(), "Assistindo {target} (prioridade {prio}{why})."),
        }
        self.t.watch = now;
        self.t.points = now + 10.0;
        self.t.spade = now + 5.0;
        if let Some(c) = &self.chat {
            c.set_channel(Some(&target));
        }
        self.update_watch_text();
    }

    /// 0 = boost manual, 1 = 3x no título, 2 = 2x no título, 3 = normal.
    fn rank(&self, c: &str, boosts: &HashMap<String, f64>, st: &Settings) -> u8 {
        if boosts.contains_key(c) {
            return 0;
        }
        match title_boost(self.channels.get(c).map(|i| i.title.as_str()).unwrap_or(""), st) {
            3 => 1,
            2 => 2,
            _ => 3,
        }
    }

    fn pick(&self, order: &[String], st: &Settings, boosts: &HashMap<String, f64>) -> Option<String> {
        order
            .iter()
            .enumerate()
            .filter(|(_, c)| self.eligible(c, st))
            .min_by_key(|(i, c)| (self.rank(c, boosts, st), *i))
            .map(|(_, c)| c.clone())
    }

    fn eligible(&self, c: &str, st: &Settings) -> bool {
        let Some(info) = self.channels.get(c).filter(|i| i.live) else { return false };
        if self.skipped.contains_key(c) {
            return false;
        }
        let flt = st.title_filter.trim().to_lowercase();
        flt.is_empty() || info.title.to_lowercase().contains(&flt)
    }

    fn is_live(&self, c: &str) -> bool {
        self.channels.get(c).is_some_and(|i| i.live)
    }

    fn idle_text(&mut self, order: &[String], st: &Settings) {
        let text = if order.is_empty() {
            "Adicione canais na aba Canais.".to_string()
        } else if !self.skipped.is_empty() && order.iter().all(|c| self.skipped.contains_key(c) || !self.is_live(c)) {
            "Nenhum canal elegível online (alguns estão pulados).".to_string()
        } else if order.iter().any(|c| self.is_live(c)) {
            format!("Canais online, mas nenhum com '{}' no título. Aguardando…", st.title_filter)
        } else {
            "Nenhum canal da lista está online. Aguardando…".to_string()
        };
        self.set_state("ocioso", text);
    }

    // ------------------------------------------------------------ assistir
    fn watch(&mut self) -> Result<(), TwitchError> {
        let now = (self.now)();
        let (Some(client), Some(sess)) = (self.client.as_mut(), self.sess.as_mut()) else { return Ok(()) };
        let full = sess.mode == "reserva";
        match client.watch_tick(&mut sess.watch, full)? {
            Tick::Offline => {
                let cur = self.current.clone().unwrap_or_default();
                log::info!(target: self.login.as_str(), "{cur} ficou offline.");
                if let Some(i) = self.channels.get_mut(&cur) {
                    i.live = false;
                }
                self.select_channel();
            }
            Tick::Ok => {
                let (dt, marks) = sess.advance(now);
                self.total_watched += dt;
                self.coin_marks += marks;
                sess.last_ok = Some(now);
            }
            Tick::Erro => {}
        }
        Ok(())
    }

    fn update_watch_text(&mut self) {
        let Some(cur) = self.current.clone() else { return };
        let info = self.channels.get(&cur);
        let mode = if self.sess.as_ref().is_some_and(|s| s.mode == "leve") { "modo leve" } else { "modo reserva (160p)" };
        let game = info.map(|i| i.game.as_str()).filter(|g| !g.is_empty()).map(|g| format!(" — {g}")).unwrap_or_default();
        let display = info.map(|i| i.display.clone()).filter(|d| !d.is_empty()).unwrap_or(cur);
        self.set_state("assistindo", format!("Assistindo {display}{game} ({mode})"));
    }

    // ------------------------------------------------------------ pontos
    fn check_points(&mut self) -> Result<(), TwitchError> {
        let (Some(client), Some(cur)) = (self.client.as_mut(), self.current.clone()) else { return Ok(()) };
        let claim = match client.points_claim(&cur) {
            Ok(c) => c,
            Err(TwitchError::Gql(_)) => return Ok(()),
            Err(e) => return Err(e),
        };
        let cid = self.sess.as_ref().and_then(|s| s.channel_id.clone());
        if let (Some(claim_id), Some(cid)) = (claim, cid) {
            match client.claim_points(&cid, &claim_id) {
                Ok(true) => log::info!(target: self.login.as_str(), "Baú de pontos resgatado em {cur}."),
                Ok(false) => {}
                Err(TwitchError::Gql(m)) => log::warn!(target: self.login.as_str(), "Erro ao resgatar baú de pontos: {m}"),
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }
}

// ------------------------------------------------------------ thread
enum Cmd {
    Poke,
    Skip,
    ClearSkips,
}

struct Shared {
    snap: Mutex<Snapshot>,
    cmds: Mutex<Vec<Cmd>>,
    stop: AtomicBool,
    wake: Condvar,
}

pub struct MinerHandle {
    shared: Arc<Shared>,
}

impl MinerHandle {
    pub fn spawn(mut m: Miner) -> MinerHandle {
        let shared = Arc::new(Shared {
            snap: Mutex::new(m.snapshot()),
            cmds: Mutex::new(Vec::new()),
            stop: AtomicBool::new(false),
            wake: Condvar::new(),
        });
        let sh = shared.clone();
        let name = format!("miner-{}", m.user_id);
        let spawned = std::thread::Builder::new().name(name).stack_size(256 * 1024).spawn(move || {
            log::info!(target: m.login.as_str(), "Minerador iniciado.");
            while !sh.stop.load(Ordering::Relaxed) && !m.is_stopped() {
                let cmds = std::mem::take(&mut *sh.cmds.lock().unwrap_or_else(|e| e.into_inner()));
                for c in cmds {
                    match c {
                        Cmd::Poke => m.poke(),
                        Cmd::Skip => m.skip_current(None),
                        Cmd::ClearSkips => m.clear_skips(),
                    }
                }
                m.step();
                let snap = m.snapshot();
                let mut guard = sh.snap.lock().unwrap_or_else(|e| e.into_inner());
                *guard = snap;
                if !sh.stop.load(Ordering::Relaxed) && sh.cmds.lock().map(|c| c.is_empty()).unwrap_or(true) {
                    let _ = sh.wake.wait_timeout(guard, Duration::from_secs(1));
                }
            }
            m.shutdown();
            log::info!(target: m.login.as_str(), "Minerador parado.");
        });
        if let Err(e) = spawned {
            log::error!(target: "app", "Não consegui iniciar o minerador: {e}");
        }
        MinerHandle { shared }
    }

    fn send(&self, c: Cmd) {
        self.shared.cmds.lock().unwrap_or_else(|e| e.into_inner()).push(c);
        self.shared.wake.notify_all();
    }

    pub fn snapshot(&self) -> Snapshot {
        self.shared.snap.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn poke(&self) {
        self.send(Cmd::Poke);
    }

    pub fn skip_current(&self) {
        self.send(Cmd::Skip);
    }

    pub fn clear_skips(&self) {
        self.send(Cmd::ClearSkips);
    }

    pub fn stop(&self) {
        self.shared.stop.store(true, Ordering::Relaxed);
        self.shared.wake.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use crate::twitch::*;
    use std::collections::HashMap;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};

    #[derive(Default)]
    struct FakeState {
        live: HashMap<String, bool>,
        watch_calls: Vec<(String, bool)>,
        points_claims: Vec<(String, String)>,
        titles: HashMap<String, String>,
        spade: Vec<String>,
        streams_err_once: Option<TwitchError>,
        watch_err_once: Option<TwitchError>,
        validate_err: Option<TwitchError>,
        validate_calls: u32,
        chat_channel: Option<String>,
    }

    type S = Arc<Mutex<FakeState>>;

    struct FakeApi(S);

    impl Api for FakeApi {
        fn token(&self) -> String {
            "tok".into()
        }
        fn streams(&mut self, logins: &[String]) -> Result<HashMap<String, StreamInfo>, TwitchError> {
            let mut s = self.0.lock().unwrap();
            if let Some(e) = s.streams_err_once.take() {
                return Err(e);
            }
            Ok(logins
                .iter()
                .map(|c| {
                    let info = StreamInfo {
                        login: c.clone(),
                        exists: true,
                        live: *s.live.get(c).unwrap_or(&false),
                        id: Some(format!("id_{c}")),
                        display: c.to_uppercase(),
                        broadcast_id: Some("1".into()),
                        game: "Jogo".into(),
                        game_id: "g".into(),
                        title: s.titles.get(c).cloned().unwrap_or("live !RubinOT".into()),
                    };
                    (c.clone(), info)
                })
                .collect())
        }
        fn watch_tick(&mut self, sess: &mut WatchSession, full: bool) -> Result<Tick, TwitchError> {
            let mut s = self.0.lock().unwrap();
            s.watch_calls.push((sess.login.clone(), full));
            if let Some(e) = s.watch_err_once.take() {
                return Err(e);
            }
            if !*s.live.get(&sess.login).unwrap_or(&false) {
                return Ok(Tick::Offline);
            }
            Ok(Tick::Ok)
        }
        fn minute_watched(&mut self, info: &StreamInfo) -> bool {
            self.0.lock().unwrap().spade.push(info.login.clone());
            true
        }
        fn points_claim(&mut self, _login: &str) -> Result<Option<String>, TwitchError> {
            Ok(Some("bau1".into()))
        }
        fn claim_points(&mut self, cid: &str, claim_id: &str) -> Result<bool, TwitchError> {
            self.0.lock().unwrap().points_claims.push((cid.into(), claim_id.into()));
            Ok(true)
        }
        fn team_members(&mut self, _team: &str) -> Result<Vec<String>, TwitchError> {
            Ok(vec![])
        }
    }

    struct FakeChat(S);

    impl ChatLink for FakeChat {
        fn set_channel(&self, ch: Option<&str>) {
            self.0.lock().unwrap().chat_channel = ch.map(str::to_string);
        }
        fn joined(&self) -> Option<String> {
            self.0.lock().unwrap().chat_channel.clone()
        }
        fn auth_failed(&self) -> bool {
            false
        }
        fn stop(&self) {}
    }

    struct FakeBackend(S);

    impl Backend for FakeBackend {
        fn validate(&self, _token: &str) -> Result<Option<TokenInfo>, TwitchError> {
            let mut s = self.0.lock().unwrap();
            s.validate_calls += 1;
            if let Some(e) = s.validate_err.clone() {
                return Err(e);
            }
            Ok(Some(TokenInfo { login: "conta".into(), user_id: "42".into(), client_id: CLIENT_ID.into() }))
        }
        fn refresh(&self, _refresh: &str) -> Option<Refreshed> {
            None
        }
        fn client(&self, _t: &str, _d: &str, _u: &str, _h: &HashMap<String, String>) -> Box<dyn Api> {
            Box::new(FakeApi(self.0.clone()))
        }
        fn chat(&self, _login: &str, _token: Arc<Mutex<String>>) -> Box<dyn ChatLink> {
            Box::new(FakeChat(self.0.clone()))
        }
    }

    struct H {
        m: Miner,
        clock: Arc<Mutex<f64>>,
        s: S,
        cfg: Arc<Config>,
        paused: Arc<AtomicBool>,
        _dir: tempfile::TempDir,
    }

    impl H {
        fn run_for(&mut self, secs: u32) {
            for _ in 0..secs {
                self.m.step();
                *self.clock.lock().unwrap() += 1.0;
            }
        }
        fn st(&self) -> std::sync::MutexGuard<'_, FakeState> {
            self.s.lock().unwrap()
        }
        fn current(&self) -> Option<&str> {
            self.m.current.as_deref()
        }
        fn mode(&self) -> &str {
            self.m.sess.as_ref().map(|s| s.mode.as_str()).unwrap_or("")
        }
    }

    fn make(channels: &[&str]) -> H {
        let dir = tempfile::tempdir().unwrap();
        let cfg = Arc::new(Config::open(dir.path().join("c.json")));
        cfg.upsert_account("conta", "42", "dev", "tok", Some("ref"));
        cfg.set_channels(&channels.iter().map(|c| c.to_string()).collect::<Vec<_>>());
        let s: S = Arc::new(Mutex::new(FakeState::default()));
        {
            let mut st = s.lock().unwrap();
            st.live.insert("a".into(), false);
            st.live.insert("b".into(), true);
            st.live.insert("c".into(), true);
        }
        let clock = Arc::new(Mutex::new(1_000_000.0));
        let c2 = clock.clone();
        let paused = Arc::new(AtomicBool::new(false));
        let backend: Arc<dyn Backend> = Arc::new(FakeBackend(s.clone()));
        let m = Miner::new(cfg.clone(), "42", paused.clone(), backend, Box::new(move || *c2.lock().unwrap()));
        H { m, clock, s, cfg, paused, _dir: dir }
    }

    fn set_live(h: &H, c: &str, v: bool) {
        h.st().live.insert(c.into(), v);
    }

    #[test]
    fn priority_and_switch() {
        let mut h = make(&["a", "b", "c"]);
        h.run_for(5);
        assert_eq!(h.current(), Some("b"));
        set_live(&h, "a", true);
        h.run_for(70);
        assert_eq!(h.current(), Some("a"));
        h.cfg.set_channels(&["c".into(), "a".into(), "b".into()]);
        h.m.poke();
        h.run_for(2);
        assert_eq!(h.current(), Some("c"));
    }

    #[test]
    fn offline_moves_to_next() {
        let mut h = make(&["b", "c"]);
        h.run_for(5);
        assert_eq!(h.current(), Some("b"));
        set_live(&h, "b", false);
        h.run_for(25);
        assert_eq!(h.current(), Some("c"));
    }

    #[test]
    fn claims_points_chest() {
        let mut h = make(&["b"]);
        h.run_for(120);
        assert_eq!(h.st().points_claims.first(), Some(&("id_b".to_string(), "bau1".to_string())));
    }

    #[test]
    fn watched_time_counts_every_second() {
        let mut h = make(&["b"]);
        h.run_for(45); // ticks ok em +0, +20 e +40
        let now = *h.clock.lock().unwrap();
        let s = h.m.snapshot();
        assert_eq!((s.watched_at(now), s.total_at(now)), (45, 45));
        assert_eq!(s.watched_at(now + 7.0), 52);
        assert_eq!(s.watched_at(now + 60.0), 60, "sem tick novo, no máximo 20 s além do último");
    }

    #[test]
    fn coins_follow_clock_marks() {
        // relógio começa em 1_000_000 (resto 100 em 300): a primeira marca de 5 min é em +200 s
        let mut h = make(&["b"]);
        h.run_for(199);
        let now = *h.clock.lock().unwrap();
        let s = h.m.snapshot();
        assert_eq!(s.coins_at(now), 0);
        assert_eq!(s.coins_at(now + 1.0), 10, "a marca já conta na tela antes do próximo tick");
        h.run_for(30);
        let now = *h.clock.lock().unwrap();
        assert_eq!(h.m.snapshot().coins_at(now), 10);
        h.run_for(300);
        let now = *h.clock.lock().unwrap();
        assert_eq!(h.m.snapshot().coins_at(now), 20);
    }

    #[test]
    fn pause_stops_the_watch_clock() {
        let mut h = make(&["b"]);
        h.run_for(45);
        h.paused.store(true, Ordering::Relaxed);
        h.run_for(30);
        let now = *h.clock.lock().unwrap();
        assert_eq!(h.m.snapshot().watched_at(now), 45);
        h.paused.store(false, Ordering::Relaxed);
        h.run_for(1);
        let now = *h.clock.lock().unwrap();
        assert_eq!(h.m.snapshot().watched_at(now), 46, "só o segundo depois de retomar conta");
    }

    #[test]
    fn paused_does_not_watch() {
        let mut h = make(&["b"]);
        h.paused.store(true, Ordering::Relaxed);
        h.run_for(100);
        assert!(h.st().watch_calls.is_empty());
        assert_eq!(h.m.snapshot().state, "pausado");
    }

    #[test]
    fn title_filter_and_chat_and_spade() {
        let mut h = make(&["b", "c"]);
        h.run_for(2);
        h.st().titles.insert("b".into(), "live sem a palavra".into());
        h.m.poke();
        h.run_for(70);
        assert_eq!(h.current(), Some("c"));
        assert_eq!(h.st().chat_channel.as_deref(), Some("c"));
        assert_eq!(h.m.snapshot().chat, "conectado");
        assert!(h.st().spade.iter().filter(|c| *c == "c").count() >= 1);
        h.paused.store(true, Ordering::Relaxed);
        h.run_for(2);
        assert_eq!(h.st().chat_channel, None);
        h.cfg.update_setting("title_filter", serde_json::json!(""));
        h.paused.store(false, Ordering::Relaxed);
        h.m.poke();
        h.run_for(2);
        assert_eq!(h.current(), Some("b"));
    }

    #[test]
    fn reserve_mode_setting() {
        let mut h = make(&["b"]);
        h.run_for(3);
        h.cfg.update_setting("watch_mode", serde_json::json!("reserva"));
        h.run_for(25);
        assert_eq!(h.st().watch_calls.last().unwrap(), &("b".to_string(), true));
        assert_eq!(h.mode(), "reserva");
    }

    #[test]
    fn title_boost_default_words() {
        let st = Settings::default();
        assert_eq!(title_boost("LIVE COINS 2X !rubinot", &st), 2);
        assert_eq!(title_boost("evento x3 hoje", &st), 3);
        assert_eq!(title_boost("live em DOBRO", &st), 2);
        assert_eq!(title_boost("!6x1 !rubinot", &st), 0);
        assert_eq!(title_boost("MS 1500 !rubinot", &st), 0);
        assert_eq!(title_boost("x2 e 3x", &st), 3);
        assert_eq!(title_boost("BOOSTADO hoje", &st), 2);
        assert_eq!(title_boost("boosts", &st), 0);
    }

    #[test]
    fn title_boost_custom_words() {
        let mut st = Settings { boost_words_2x: "Evento Especial, promoção".into(), boost_words_3x: String::new(), ..Default::default() };
        assert_eq!(title_boost("evento especial hoje !rubinot", &st), 2);
        assert_eq!(title_boost("PROMOÇÃO!", &st), 2);
        assert_eq!(title_boost("evento hoje especial", &st), 0, "frase precisa das palavras em sequência");
        assert_eq!(title_boost("3x hoje", &st), 0, "lista de 3x esvaziada pelo usuário");
        st.title_boost = false;
        assert_eq!(title_boost("promoção", &st), 0);
    }

    #[test]
    fn boost_priority() {
        let mut h = make(&["b", "c"]);
        h.run_for(3);
        assert_eq!(h.current(), Some("b"));
        h.st().titles.insert("c".into(), "!rubinot 2x live coins".into());
        h.m.poke();
        h.run_for(2);
        assert_eq!(h.current(), Some("c"));
        h.cfg.update_setting("title_boost", serde_json::json!(false));
        h.m.poke();
        h.run_for(2);
        assert_eq!(h.current(), Some("b"));
        let real_now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs_f64();
        h.cfg.set_boost("c", Some(real_now + 3600.0));
        h.m.poke();
        h.run_for(2);
        assert_eq!(h.current(), Some("c"));
        h.cfg.set_boost("c", None);
        h.m.poke();
        h.run_for(2);
        assert_eq!(h.current(), Some("b"));
    }

    // ---- Review Focus
    #[test]
    fn auth_error_reconnects() {
        let mut h = make(&["b"]);
        h.run_for(3);
        assert_eq!(h.current(), Some("b"));
        let calls = h.st().validate_calls;
        h.st().streams_err_once = Some(TwitchError::Auth("401".into()));
        h.m.poke();
        h.run_for(3);
        assert!(h.st().validate_calls > calls, "deve reautenticar");
        h.m.poke();
        h.run_for(2);
        assert_eq!(h.current(), Some("b"));
        assert!(!h.m.auth_failed);
    }

    #[test]
    fn watch_auth_error_reconnects() {
        let mut h = make(&["b"]);
        h.run_for(3);
        assert_eq!(h.current(), Some("b"));
        let calls = h.st().validate_calls;
        h.st().watch_err_once = Some(TwitchError::Auth("401".into()));
        h.run_for(25);
        assert!(h.st().validate_calls > calls, "401 ao assistir deve reautenticar");
        h.run_for(25);
        assert_eq!(h.current(), Some("b"));
        assert!(!h.m.auth_failed);
    }

    #[test]
    fn watch_gql_error_backs_off() {
        let mut h = make(&["b"]);
        h.run_for(3);
        h.st().watch_err_once = Some(TwitchError::Gql("PersistedQueryNotFound (PlaybackAccessToken)".into()));
        h.run_for(20);
        let now = *h.clock.lock().unwrap();
        assert!(h.m.retry_at > now - 10.0, "erro de GQL ao assistir deve esperar 10 s como os outros erros");
        h.run_for(15);
        assert_eq!(h.current(), Some("b"));
    }

    #[test]
    fn network_down_retries() {
        let mut h = make(&["b"]);
        h.st().validate_err = Some(TwitchError::Net("sem rede".into()));
        h.run_for(1);
        let snap = h.m.snapshot();
        assert_eq!(snap.state, "erro");
        assert!(snap.text.starts_with("Sem conexão com a Twitch"), "{}", snap.text);
        assert!(!h.m.auth_failed);
        let calls = h.st().validate_calls;
        h.run_for(10);
        assert_eq!(h.st().validate_calls, calls, "espera 30 s antes de tentar de novo");
        h.st().validate_err = None;
        h.run_for(25);
        assert_eq!(h.current(), Some("b"));
    }

    #[test]
    fn removed_channel_stops() {
        let mut h = make(&["b"]);
        h.run_for(3);
        assert_eq!(h.current(), Some("b"));
        h.cfg.set_channels(&[]);
        h.m.poke();
        h.run_for(2);
        assert_eq!(h.current(), None);
        assert_eq!(h.m.snapshot().text, "Adicione canais na aba Canais.");
    }
}
