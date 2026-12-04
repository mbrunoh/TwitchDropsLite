//! Núcleo do app: mineradores, contas, comandos da interface e instância única.

use crate::autostart;
use crate::config::Config;
use crate::miner::{Backend, Miner, MinerHandle, Snapshot};
use crate::twitch::{self, Api as _};
use serde_json::Value;
use std::collections::HashMap;
use std::io::{Read as _, Write as _};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub const INSTANCE_PORT: u16 = 47823;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Green,
    Red,
    Muted,
}

#[derive(Debug)]
pub enum UiMsg {
    Show,
    Toast(String, Tone),
    LoginResult(bool, String),
}

pub struct App {
    pub cfg: Arc<Config>,
    pub paused: Arc<AtomicBool>,
    tx: Mutex<Sender<UiMsg>>,
    backend: Arc<dyn Backend>,
    miners: Mutex<HashMap<String, MinerHandle>>,
}

pub(crate) fn real_now() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

fn spawn(name: &str, f: impl FnOnce() + Send + 'static) {
    if let Err(e) = std::thread::Builder::new().name(name.into()).stack_size(256 * 1024).spawn(f) {
        log::error!(target: "app", "Não consegui iniciar a tarefa {name}: {e}");
    }
}

impl App {
    pub fn new(cfg: Arc<Config>, backend: Arc<dyn Backend>, tx: Sender<UiMsg>) -> Arc<App> {
        Arc::new(App {
            cfg,
            paused: Arc::new(AtomicBool::new(false)),
            tx: Mutex::new(tx),
            backend,
            miners: Mutex::new(HashMap::new()),
        })
    }

    pub fn send(&self, m: UiMsg) {
        if let Ok(tx) = self.tx.lock() {
            let _ = tx.send(m);
        }
    }

    /// Aplica o autostart e inicia os mineradores das contas ativas.
    pub fn start(&self) {
        if let Err(e) = autostart::set_enabled(self.cfg.settings().autostart) {
            log::warn!(target: "app", "Não consegui configurar a inicialização automática: {e}");
        }
        for acc in self.cfg.accounts().into_iter().filter(|a| a.enabled) {
            self.start_miner(&acc.user_id);
        }
        log::info!(target: "app", "Twitch Drops Lite iniciado. {} conta(s), {} canal(is).", self.cfg.accounts().len(), self.cfg.channels().len());
    }

    fn miners(&self) -> std::sync::MutexGuard<'_, HashMap<String, MinerHandle>> {
        self.miners.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn poke_all(&self) {
        for m in self.miners().values() {
            m.poke();
        }
    }

    // ------------------------------------------------------------ mineradores
    pub fn start_miner(&self, uid: &str) {
        self.stop_miner(uid);
        let m = Miner::new(self.cfg.clone(), uid, self.paused.clone(), self.backend.clone(), Box::new(real_now));
        self.miners().insert(uid.into(), MinerHandle::spawn(m));
    }

    pub fn stop_miner(&self, uid: &str) {
        if let Some(m) = self.miners().remove(uid) {
            m.stop();
        }
    }

    /// Snapshots na ordem das contas.
    pub fn snapshots(&self) -> Vec<Snapshot> {
        let miners = self.miners();
        self.cfg.accounts().iter().filter_map(|a| miners.get(&a.user_id).map(|m| m.snapshot())).collect()
    }

    pub fn skip_current(&self, uid: &str) {
        if let Some(m) = self.miners().get(uid) {
            m.skip_current();
        }
    }

    pub fn clear_skips(&self) {
        for m in self.miners().values() {
            m.clear_skips();
        }
        log::info!(target: "app", "Pulos limpos.");
    }

    pub fn set_channels(&self, channels: &[String]) {
        self.cfg.set_channels(channels);
        self.poke_all();
    }

    pub fn set_boost(&self, channel: &str, on: bool) {
        let hours = self.cfg.settings().boost_hours;
        self.cfg.set_boost(channel, on.then(|| real_now() + hours * 3600.0));
        if on {
            log::info!(target: "app", "Boost manual ativado em {channel} por {hours}h.");
        } else {
            log::info!(target: "app", "Boost manual removido em {channel}.");
        }
        self.poke_all();
    }

    pub fn import_team(self: &Arc<Self>) {
        let me = self.clone();
        spawn("import-team", move || {
            let team = "rubinot";
            let mut client = twitch::TwitchClient::new("", "", "0", &me.cfg.gql_hashes());
            let members = match client.team_members(team) {
                Ok(m) => m,
                Err(e) => {
                    log::warn!(target: "app", "Não consegui ler o time {team}: {e}");
                    me.send(UiMsg::Toast("Não consegui ler o time da Twitch".into(), Tone::Red));
                    return;
                }
            };
            let current = me.cfg.channels();
            let new: Vec<String> = members.iter().filter(|m| !current.contains(m)).cloned().collect();
            if !new.is_empty() {
                me.set_channels(&[current, new.clone()].concat());
            }
            log::info!(target: "app", "Time {team}: {} membros, {} adicionados ao fim da lista.", members.len(), new.len());
            me.send(if new.is_empty() {
                UiMsg::Toast("Todos os canais do time já estão na lista".into(), Tone::Muted)
            } else {
                UiMsg::Toast(format!("{} canal(is) do time adicionados", new.len()), Tone::Green)
            });
        });
    }

    pub fn toggle_pause(&self) {
        let now_paused = !self.paused.load(Ordering::Relaxed);
        self.paused.store(now_paused, Ordering::Relaxed);
        log::info!(target: "app", "{}", if now_paused { "Pausado." } else { "Retomado." });
        self.poke_all();
    }

    pub fn save_setting(&self, key: &str, value: Value) {
        self.cfg.update_setting(key, value.clone());
        if key == "autostart" {
            if let Err(e) = autostart::set_enabled(value.as_bool().unwrap_or(false)) {
                log::warn!(target: "app", "Falha ao ajustar inicialização automática: {e}");
            }
        }
    }

    // ------------------------------------------------------------ contas
    pub fn toggle_account(&self, uid: &str) {
        let Some(acc) = self.cfg.get_account(uid) else { return };
        self.cfg.set_account_enabled(uid, !acc.enabled);
        if acc.enabled {
            self.stop_miner(uid);
        } else {
            self.start_miner(uid);
        }
    }

    pub fn remove_account(&self, uid: &str) {
        self.stop_miner(uid);
        self.cfg.remove_account(uid);
    }

    pub fn login_with_text(self: &Arc<Self>, text: String) {
        let me = self.clone();
        spawn("login", move || me.report_login(me.finish_login(&text)));
    }

    fn report_login(&self, r: Result<String, String>) {
        self.send(match r {
            Ok(login) => UiMsg::LoginResult(true, format!("Conta '{login}' conectada!")),
            Err(msg) => UiMsg::LoginResult(false, msg),
        });
    }

    /// Abre `<exe> --login <arquivo>` (janela WebView2 num processo separado) e espera o token.
    pub fn login_embedded(self: &Arc<Self>) {
        let me = self.clone();
        spawn("login", move || {
            let out = std::env::temp_dir().join(format!("tdl_login_{}.txt", std::process::id()));
            let _ = std::fs::remove_file(&out);
            let run = std::env::current_exe().and_then(|exe| {
                use std::os::windows::process::CommandExt as _;
                const CREATE_NO_WINDOW: u32 = 0x0800_0000;
                std::process::Command::new(exe).arg("--login").arg(&out).creation_flags(CREATE_NO_WINDOW).status()
            });
            if let Err(e) = run {
                me.send(UiMsg::LoginResult(false, format!("Não consegui abrir a janela de login ({e}). Cole o endereço na aba Contas.")));
                return;
            }
            let token = std::fs::read_to_string(&out).map(|t| t.trim().to_string()).unwrap_or_default();
            let _ = std::fs::remove_file(&out);
            if token.is_empty() {
                me.send(UiMsg::LoginResult(false, "A janela de login foi fechada sem concluir. Tente de novo ou cole o endereço na aba Contas.".into()));
                return;
            }
            me.report_login(me.finish_login(&token));
        });
    }

    /// Valida o token colado/obtido e salva a conta. Ok(login) ou Err(mensagem para o usuário).
    pub fn finish_login(&self, text: &str) -> Result<String, String> {
        let token = twitch::extract_token(text)
            .ok_or("Não encontrei o token. Cole o endereço completo, que contém '#access_token='.")?;
        let info = match self.backend.validate(&token) {
            Err(e) => return Err(format!("Sem conexão com a Twitch: {e}")),
            Ok(None) => return Err("Token inválido ou expirado. Tente de novo.".into()),
            Ok(Some(i)) => i,
        };
        if info.client_id != twitch::CLIENT_ID {
            return Err("Esse token é de outro aplicativo. Use o link de login gerado por este programa.".into());
        }
        let device = self.cfg.get_account(&info.user_id).map(|a| a.device_id).filter(|d| !d.is_empty());
        let device = device.unwrap_or_else(|| self.backend.new_device_id());
        self.cfg.upsert_account(&info.login, &info.user_id, &device, &token, None);
        self.cfg.set_account_enabled(&info.user_id, true);
        self.start_miner(&info.user_id);
        log::info!(target: "app", "Conta {} adicionada.", info.login);
        Ok(info.login)
    }

    // ------------------------------------------------------------ ciclo de vida
    pub fn quit(&self) {
        log::info!(target: "app", "Saindo…");
        let ids: Vec<String> = self.miners().keys().cloned().collect();
        for uid in ids {
            self.stop_miner(&uid);
        }
    }
}

/// Retorna o servidor se esta for a primeira instância; senão avisa a outra ("show") e retorna None.
pub fn single_instance(port: u16, on_show: impl Fn() + Send + 'static) -> Option<TcpListener> {
    let Ok(srv) = TcpListener::bind(("127.0.0.1", port)) else {
        if let Ok(mut c) = TcpStream::connect_timeout(&([127, 0, 0, 1], port).into(), Duration::from_secs(2)) {
            let _ = c.write_all(b"show");
        }
        return None;
    };
    let listener = srv.try_clone().ok()?;
    spawn("instancia", move || {
        for mut conn in listener.incoming().flatten() {
            let mut buf = [0u8; 16];
            let _ = conn.set_read_timeout(Some(Duration::from_secs(2)));
            if let Ok(n) = conn.read(&mut buf) {
                if &buf[..n] == b"show" {
                    on_show();
                }
            }
        }
    });
    Some(srv)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{decrypt, Config};
    use crate::miner::{Backend, ChatLink};
    use crate::twitch::{Api, Refreshed, TokenInfo, TwitchError, CLIENT_ID};
    use std::collections::HashMap;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc;
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    #[test]
    fn second_instance_shows_first() {
        let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let shown = Arc::new(AtomicBool::new(false));
        let s1 = shown.clone();
        let first = single_instance(port, move || s1.store(true, Ordering::SeqCst));
        assert!(first.is_some());
        let second = single_instance(port, || panic!("a segunda instância não deve servir"));
        assert!(second.is_none());
        let t = std::time::Instant::now();
        while !shown.load(Ordering::SeqCst) && t.elapsed() < Duration::from_secs(2) {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(shown.load(Ordering::SeqCst));
    }

    struct Fake(Option<TokenInfo>);

    impl Backend for Fake {
        fn validate(&self, _t: &str) -> Result<Option<TokenInfo>, TwitchError> {
            Ok(self.0.clone())
        }
        fn refresh(&self, _r: &str) -> Option<Refreshed> {
            None
        }
        fn client(&self, _t: &str, _d: &str, _u: &str, _h: &HashMap<String, String>) -> Box<dyn Api> {
            unreachable!("o minerador não roda neste teste")
        }
        fn chat(&self, _l: &str, _t: Arc<Mutex<String>>) -> Box<dyn ChatLink> {
            unreachable!()
        }
        fn new_device_id(&self) -> String {
            "novo-dev".into()
        }
    }

    fn app_with(info: Option<TokenInfo>) -> (Arc<App>, tempfile::TempDir) {
        let d = tempfile::tempdir().unwrap();
        let cfg = Arc::new(Config::open(d.path().join("c.json")));
        let (tx, _rx) = mpsc::channel();
        (App::new(cfg, Arc::new(Fake(info)), tx), d)
    }

    fn info(client: &str) -> TokenInfo {
        TokenInfo { login: "conta".into(), user_id: "42".into(), client_id: client.into() }
    }

    const URL: &str = "https://www.twitch.tv/#access_token=abcdefghij0123456789&scope=x";

    #[test]
    fn finish_login_errors() {
        let (app, _d) = app_with(Some(info(CLIENT_ID)));
        assert_eq!(app.finish_login("oi").unwrap_err(), "Não encontrei o token. Cole o endereço completo, que contém '#access_token='.");
        let (app, _d) = app_with(Some(info("outro")));
        assert_eq!(app.finish_login(URL).unwrap_err(), "Esse token é de outro aplicativo. Use o link de login gerado por este programa.");
        let (app, _d) = app_with(None);
        assert_eq!(app.finish_login(URL).unwrap_err(), "Token inválido ou expirado. Tente de novo.");
    }

    #[test]
    fn finish_login_saves_account() {
        let (app, _d) = app_with(Some(info(CLIENT_ID)));
        app.cfg.upsert_account("conta", "42", "dev-antigo", "velho", None);
        app.cfg.set_account_enabled("42", false);
        app.paused.store(true, Ordering::Relaxed);
        assert_eq!(app.finish_login(URL).unwrap(), "conta");
        let acc = app.cfg.get_account("42").unwrap();
        assert!(acc.enabled);
        assert_eq!(acc.device_id, "dev-antigo");
        assert_eq!(decrypt(acc.token.as_deref()).as_deref(), Some("abcdefghij0123456789"));
        app.quit();
    }
}
