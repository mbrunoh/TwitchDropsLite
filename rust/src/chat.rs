//! Presença no chat da Twitch (somente leitura, nunca envia mensagens).
//! Sistemas como as Live Coins do RubinOT identificam quem assiste pela lista do chat.

use crate::miner::ChatLink;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};
use tungstenite::stream::MaybeTlsStream;
use tungstenite::Message;

const IRC_URL: &str = "wss://irc-ws.chat.twitch.tv:443";

#[derive(Debug, PartialEq, Eq)]
pub enum ChatEvent {
    Pong(String),
    Welcome,
    AuthFailed,
    Reconnect,
    Other,
}

pub fn handle_line(line: &str) -> ChatEvent {
    if let Some(rest) = line.strip_prefix("PING") {
        ChatEvent::Pong(format!("PONG{rest}"))
    } else if line.contains(" 001 ") {
        ChatEvent::Welcome
    } else if line.contains("Login authentication failed") || line.contains("Improperly formatted auth") {
        ChatEvent::AuthFailed
    } else if line.contains(" RECONNECT") {
        ChatEvent::Reconnect
    } else {
        ChatEvent::Other
    }
}

/// Comandos para ir de `joined` para `want`, e o novo `joined`.
pub fn join_plan(want: Option<&str>, joined: Option<&str>) -> (Vec<String>, Option<String>) {
    if want == joined {
        return (vec![], joined.map(str::to_string));
    }
    let mut cmds = Vec::new();
    if let Some(j) = joined {
        cmds.push(format!("PART #{j}"));
    }
    if let Some(w) = want {
        cmds.push(format!("JOIN #{w}"));
    }
    (cmds, want.map(str::to_string))
}

#[derive(Default)]
struct Inner {
    want: Mutex<Option<String>>,
    joined: Mutex<Option<String>>,
    connected: AtomicBool,
    auth_failed: AtomicBool,
    stop: AtomicBool,
    cv: Condvar,
    cv_m: Mutex<()>,
}

impl Inner {
    /// Espera até `secs` ou até `stop`.
    fn wait(&self, secs: u64) {
        let g = self.cv_m.lock().unwrap_or_else(|e| e.into_inner());
        let _ = self.cv.wait_timeout_while(g, Duration::from_secs(secs), |_| !self.stop.load(Ordering::Relaxed));
    }
}

pub struct ChatPresence {
    inner: Arc<Inner>,
}

type Ws = tungstenite::WebSocket<MaybeTlsStream<std::net::TcpStream>>;

/// Conecta com limite de tempo na conexão e no handshake (TLS + WebSocket).
fn connect(url: &str, timeout: Duration) -> Result<Ws, String> {
    use std::net::ToSocketAddrs;
    let host = url.split("://").nth(1).unwrap_or(url);
    let addr = host.to_socket_addrs().map_err(|e| e.to_string())?.next().ok_or("endereço do chat não encontrado")?;
    let tcp = std::net::TcpStream::connect_timeout(&addr, timeout).map_err(|e| e.to_string())?;
    tcp.set_read_timeout(Some(timeout)).map_err(|e| e.to_string())?;
    tcp.set_write_timeout(Some(timeout)).map_err(|e| e.to_string())?;
    let (ws, _) = tungstenite::client_tls_with_config(url, tcp, None, None).map_err(|e| e.to_string())?;
    Ok(ws)
}

fn session(inner: &Inner, login: &str, token: &Mutex<String>) -> Result<(), String> {
    let mut ws = connect(IRC_URL, Duration::from_secs(15))?;
    let tcp = match ws.get_mut() {
        MaybeTlsStream::Plain(s) => s,
        MaybeTlsStream::Rustls(s) => s.get_mut(),
        _ => return Err("stream inesperado".into()),
    };
    tcp.set_read_timeout(Some(Duration::from_secs(5))).map_err(|e| e.to_string())?;
    let send = |ws: &mut Ws, s: String| ws.send(Message::Text(s.into())).map_err(|e| e.to_string());
    let tok = token.lock().map(|t| t.clone()).unwrap_or_default();
    send(&mut ws, "CAP REQ :twitch.tv/membership".into())?;
    send(&mut ws, format!("PASS oauth:{tok}"))?;
    send(&mut ws, format!("NICK {login}"))?;
    let (mut last_rx, mut last_ping) = (Instant::now(), Instant::now());
    let mut welcomed = false;
    let result = loop {
        if inner.stop.load(Ordering::Relaxed) {
            break Ok(());
        }
        if welcomed {
            let want = inner.want.lock().map(|w| w.clone()).unwrap_or(None);
            let joined = inner.joined.lock().map(|j| j.clone()).unwrap_or(None);
            if want != joined {
                let (cmds, now_joined) = join_plan(want.as_deref(), joined.as_deref());
                for c in cmds {
                    send(&mut ws, c)?;
                }
                if let Some(j) = &joined {
                    log::info!(target: login, "Saiu do chat de {j}.");
                }
                if let Some(w) = &now_joined {
                    log::info!(target: login, "Entrou no chat de {w}.");
                }
                *inner.joined.lock().unwrap_or_else(|e| e.into_inner()) = now_joined;
                if want.is_none() {
                    break Ok(()); // nada para assistir: desconecta
                }
            }
        }
        if last_ping.elapsed() > Duration::from_secs(240) {
            send(&mut ws, "PING :tmi.twitch.tv".into())?;
            last_ping = Instant::now();
        }
        if last_rx.elapsed() > Duration::from_secs(360) {
            break Err("sem resposta do chat".into());
        }
        let msg = match ws.read() {
            Ok(m) => m,
            Err(tungstenite::Error::Io(e))
                if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) =>
            {
                continue
            }
            Err(e) => break Err(e.to_string()),
        };
        last_rx = Instant::now();
        let text = match msg {
            Message::Text(t) => t.to_string(),
            Message::Close(_) => break Err("conexão fechada".into()),
            _ => continue,
        };
        for line in text.split("\r\n").filter(|l| !l.is_empty()) {
            match handle_line(line) {
                ChatEvent::Pong(p) => send(&mut ws, p)?,
                ChatEvent::Welcome => {
                    welcomed = true;
                    inner.connected.store(true, Ordering::Relaxed);
                }
                ChatEvent::AuthFailed => {
                    inner.auth_failed.store(true, Ordering::Relaxed);
                    return Err("autenticação do chat falhou".into());
                }
                ChatEvent::Reconnect => return Err("servidor pediu reconexão".into()),
                ChatEvent::Other => {}
            }
        }
    };
    let _ = ws.close(None);
    result
}

impl ChatPresence {
    pub fn start(login: &str, token: Arc<Mutex<String>>) -> ChatPresence {
        let inner = Arc::new(Inner::default());
        let me = inner.clone();
        let login = login.to_lowercase();
        let spawned = std::thread::Builder::new().name(format!("chat-{login}")).stack_size(256 * 1024).spawn(move || {
            let mut backoff = 5;
            while !me.stop.load(Ordering::Relaxed) {
                if me.want.lock().map(|w| w.is_none()).unwrap_or(true) {
                    me.wait(2);
                    continue;
                }
                match session(&me, &login, &token) {
                    Ok(()) => backoff = 5,
                    Err(e) => log::debug!(target: login.as_str(), "Chat desconectado: {e}"),
                }
                me.connected.store(false, Ordering::Relaxed);
                *me.joined.lock().unwrap_or_else(|e| e.into_inner()) = None;
                if me.auth_failed.load(Ordering::Relaxed) {
                    log::warn!(target: login.as_str(), "O chat recusou o login desta conta. Tentando de novo em 10 min.");
                    me.wait(600);
                    me.auth_failed.store(false, Ordering::Relaxed);
                } else {
                    me.wait(backoff);
                    backoff = (backoff * 2).min(120);
                }
            }
        });
        if let Err(e) = spawned {
            log::error!(target: "app", "Não consegui iniciar o chat: {e}");
        }
        ChatPresence { inner }
    }
}

impl ChatLink for ChatPresence {
    fn set_channel(&self, ch: Option<&str>) {
        *self.inner.want.lock().unwrap_or_else(|e| e.into_inner()) = ch.map(str::to_lowercase);
    }

    fn joined(&self) -> Option<String> {
        if self.inner.connected.load(Ordering::Relaxed) {
            self.inner.joined.lock().ok().and_then(|j| j.clone())
        } else {
            None
        }
    }

    fn auth_failed(&self) -> bool {
        self.inner.auth_failed.load(Ordering::Relaxed)
    }

    fn stop(&self) {
        self.inner.stop.store(true, Ordering::Relaxed);
        self.inner.cv.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn handle_line_works() {
        assert_eq!(handle_line("PING :tmi.twitch.tv"), ChatEvent::Pong("PONG :tmi.twitch.tv".into()));
        assert_eq!(handle_line(":tmi.twitch.tv 001 conta :Welcome, GLHF!"), ChatEvent::Welcome);
        assert_eq!(handle_line(":tmi.twitch.tv NOTICE * :Login authentication failed"), ChatEvent::AuthFailed);
        assert_eq!(handle_line(":tmi.twitch.tv NOTICE * :Improperly formatted auth"), ChatEvent::AuthFailed);
        assert_eq!(handle_line(":tmi.twitch.tv RECONNECT"), ChatEvent::Reconnect);
        assert_eq!(handle_line(":conta!conta@conta.tmi.twitch.tv JOIN #b"), ChatEvent::Other);
    }

    #[test]
    fn join_plan_works() {
        assert_eq!(join_plan(Some("b"), Some("a")), (vec!["PART #a".to_string(), "JOIN #b".to_string()], Some("b".to_string())));
        assert_eq!(join_plan(None, Some("a")), (vec!["PART #a".to_string()], None));
        assert_eq!(join_plan(Some("a"), Some("a")), (vec![], Some("a".to_string())));
        assert_eq!(join_plan(Some("a"), None), (vec!["JOIN #a".to_string()], Some("a".to_string())));
    }

    #[test]
    fn connect_gives_up_when_server_is_silent() {
        let srv = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = srv.local_addr().unwrap().port();
        std::thread::spawn(move || {
            let _conns: Vec<_> = srv.incoming().take(1).collect(); // aceita e nunca responde
            std::thread::sleep(std::time::Duration::from_secs(30));
        });
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(connect(&format!("wss://127.0.0.1:{port}"), std::time::Duration::from_secs(1)).is_err());
        });
        assert_eq!(rx.recv_timeout(std::time::Duration::from_secs(5)), Ok(true), "handshake sem resposta não pode travar a thread do chat");
    }

    /// Rede real (login anônimo justinfan): `cargo test -- --ignored live_chat --nocapture`.
    #[test]
    #[ignore]
    fn live_chat() {
        let c = ChatPresence::start("justinfan54321", std::sync::Arc::new(std::sync::Mutex::new("x".into())));
        c.set_channel(Some("Gaules"));
        let t = std::time::Instant::now();
        while c.joined().is_none() && t.elapsed() < std::time::Duration::from_secs(20) {
            std::thread::sleep(std::time::Duration::from_millis(200));
        }
        println!("joined={:?} em {:?}", c.joined(), t.elapsed());
        assert_eq!(c.joined().as_deref(), Some("gaules"));
        c.stop();
    }

    #[test]
    fn stop_and_state_without_network() {
        let c = ChatPresence::start("Conta", std::sync::Arc::new(std::sync::Mutex::new("tok".into())));
        c.set_channel(None);
        assert_eq!(c.joined(), None);
        assert!(!c.auth_failed());
        c.stop();
    }
}
