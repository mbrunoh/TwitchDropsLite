//! Cliente HTTP real da Twitch (ureq + TLS do Windows).

use super::*;
use serde_json::json;
use std::sync::OnceLock;
use std::time::Duration;
use ureq::ResponseExt as _;

const TIMEOUT: Duration = Duration::from_secs(15);

/// Agent com rustls (o TLS nativo do Windows recebe `data: {}` da GQL), cookies e sem erro em 4xx/5xx.
pub fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(TIMEOUT))
        .user_agent(ureq::config::AutoHeaderValue::None)
        .build()
        .new_agent()
}

/// Hex aleatório (não criptográfico) usando o hasher aleatório da std.
pub fn rand_hex(n: usize) -> String {
    use std::hash::{BuildHasher, Hasher};
    use std::sync::atomic::{AtomicU64, Ordering};
    static CTR: AtomicU64 = AtomicU64::new(0);
    let mut out = String::with_capacity(n + 16);
    while out.len() < n {
        let mut h = std::collections::hash_map::RandomState::new().build_hasher();
        h.write_u64(CTR.fetch_add(1, Ordering::Relaxed));
        h.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0));
        out.push_str(&format!("{:016x}", h.finish()));
    }
    out.truncate(n);
    out
}

fn rand_range(lo: u64, hi: u64) -> u64 {
    lo + u64::from_str_radix(&rand_hex(12), 16).unwrap_or(0) % (hi - lo)
}

/// Valor de um cookie a partir dos cabeçalhos Set-Cookie.
pub fn cookie_value<'a>(set_cookies: impl Iterator<Item = &'a str>, name: &str) -> Option<String> {
    set_cookies
        .filter_map(|c| c.split(';').next())
        .filter_map(|kv| kv.split_once('='))
        .find(|(k, _)| k.trim() == name)
        .map(|(_, v)| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

/// URL do spade no HTML/JS da twitch.tv: `"spade_?url": ?"(https://[.\w\-/]+)"` (sem regex).
pub fn find_spade(text: &str) -> Option<String> {
    let lower = text.to_ascii_lowercase();
    let mut from = 0;
    while let Some(i) = lower[from..].find("\"spade") {
        let start = from + i + 6;
        from = start;
        let rest = &lower[start..];
        let rest = rest.strip_prefix('_').unwrap_or(rest);
        let Some(rest) = rest.strip_prefix("url\":") else { continue };
        let rest = rest.strip_prefix(' ').unwrap_or(rest);
        let Some(rest) = rest.strip_prefix("\"https://") else { continue };
        let off = text.len() - rest.len() - "https://".len();
        let tail: String = text[off + 8..]
            .chars()
            .take_while(|c| c.is_alphanumeric() || matches!(c, '.' | '_' | '-' | '/'))
            .collect();
        if text[off + 8 + tail.len()..].starts_with('"') && !tail.is_empty() {
            return Some(format!("https://{tail}"));
        }
    }
    None
}

/// `src="(https://[\w.]+/config/settings\.[0-9a-f]{32}\.js)"`
pub fn find_settings_js(html: &str) -> Option<String> {
    let mut from = 0;
    while let Some(i) = html[from..].find("src=\"https://") {
        let start = from + i + 5;
        from = start;
        let Some(end) = html[start..].find('"') else { break };
        let url = &html[start..start + end];
        let after_host = &url[8..];
        let Some(slash) = after_host.find('/') else { continue };
        let host = &after_host[..slash];
        let path = &after_host[slash..];
        let ok_host = !host.is_empty() && host.chars().all(|c| c.is_alphanumeric() || c == '.' || c == '_');
        let hex = path.strip_prefix("/config/settings.").and_then(|p| p.strip_suffix(".js"));
        if ok_host && hex.is_some_and(|h| h.len() == 32 && h.chars().all(|c| c.is_ascii_hexdigit())) {
            return Some(url.to_string());
        }
    }
    None
}

fn base_headers(req: ureq::RequestBuilder<ureq::typestate::WithBody>) -> ureq::RequestBuilder<ureq::typestate::WithBody> {
    req.header("Accept", "*/*")
        .header("Accept-Language", "en-US")
        .header("Client-Id", CLIENT_ID)
        .header("User-Agent", USER_AGENT)
        .header("Cache-Control", "no-cache")
        .header("Pragma", "no-cache")
}

fn sleep_s(s: u64) {
    std::thread::sleep(Duration::from_secs(s));
}

fn truncate(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

/// {login, user_id, client_id} ou None se o token for inválido.
pub fn validate_token(token: &str) -> Result<Option<TokenInfo>, TwitchError> {
    let mut r = agent()
        .get("https://id.twitch.tv/oauth2/validate")
        .header("Authorization", &format!("OAuth {token}"))
        .call()
        .map_err(|e| TwitchError::Net(e.to_string()))?;
    let st = r.status().as_u16();
    if st == 401 {
        return Ok(None);
    }
    if st >= 400 {
        return Err(TwitchError::Net(format!("HTTP {st}")));
    }
    let v: Value = r.body_mut().read_json().map_err(|e| TwitchError::Net(e.to_string()))?;
    Ok(Some(TokenInfo {
        login: sval(v.get("login")),
        user_id: sval(v.get("user_id")),
        client_id: sval(v.get("client_id")),
    }))
}

pub fn refresh_token(refresh: &str) -> Option<Refreshed> {
    let req = base_headers(agent().post("https://id.twitch.tv/oauth2/token"));
    let mut r = req
        .send_form([("client_id", CLIENT_ID), ("grant_type", "refresh_token"), ("refresh_token", refresh)])
        .ok()?;
    if r.status().as_u16() != 200 {
        return None;
    }
    let v: Value = r.body_mut().read_json().ok()?;
    Some(Refreshed {
        access_token: nonempty(sval(v.get("access_token")))?,
        refresh_token: nonempty(sval(v.get("refresh_token"))),
    })
}

/// Pega o 'unique_id' que a Twitch atribui ao navegador; senão gera um aleatório.
pub fn new_device_id() -> String {
    agent()
        .get(CLIENT_URL)
        .header("User-Agent", USER_AGENT)
        .call()
        .ok()
        .and_then(|r| {
            let cookies = r.headers().get_all("set-cookie").iter().filter_map(|h| h.to_str().ok());
            cookie_value(cookies, "unique_id")
        })
        .unwrap_or_else(|| rand_hex(32))
}

pub struct TwitchClient {
    token: String,
    device_id: String,
    user_id: String,
    session_id: String,
    http: ureq::Agent,
    ops: HashMap<&'static str, (&'static str, String)>,
    raw_stream_fallback: bool,
}

impl TwitchClient {
    /// Token vazio = cliente anônimo (sem Authorization), usado para importar o time.
    pub fn new(token: &str, device_id: &str, user_id: &str, hash_overrides: &HashMap<String, String>) -> TwitchClient {
        let mut ops = HashMap::new();
        for (name, op, sha) in DEFAULT_OPS {
            let sha = hash_overrides.get(*name).filter(|h| h.len() == 64).cloned().unwrap_or_else(|| sha.to_string());
            ops.insert(*name, (*op, sha));
        }
        TwitchClient {
            token: token.into(),
            device_id: device_id.into(),
            user_id: user_id.into(),
            session_id: rand_hex(16),
            http: agent(),
            ops,
            raw_stream_fallback: false,
        }
    }

    pub(crate) fn op_payload(&self, name: &str, variables: Value) -> Value {
        let (op, sha) = &self.ops[name];
        json!({
            "operationName": op,
            "variables": variables,
            "extensions": {"persistedQuery": {"version": 1, "sha256Hash": sha}},
        })
    }

    fn gql(&mut self, payload: &Value) -> Result<Value, TwitchError> {
        let mut last = String::new();
        for attempt in 0..3u64 {
            let mut req = base_headers(self.http.post(GQL_URL))
                .header("Client-Session-Id", &self.session_id)
                .header("X-Device-Id", &self.device_id)
                .header("Origin", CLIENT_URL)
                .header("Referer", CLIENT_URL);
            if !self.token.is_empty() {
                req = req.header("Authorization", &format!("OAuth {}", self.token));
            }
            let body = serde_json::to_string(payload).unwrap_or_default();
            let mut r = match req.header("Content-Type", "application/json").send(body.as_str()) {
                Ok(r) => r,
                Err(e) => {
                    last = e.to_string();
                    sleep_s(2 + attempt * 3);
                    continue;
                }
            };
            let st = r.status().as_u16();
            if st == 401 {
                return Err(TwitchError::Auth("Token rejeitado pela Twitch (401)".into()));
            }
            if st >= 500 || st == 429 {
                last = format!("HTTP {st}");
                sleep_s(3 + attempt * 5);
                continue;
            }
            let text = match r.body_mut().read_to_string() {
                Ok(t) => t,
                Err(e) => {
                    last = e.to_string();
                    sleep_s(2 + attempt * 3);
                    continue;
                }
            };
            let data: Value = serde_json::from_str(&text)
                .map_err(|_| TwitchError::Gql(format!("Resposta inválida da GQL: {}", truncate(&text, 200))))?;
            match check_gql(&data)? {
                GqlCheck::Ok => return Ok(data),
                GqlCheck::Retry => {
                    last = "erro temporário da GQL".into();
                    sleep_s(3 + attempt * 5);
                }
            }
        }
        Err(TwitchError::Net(format!("Falha de rede/GQL: {last}")))
    }

    fn op(&mut self, name: &str, variables: Value) -> Result<Value, TwitchError> {
        let p = self.op_payload(name, variables);
        self.gql(&p)
    }

    /// Erro de rede/GQL vira Err (o Python propagava a exceção; não é "offline").
    fn lowest_playlist(&mut self, login: &str, video_only: bool) -> Result<Option<String>, TwitchError> {
        let resp = self.op("PlaybackAccessToken", json!({"isLive": true, "isVod": false, "login": login,
                "platform": "web", "playerType": "site", "vodID": ""}))?;
        let tok = obj(obj(Some(&resp), "data"), "streamPlaybackAccessToken");
        let Some(value) = nonempty(sval(obj(tok, "value"))) else { return Ok(None) };
        let sig = sval(obj(tok, "signature"));
        let p = rand_range(100_000, 9_999_999).to_string();
        let net = |e: ureq::Error| TwitchError::Net(e.to_string());
        let mut r = self
            .http
            .get(format!("https://usher.ttvnw.net/api/channel/hls/{login}.m3u8"))
            .query("sig", &sig)
            .query("token", &value)
            .query("allow_source", "true")
            .query("p", &p)
            .query("player_backend", "mediaplayer")
            .header("User-Agent", USER_AGENT)
            .call()
            .map_err(net)?;
        let url = r.get_uri().to_string();
        let text = r.body_mut().read_to_string().map_err(net)?;
        if r.status().as_u16() != 200 || !text.contains("#EXTM3U") {
            return Ok(None);
        }
        Ok(pick_lowest_variant(&text, &url, video_only))
    }

    fn spade_url(&self) -> String {
        static URL: OnceLock<String> = OnceLock::new();
        URL.get_or_init(|| {
            let get = |u: &str| -> Option<String> {
                self.http.get(u).header("User-Agent", BROWSER_UA).call().ok()?.body_mut().read_to_string().ok()
            };
            let found = get(CLIENT_URL).and_then(|html| {
                find_spade(&html).or_else(|| find_settings_js(&html).and_then(|js| get(&js)).and_then(|t| find_spade(&t)))
            });
            found.unwrap_or_else(|| "https://spade.twitch.tv/track".into())
        })
        .clone()
    }
}

impl Api for TwitchClient {
    fn token(&self) -> String {
        self.token.clone()
    }

    fn streams(&mut self, logins: &[String]) -> Result<HashMap<String, StreamInfo>, TwitchError> {
        let mut out = HashMap::new();
        for chunk in logins.chunks(20) {
            if !self.raw_stream_fallback {
                let payload: Vec<Value> = chunk.iter().map(|c| self.op_payload("StreamInfo", json!({"channel": c}))).collect();
                match self.gql(&Value::Array(payload)) {
                    Ok(resp) => {
                        for (i, login) in chunk.iter().enumerate() {
                            let user = obj(obj(resp.get(i), "data"), "user");
                            out.insert(login.clone(), parse_stream(login, user));
                        }
                        continue;
                    }
                    Err(TwitchError::Gql(m)) if m.contains("PersistedQueryNotFound") => {
                        log::warn!(target: "twitch", "Hash de StreamInfo desatualizado; usando consulta alternativa.");
                        self.raw_stream_fallback = true;
                    }
                    Err(e) => return Err(e),
                }
            }
            let payload: Vec<Value> = chunk.iter().map(|c| json!({"query": RAW_STREAM_QUERY, "variables": {"channel": c}})).collect();
            let resp = self.gql(&Value::Array(payload))?;
            for (i, login) in chunk.iter().enumerate() {
                let user = obj(obj(resp.get(i), "data"), "user");
                out.insert(login.clone(), parse_stream(login, user));
            }
        }
        Ok(out)
    }

    fn watch_tick(&mut self, sess: &mut WatchSession, full: bool) -> Result<Tick, TwitchError> {
        let login = sess.login.clone();
        for _ in 0..2 {
            if sess.playlist.is_none() || sess.playlist_full != full {
                sess.playlist = self.lowest_playlist(&login, full)?;
                sess.playlist_full = full;
                if sess.playlist.is_none() {
                    return Ok(Tick::Offline);
                }
            }
            let pl = sess.playlist.clone().unwrap_or_default();
            let Ok(mut r) = self.http.get(&pl).header("Connection", "close").header("User-Agent", USER_AGENT).call() else {
                return Ok(Tick::Erro);
            };
            let url = r.get_uri().to_string();
            let st = r.status().as_u16();
            let text = r.body_mut().read_to_string().unwrap_or_default();
            if st >= 400 || !text.contains("#EXTM3U") {
                sess.playlist = None; // token expirou ou live caiu: tenta renovar uma vez
                continue;
            }
            let segments: Vec<String> = text
                .lines()
                .map(str::trim)
                .filter(|l| !l.is_empty() && !l.starts_with('#'))
                .map(|l| join_url(&url, l))
                .collect();
            if segments.is_empty() {
                return Ok(Tick::Erro);
            }
            let mut ok = true;
            if !full {
                for seg in &segments[segments.len().saturating_sub(6)..] {
                    ok &= self.http.head(seg).header("User-Agent", USER_AGENT).call().is_ok_and(|h| h.status().as_u16() == 200);
                }
            } else {
                let mut new: Vec<&String> = segments.iter().filter(|s| !sess.seen.contains(s)).collect();
                if new.is_empty() {
                    new = vec![&segments[segments.len() - 1]];
                }
                for seg in new {
                    ok &= match self.http.get(seg).header("User-Agent", USER_AGENT).call() {
                        Ok(mut g) => {
                            let good = g.status().as_u16() == 200;
                            // descarta os bytes sem acumular
                            let copied = std::io::copy(&mut g.body_mut().as_reader(), &mut std::io::sink()).is_ok();
                            good && copied
                        }
                        Err(_) => false,
                    };
                    sess.seen.push(seg.clone());
                }
                let extra = sess.seen.len().saturating_sub(60);
                sess.seen.drain(..extra);
            }
            return Ok(if ok { Tick::Ok } else { Tick::Erro });
        }
        Ok(Tick::Offline)
    }

    fn minute_watched(&mut self, info: &StreamInfo) -> bool {
        if info.broadcast_id.as_deref().unwrap_or("").is_empty() || info.id.as_deref().unwrap_or("").is_empty() {
            return false;
        }
        let data = minute_watched_payload(info, &self.user_id, &iso_utc(&crate::logbuf::utc_now()));
        let url = self.spade_url();
        self.http
            .post(&url)
            .header("User-Agent", USER_AGENT)
            .send_form([("data", data.as_str())])
            .is_ok_and(|r| matches!(r.status().as_u16(), 200 | 204))
    }

    fn current_drop(&mut self, channel_id: &str) -> Result<Option<CurrentDrop>, TwitchError> {
        let resp = self.op("CurrentDrop", json!({"channelID": channel_id, "channelLogin": ""}))?;
        Ok(parse_current_drop(&resp))
    }

    fn inventory(&mut self) -> Result<Vec<Campaign>, TwitchError> {
        let resp = self.op("Inventory", json!({"fetchRewardCampaigns": false}))?;
        Ok(parse_inventory(&resp))
    }

    fn claim_drop(&mut self, instance_id: &str) -> Result<bool, TwitchError> {
        let resp = self.op("ClaimDrop", json!({"input": {"dropInstanceID": instance_id}}))?;
        let Some(res) = obj(obj(Some(&resp), "data"), "claimDropRewards").filter(|r| r.as_object().is_some_and(|o| !o.is_empty())) else {
            return Ok(false);
        };
        Ok(match obj(Some(res), "status") {
            None => true,
            Some(s) => matches!(s.as_str(), Some("ELIGIBLE_FOR_ALL" | "DROP_INSTANCE_ALREADY_CLAIMED")),
        })
    }

    fn points_context(&mut self, login: &str) -> Result<PointsCtx, TwitchError> {
        let resp = self.op("ChannelPointsContext", json!({"channelLogin": login}))?;
        Ok(parse_points(&resp))
    }

    fn claim_points(&mut self, channel_id: &str, claim_id: &str) -> Result<bool, TwitchError> {
        let resp = self.op("ClaimCommunityPoints", json!({"input": {"channelID": channel_id, "claimID": claim_id}}))?;
        let err = obj(obj(obj(Some(&resp), "data"), "claimCommunityPoints"), "error");
        Ok(err.is_none_or(|e| e.as_str() == Some("") || e.as_bool() == Some(false)))
    }

    fn team_members(&mut self, team: &str) -> Result<Vec<String>, TwitchError> {
        let q = "query($name:String!,$after:Cursor){team(name:$name){members(first:100,after:$after){edges{cursor node{login}} pageInfo{hasNextPage}}}}";
        let mut out = Vec::new();
        let mut after = Value::Null;
        for _ in 0..10 {
            let resp = self.gql(&json!({"query": q, "variables": {"name": team, "after": after}}))?;
            let members = obj(obj(obj(Some(&resp), "data"), "team"), "members");
            let edges = obj(members, "edges").and_then(Value::as_array).cloned().unwrap_or_default();
            out.extend(edges.iter().filter_map(|e| obj(obj(Some(e), "node"), "login").and_then(Value::as_str)).map(str::to_lowercase));
            let more = obj(obj(members, "pageInfo"), "hasNextPage").and_then(Value::as_bool).unwrap_or(false);
            if !more || edges.is_empty() {
                break;
            }
            after = edges.last().and_then(|e| e.get("cursor")).cloned().unwrap_or(Value::Null);
        }
        Ok(out)
    }
}

#[cfg(test)]
mod live {
    use super::*;

    /// Rede real: `cargo test -- --ignored live_smoke --nocapture` (TDL_TOKEN opcional).
    #[test]
    #[ignore]
    fn live_smoke() {
        assert_eq!(validate_token("tokeninvalido123"), Ok(None));
        if let Ok(t) = std::env::var("TDL_TOKEN") {
            println!("validate: {:?}", validate_token(&t));
        }
        let mut c = TwitchClient::new("", &new_device_id(), "0", &HashMap::new());
        let s = c.streams(&["gaules".into(), "nao_existe_xyz_123456".into()]).unwrap();
        println!("gaules: live={} exists={} game={:?}", s["gaules"].live, s["gaules"].exists, s["gaules"].game);
        assert!(s["gaules"].exists);
        assert!(!s["nao_existe_xyz_123456"].exists);
        let team = c.team_members("rubinot").unwrap();
        println!("time rubinot: {} membros", team.len());
        println!("spade: {}", c.spade_url());
    }
}
