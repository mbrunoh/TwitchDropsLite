//! Um "minerador" por conta: escolhe o canal, mantém a visualização, resgata drops e pontos.

use crate::config::{decrypt, Config, Settings};
use crate::twitch::{self, Api, Campaign, Refreshed, StreamInfo, Tick, TokenInfo, TwitchError, WatchSession};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

const WATCH_INTERVAL: f64 = 20.0;
const DROP_CHECK_INTERVAL: f64 = 60.0;
const POINTS_INTERVAL: f64 = 90.0;
const INVENTORY_INTERVAL: f64 = 300.0;
const SPADE_INTERVAL: f64 = 60.0;
const VALIDATE_INTERVAL: f64 = 3600.0;

/// 3 ou 2 se o título sugere multiplicador de Live Coins; 0 caso contrário.
/// Equivale às regex do Python com limites `(?<![a-z0-9])`/`(?![a-z0-9])`.
pub fn title_boost(title: &str) -> u8 {
    let lower = title.to_lowercase();
    let words: Vec<&str> = lower.split(|c: char| !c.is_ascii_alphanumeric()).filter(|w| !w.is_empty()).collect();
    if words.iter().any(|w| matches!(*w, "3x" | "x3" | "triplo" | "triple")) {
        return 3;
    }
    if words.iter().any(|w| matches!(*w, "2x" | "x2" | "dobro" | "dobrado" | "double" | "boost" | "boosted" | "boostado")) {
        return 2;
    }
    0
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

#[derive(Clone, Debug, Default, PartialEq)]
pub struct DropView {
    pub id: String,
    pub name: String,
    pub game: String,
    pub cur: i64,
    pub req: i64,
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
    pub drop: Option<DropView>,
    pub points: Option<i64>,
    pub bonus_claimed: u32,
    pub watched_sec: u64,
    pub total_sec: u64,
    pub paused: bool,
    pub chat: &'static str,
    pub channels: HashMap<String, StreamInfo>,
    pub skipped: HashMap<String, f64>,
}

pub(crate) struct Sess {
    pub(crate) mode: String,
    pub(crate) last_progress: f64,
    pub(crate) watched: f64,
    progress_key: Option<(String, i64)>,
    progress_known: bool,
    pub(crate) drop: Option<DropView>,
    channel_id: Option<String>,
    watch: WatchSession,
}

#[derive(Default)]
struct Timers {
    online: f64,
    watch: f64,
    drop: f64,
    points: f64,
    inv: f64,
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
    inventory: Vec<Campaign>,
    drop_names: HashMap<String, (String, String)>,
    pub(crate) drops_claimed: u32,
    pub(crate) bonus_claimed: u32,
    points_balance: Option<i64>,
    total_watched: f64,
    state: String,
    state_text: String,
    inv_signal: Option<Vec<(String, i64, bool)>>,
    claim_failures: HashSet<String>,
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
            inventory: Vec::new(),
            drop_names: HashMap::new(),
            drops_claimed: 0,
            bonus_claimed: 0,
            points_balance: None,
            total_watched: 0.0,
            state: "iniciando".into(),
            state_text: "Iniciando…".into(),
            inv_signal: None,
            claim_failures: HashSet::new(),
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
            drop: s.and_then(|s| s.drop.clone()),
            points: self.points_balance,
            bonus_claimed: self.bonus_claimed,
            watched_sec: s.map(|s| s.watched as u64).unwrap_or(0),
            total_sec: self.total_watched as u64,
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
        if now >= self.t.inv {
            self.t.inv = now + INVENTORY_INTERVAL;
            self.refresh_inventory(st.auto_claim_drops)?;
        }
        if self.paused.load(Ordering::Relaxed) {
            self.set_state("pausado", "Pausado");
            return Ok(());
        }
        if self.current.is_none() {
            return Ok(());
        }
        if !st.stall_skip {
            let desired = if st.watch_mode == "reserva" { "reserva" } else { "leve" };
            if let Some(s) = self.sess.as_mut().filter(|s| s.mode != desired) {
                s.mode = desired.into();
                s.watch.playlist = None;
                log::info!(target: self.login.as_str(), "Modo de visualização: {desired}.");
            }
        }
        if now >= self.t.watch {
            self.t.watch = now + WATCH_INTERVAL;
            self.watch();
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
        if now >= self.t.drop {
            self.t.drop = now + DROP_CHECK_INTERVAL;
            self.check_drop(&st)?;
        }
        if st.auto_claim_points && now >= self.t.points {
            self.t.points = now + POINTS_INTERVAL;
            self.check_points()?;
        }
        if st.stall_skip {
            self.check_stall(&st);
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
            last_progress: now,
            watched: 0.0,
            progress_key: None,
            progress_known: false,
            drop: None,
            channel_id: self.channels.get(&target).and_then(|i| i.id.clone()).filter(|i| !i.is_empty()),
            watch: WatchSession { login: target.clone(), ..Default::default() },
        });
        self.points_balance = None;
        let prio = order.iter().position(|c| *c == target).map(|i| i + 1).unwrap_or(0);
        let why = match self.rank(&target, &boosts, st.title_boost) {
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
        self.t.drop = now + DROP_CHECK_INTERVAL;
        self.t.points = now + 10.0;
        self.t.spade = now + 5.0;
        if let Some(c) = &self.chat {
            c.set_channel(Some(&target));
        }
        self.update_watch_text();
    }

    /// 0 = boost manual, 1 = 3x no título, 2 = 2x no título, 3 = normal.
    fn rank(&self, c: &str, boosts: &HashMap<String, f64>, use_title: bool) -> u8 {
        if boosts.contains_key(c) {
            return 0;
        }
        if use_title {
            match title_boost(self.channels.get(c).map(|i| i.title.as_str()).unwrap_or("")) {
                3 => return 1,
                2 => return 2,
                _ => {}
            }
        }
        3
    }

    fn pick(&self, order: &[String], st: &Settings, boosts: &HashMap<String, f64>) -> Option<String> {
        order
            .iter()
            .enumerate()
            .filter(|(_, c)| self.eligible(c, st))
            .min_by_key(|(i, c)| (self.rank(c, boosts, st.title_boost), *i))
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
    fn watch(&mut self) {
        let (Some(client), Some(sess)) = (self.client.as_mut(), self.sess.as_mut()) else { return };
        let full = sess.mode == "reserva";
        match client.watch_tick(&mut sess.watch, full) {
            Tick::Offline => {
                let cur = self.current.clone().unwrap_or_default();
                log::info!(target: self.login.as_str(), "{cur} ficou offline.");
                if let Some(i) = self.channels.get_mut(&cur) {
                    i.live = false;
                }
                self.select_channel();
            }
            Tick::Ok => {
                sess.watched += WATCH_INTERVAL;
                self.total_watched += WATCH_INTERVAL;
            }
            Tick::Erro => {}
        }
    }

    fn mark_progress(&mut self, key: (String, i64)) {
        let now = (self.now)();
        if let Some(s) = self.sess.as_mut() {
            if s.progress_key.as_ref().is_some_and(|k| *k != key) {
                s.last_progress = now;
            }
            s.progress_key = Some(key);
            s.progress_known = true;
        }
    }

    fn check_drop(&mut self, st: &Settings) -> Result<(), TwitchError> {
        let Some(cid) = self.sess.as_ref().and_then(|s| s.channel_id.clone()) else { return Ok(()) };
        let Some(client) = self.client.as_mut() else { return Ok(()) };
        let cd = match client.current_drop(&cid) {
            Ok(cd) => cd,
            Err(TwitchError::Gql(_)) => return Ok(()),
            Err(e) => return Err(e),
        };
        let cd = cd.filter(|cd| cd.channel_id.is_empty() || cd.channel_id == cid); // sessão de outro canal: não conta
        let Some(cd) = cd else {
            if let Some(s) = self.sess.as_mut() {
                s.progress_known = true;
                s.drop = None;
            }
            return Ok(());
        };
        let (name, game) = self.drop_names.get(&cd.drop_id).cloned().unwrap_or((String::new(), cd.game.clone()));
        let Some(s) = self.sess.as_mut() else { return Ok(()) };
        let prev_cur = s.drop.as_ref().map(|d| d.cur);
        s.drop = Some(DropView {
            id: cd.drop_id.clone(),
            name: if name.is_empty() { "Drop".into() } else { name.clone() },
            game: if game.is_empty() { cd.game.clone() } else { game },
            cur: cd.cur,
            req: cd.req,
        });
        let reserva = s.mode == "reserva";
        self.mark_progress((cd.drop_id.clone(), cd.cur));
        if prev_cur.is_some_and(|p| p != cd.cur) && reserva {
            log::info!(target: self.login.as_str(), "Progresso detectado no modo reserva.");
        }
        if name.is_empty() {
            self.t.inv = 0.0; // drop novo: busca nome no inventário
        }
        if cd.req > 0 && cd.cur >= cd.req && st.auto_claim_drops {
            self.t.inv = (self.now)() + 5.0; // resgata logo
        }
        Ok(())
    }

    fn check_stall(&mut self, st: &Settings) {
        let now = (self.now)();
        let Some(s) = self.sess.as_mut().filter(|s| s.progress_known) else { return };
        let idle = now - s.last_progress;
        if s.mode == "leve" && idle >= st.fallback_after_min * 60.0 {
            s.mode = "reserva".into();
            s.watch.playlist = None;
            log::warn!(target: self.login.as_str(), "Sem progresso há {} min no modo leve: ativando modo reserva (baixa o stream na menor qualidade e descarta).", (idle / 60.0) as i64);
        }
        if idle >= st.skip_after_min * 60.0 {
            let cur = self.current.clone().unwrap_or_default();
            log::warn!(target: self.login.as_str(), "Sem progresso de drop em {cur} há {} min: pulando por {}h.", (idle / 60.0) as i64, st.skip_hours);
            self.skipped.insert(cur, now + st.skip_hours * 3600.0);
            self.select_channel();
        }
    }

    fn update_watch_text(&mut self) {
        let Some(cur) = self.current.clone() else { return };
        let info = self.channels.get(&cur);
        let mode = if self.sess.as_ref().is_some_and(|s| s.mode == "leve") { "modo leve" } else { "modo reserva (160p)" };
        let game = info.map(|i| i.game.as_str()).filter(|g| !g.is_empty()).map(|g| format!(" — {g}")).unwrap_or_default();
        let display = info.map(|i| i.display.clone()).filter(|d| !d.is_empty()).unwrap_or(cur);
        self.set_state("assistindo", format!("Assistindo {display}{game} ({mode})"));
    }

    // ------------------------------------------------------------ inventário / drops
    fn refresh_inventory(&mut self, claim: bool) -> Result<(), TwitchError> {
        let Some(client) = self.client.as_mut() else { return Ok(()) };
        let mut inv = match client.inventory() {
            Ok(inv) => inv,
            Err(TwitchError::Gql(m)) => {
                log::warn!(target: self.login.as_str(), "Não foi possível ler o inventário: {m}");
                return Ok(());
            }
            Err(e) => return Err(e),
        };
        let names: HashMap<String, (String, String)> =
            inv.iter().flat_map(|c| c.drops.iter().map(move |d| (d.id.clone(), (d.name.clone(), c.game.clone())))).collect();
        if let Some(d) = self.sess.as_mut().and_then(|s| s.drop.as_mut()) {
            if let Some((n, g)) = names.get(&d.id) {
                d.name = n.clone();
                d.game = g.clone();
            }
        }
        self.drop_names = names;
        // o inventário também serve como sinal de progresso
        let mut signal: Vec<(String, i64, bool)> = inv.iter().flat_map(|c| c.drops.iter().map(|d| (d.id.clone(), d.cur, d.claimed))).collect();
        signal.sort();
        let now = (self.now)();
        if self.current.is_some() {
            if let Some(s) = self.sess.as_mut() {
                if self.inv_signal.as_ref().is_some_and(|old| *old != signal) {
                    s.last_progress = now;
                }
                s.progress_known = true;
            }
        }
        self.inv_signal = Some(signal);
        if claim {
            for c in inv.iter_mut() {
                for d in c.drops.iter_mut() {
                    if d.claimed || d.req == 0 || d.cur < d.req {
                        continue;
                    }
                    let inst = d.instance_id.clone().unwrap_or_else(|| format!("{}#{}#{}", self.user_id, c.id, d.id));
                    if self.claim_failures.contains(&inst) {
                        continue;
                    }
                    let ok = match client.claim_drop(&inst) {
                        Ok(ok) => ok,
                        Err(TwitchError::Gql(m)) => {
                            log::warn!(target: self.login.as_str(), "Erro ao resgatar drop: {m}");
                            false
                        }
                        Err(e) => return Err(e),
                    };
                    if ok {
                        d.claimed = true;
                        self.drops_claimed += 1;
                        log::info!(target: self.login.as_str(), "Drop resgatado: {} ({})", d.name, c.game);
                    } else {
                        self.claim_failures.insert(inst);
                        log::warn!(target: self.login.as_str(), "Não consegui resgatar '{}' ({}). Resgate manualmente em twitch.tv/drops/inventory.", d.name, c.game);
                    }
                }
            }
        }
        self.inventory = inv;
        Ok(())
    }

    // ------------------------------------------------------------ pontos
    fn check_points(&mut self) -> Result<(), TwitchError> {
        let (Some(client), Some(cur)) = (self.client.as_mut(), self.current.clone()) else { return Ok(()) };
        let ctx = match client.points_context(&cur) {
            Ok(c) => c,
            Err(TwitchError::Gql(_)) => return Ok(()),
            Err(e) => return Err(e),
        };
        self.points_balance = ctx.balance;
        let cid = self.sess.as_ref().and_then(|s| s.channel_id.clone());
        if let (Some(claim_id), Some(cid)) = (ctx.claim_id, cid) {
            match client.claim_points(&cid, &claim_id) {
                Ok(true) => {
                    self.bonus_claimed += 1;
                    log::info!(target: self.login.as_str(), "Baú de pontos resgatado em {cur}.");
                }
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
        progress: HashMap<String, i64>,
        progress_frozen: bool,
        watch_calls: Vec<(String, bool)>,
        claimed: Vec<String>,
        points_claims: Vec<(String, String)>,
        inv: Vec<Campaign>,
        titles: HashMap<String, String>,
        spade: Vec<String>,
        streams_err_once: Option<TwitchError>,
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
        fn watch_tick(&mut self, sess: &mut WatchSession, full: bool) -> Tick {
            let mut s = self.0.lock().unwrap();
            s.watch_calls.push((sess.login.clone(), full));
            if !*s.live.get(&sess.login).unwrap_or(&false) {
                return Tick::Offline;
            }
            if !s.progress_frozen {
                *s.progress.entry(sess.login.clone()).or_insert(0) += 1;
            }
            Tick::Ok
        }
        fn minute_watched(&mut self, info: &StreamInfo) -> bool {
            self.0.lock().unwrap().spade.push(info.login.clone());
            true
        }
        fn current_drop(&mut self, cid: &str) -> Result<Option<CurrentDrop>, TwitchError> {
            let s = self.0.lock().unwrap();
            let login = cid.replace("id_", "");
            Ok(Some(CurrentDrop {
                drop_id: "d1".into(),
                channel_id: cid.into(),
                game: "Jogo".into(),
                cur: s.progress.get(&login).copied().unwrap_or(0) / 3,
                req: 60,
            }))
        }
        fn inventory(&mut self) -> Result<Vec<Campaign>, TwitchError> {
            Ok(self.0.lock().unwrap().inv.clone())
        }
        fn claim_drop(&mut self, inst: &str) -> Result<bool, TwitchError> {
            self.0.lock().unwrap().claimed.push(inst.into());
            Ok(true)
        }
        fn points_context(&mut self, _login: &str) -> Result<PointsCtx, TwitchError> {
            Ok(PointsCtx { balance: Some(100), claim_id: Some("bau1".into()) })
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
    fn fallback_then_skip() {
        let mut h = make(&["b", "c"]);
        h.cfg.update_setting("stall_skip", serde_json::json!(true));
        h.run_for(3);
        h.st().progress_frozen = true;
        h.run_for(13 * 60);
        assert_eq!(h.mode(), "reserva");
        assert_eq!(h.st().watch_calls.last().unwrap(), &("b".to_string(), true));
        h.run_for(18 * 60);
        assert!(h.m.skipped.contains_key("b"));
        assert_eq!(h.current(), Some("c"));
    }

    #[test]
    fn progress_keeps_light_mode() {
        let mut h = make(&["b"]);
        h.run_for(40 * 60);
        assert_eq!(h.current(), Some("b"));
        assert_eq!(h.mode(), "leve");
        assert!(h.m.sess.as_ref().unwrap().drop.as_ref().unwrap().cur > 0);
    }

    #[test]
    fn claims() {
        let mut h = make(&["b"]);
        h.run_for(3);
        let d = |id: &str, name: &str, cur| DropInfo { id: id.into(), name: name.into(), cur, req: 60, claimed: false, instance_id: None };
        h.st().inv = vec![Campaign { id: "camp".into(), name: "C".into(), game: "Jogo".into(), drops: vec![d("d1", "Skin", 60), d("d2", "Outra", 10)] }];
        h.run_for(310);
        assert_eq!(h.st().claimed, vec!["42#camp#d1".to_string()]);
        assert_eq!(h.m.drops_claimed, 1);
        assert!(!h.st().points_claims.is_empty() && h.m.bonus_claimed >= 1);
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
    fn no_skip_without_stall_option() {
        let mut h = make(&["b", "c"]);
        h.run_for(3);
        h.st().progress_frozen = true;
        h.run_for(60 * 60);
        assert_eq!(h.current(), Some("b"));
        assert_eq!(h.mode(), "leve");
        assert!(h.m.skipped.is_empty());
        assert!(h.m.sess.as_ref().unwrap().watched >= 59.0 * 60.0);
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
    }

    #[test]
    fn title_boost_regex() {
        assert_eq!(title_boost("LIVE COINS 2X !rubinot"), 2);
        assert_eq!(title_boost("evento x3 hoje"), 3);
        assert_eq!(title_boost("live em DOBRO"), 2);
        assert_eq!(title_boost("!6x1 !rubinot"), 0);
        assert_eq!(title_boost("MS 1500 !rubinot"), 0);
        assert_eq!(title_boost("x2 e 3x"), 3);
        assert_eq!(title_boost("BOOSTADO hoje"), 2);
        assert_eq!(title_boost("boosts"), 0);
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
