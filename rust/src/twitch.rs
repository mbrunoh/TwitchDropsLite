//! Comunicação com a Twitch: tipos, parsers e o cliente HTTP (client do app Android).

use serde_json::Value;
use std::collections::HashMap;

mod client;
pub use client::*;

pub const CLIENT_ID: &str = "kd1unb4b3q4t58fwlpcbzcbnm76a8fp";
pub const CLIENT_URL: &str = "https://www.twitch.tv";
pub const USER_AGENT: &str = "Dalvik/2.1.0 (Linux; U; Android 16; SM-S911B Build/TP1A.220624.014) tv.twitch.android.app/31.8.0/3108006";
pub const BROWSER_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0 Safari/537.36";
pub const GQL_URL: &str = "https://gql.twitch.tv/gql";
pub const LOGIN_URL: &str = "https://www.twitch.tv/login?client_id=kd1unb4b3q4t58fwlpcbzcbnm76a8fp&redirect_params=client_id%3Dkd1unb4b3q4t58fwlpcbzcbnm76a8fp%26redirect_uri%3Dhttps%253A%252F%252Fwww.twitch.tv%252F%26response_type%3Dtoken";
pub const RAW_STREAM_QUERY: &str = "query($channel:String!){user(login:$channel){id login displayName stream{id viewersCount} broadcastSettings{title game{id name displayName}}}}";

/// nome lógico, operationName, sha256 (pode ser sobrescrito em config.json "gql_hashes").
pub const DEFAULT_OPS: &[(&str, &str, &str)] = &[
    ("StreamInfo", "VideoPlayerStreamInfoOverlayChannel", "198492e0857f6aedead9665c81c5a06d67b25b58034649687124083ff288597d"),
    ("PlaybackAccessToken", "PlaybackAccessToken", "ed230aa1e33e07eebb8928504583da78a5173989fadfb1ac94be06a04f3cdbe9"),
    ("CurrentDrop", "DropCurrentSessionContext", "4d06b702d25d652afb9ef835d2a550031f1cf762b193523a92166f40ea3d142b"),
    ("Inventory", "Inventory", "8337eb8541b314040b0edde0c09c5c7a2783ba1960aa9edfbf3bac16d0fec404"),
    ("ClaimDrop", "DropsPage_ClaimDropRewards", "a455deea71bdc9015b78eb49f4acfbce8baa7ccbedd28e549bb025bd0f751930"),
    ("ChannelPointsContext", "ChannelPointsContext", "374314de591e69925fce3ddc2bcf085796f56ebb8cad67a0daa3165c03adc345"),
    ("ClaimCommunityPoints", "ClaimCommunityPoints", "46aaeebe02c99afdf4fc97c7c0cba964124bf6b0af229395f1f6d1feed05b3d0"),
];

#[derive(Debug, Clone, PartialEq)]
pub enum TwitchError {
    /// Token inválido/expirado.
    Auth(String),
    Gql(String),
    Net(String),
}

impl std::fmt::Display for TwitchError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            TwitchError::Auth(m) | TwitchError::Gql(m) | TwitchError::Net(m) => f.write_str(m),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct StreamInfo {
    pub login: String,
    pub exists: bool,
    pub live: bool,
    pub id: Option<String>,
    pub display: String,
    pub broadcast_id: Option<String>,
    pub game: String,
    pub game_id: String,
    pub title: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CurrentDrop {
    pub drop_id: String,
    pub channel_id: String,
    pub game: String,
    pub cur: i64,
    pub req: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DropInfo {
    pub id: String,
    pub name: String,
    pub cur: i64,
    pub req: i64,
    pub claimed: bool,
    pub instance_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Campaign {
    pub id: String,
    pub name: String,
    pub game: String,
    pub drops: Vec<DropInfo>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct PointsCtx {
    pub balance: Option<i64>,
    pub claim_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TokenInfo {
    pub login: String,
    pub user_id: String,
    pub client_id: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Refreshed {
    pub access_token: String,
    pub refresh_token: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tick {
    Ok,
    Offline,
    Erro,
}

#[derive(Debug, Clone, Default)]
pub struct WatchSession {
    pub login: String,
    pub playlist: Option<String>,
    pub playlist_full: bool,
    pub seen: Vec<String>,
}

pub trait Api: Send {
    fn token(&self) -> String;
    fn streams(&mut self, logins: &[String]) -> Result<HashMap<String, StreamInfo>, TwitchError>;
    /// Erros da Twitch (GQL/401) sobem como no Python; falha de rede no HLS vira `Tick::Erro`.
    fn watch_tick(&mut self, s: &mut WatchSession, full: bool) -> Result<Tick, TwitchError>;
    fn minute_watched(&mut self, info: &StreamInfo) -> bool;
    fn current_drop(&mut self, channel_id: &str) -> Result<Option<CurrentDrop>, TwitchError>;
    fn inventory(&mut self) -> Result<Vec<Campaign>, TwitchError>;
    fn claim_drop(&mut self, instance_id: &str) -> Result<bool, TwitchError>;
    fn points_context(&mut self, login: &str) -> Result<PointsCtx, TwitchError>;
    fn claim_points(&mut self, channel_id: &str, claim_id: &str) -> Result<bool, TwitchError>;
    fn team_members(&mut self, team: &str) -> Result<Vec<String>, TwitchError>;
}

// --------------------------------------------------------------------------- funções puras

/// Valor JSON como texto (string ou número), "" para null/ausente.
fn sval(v: Option<&Value>) -> String {
    match v {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Null) | None => String::new(),
        Some(o) => o.to_string(),
    }
}

/// `x.get(k)` tratando null como ausente (o `or {}` do Python).
fn obj<'a>(v: Option<&'a Value>, k: &str) -> Option<&'a Value> {
    v.and_then(|x| x.get(k)).filter(|x| !x.is_null())
}

fn int(v: Option<&Value>) -> i64 {
    v.and_then(|x| x.as_i64().or_else(|| x.as_f64().map(|f| f as i64))).unwrap_or(0)
}

fn nonempty(s: String) -> Option<String> {
    (!s.is_empty()).then_some(s)
}

fn is_alnum_token(s: &str) -> bool {
    s.chars().all(|c| c.is_ascii_alphanumeric())
}

/// Aceita o endereço completo (https://www.twitch.tv/#access_token=...) ou só o token.
pub fn extract_token(text: &str) -> Option<String> {
    let text = text.trim();
    if let Some(i) = text.find("access_token=") {
        let tok: String = text[i + 13..].chars().take_while(|c| c.is_ascii_alphanumeric()).collect();
        return nonempty(tok);
    }
    (text.len() >= 20 && is_alnum_token(text)).then(|| text.to_string())
}

/// Equivalente ao urljoin do Python para URLs de playlist/segmento.
pub fn join_url(base: &str, rel: &str) -> String {
    if rel.contains("://") {
        return rel.to_string();
    }
    let scheme_end = base.find("://").map(|i| i + 3).unwrap_or(0);
    if let Some(r) = rel.strip_prefix("//") {
        return format!("{}{}", &base[..scheme_end], r);
    }
    if rel.starts_with('/') {
        let host_end = base[scheme_end..].find('/').map(|i| i + scheme_end).unwrap_or(base.len());
        return format!("{}{}", &base[..host_end], rel);
    }
    let path = base.split(['?', '#']).next().unwrap_or(base);
    match path.rfind('/') {
        Some(i) if i >= scheme_end => format!("{}{}", &path[..=i], rel),
        _ => format!("{path}/{rel}"),
    }
}

/// Escolhe a variante de menor BANDWIDTH de uma master playlist HLS.
pub fn pick_lowest_variant(master: &str, base_url: &str, video_only: bool) -> Option<String> {
    let lines: Vec<&str> = master.lines().collect();
    let mut best: Option<(u64, String)> = None;
    for (i, line) in lines.iter().enumerate() {
        if !line.starts_with("#EXT-X-STREAM-INF") {
            continue;
        }
        let Some(url) = lines[i + 1..].iter().map(|l| l.trim()).find(|l| !l.is_empty() && !l.starts_with('#')) else {
            continue;
        };
        if video_only && (line.to_lowercase().contains("audio_only") || url.to_lowercase().contains("audio_only")) {
            continue;
        }
        let bw = line
            .find("BANDWIDTH=")
            .and_then(|p| line[p + 10..].chars().take_while(|c| c.is_ascii_digit()).collect::<String>().parse().ok())
            .unwrap_or(1_000_000_000_000u64);
        if best.as_ref().is_none_or(|(b, _)| bw < *b) {
            best = Some((bw, join_url(base_url, url)));
        }
    }
    best.map(|(_, u)| u)
}

pub fn parse_stream(login: &str, user: Option<&Value>) -> StreamInfo {
    let mut info = StreamInfo { login: login.into(), display: login.into(), ..Default::default() };
    let Some(user) = user.filter(|u| u.as_object().is_some_and(|o| !o.is_empty())) else {
        return info;
    };
    info.exists = true;
    info.id = Some(sval(user.get("id")));
    info.display = nonempty(sval(user.get("displayName"))).unwrap_or_else(|| login.into());
    let settings = obj(Some(user), "broadcastSettings");
    let game = obj(settings, "game");
    info.game = nonempty(sval(obj(game, "displayName"))).unwrap_or_else(|| sval(obj(game, "name")));
    info.game_id = sval(obj(game, "id"));
    info.title = sval(obj(settings, "title"));
    if let Some(stream) = obj(Some(user), "stream") {
        info.live = true;
        info.broadcast_id = Some(sval(stream.get("id")));
    }
    info
}

/// Procura uma chave em JSON aninhado (robusto a pequenas mudanças de formato).
pub fn find_key<'a>(v: &'a Value, key: &str) -> Option<&'a Value> {
    match v {
        Value::Object(m) => {
            if let Some(x) = m.get(key) {
                return Some(x).filter(|x| !x.is_null());
            }
            m.values().find_map(|x| find_key(x, key))
        }
        Value::Array(a) => a.iter().find_map(|x| find_key(x, key)),
        _ => None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GqlCheck {
    Ok,
    Retry,
}

/// Classifica uma resposta GQL (objeto ou lista), como TwitchClient.gql no Python.
pub fn check_gql(data: &Value) -> Result<GqlCheck, TwitchError> {
    let items: Vec<&Value> = match data {
        Value::Array(a) => a.iter().collect(),
        other => vec![other],
    };
    let mut retry = false;
    for item in items {
        if !item.is_object() {
            continue;
        }
        if let Some(err) = obj(Some(item), "error").filter(|e| e.as_str() != Some("")) {
            let msg = sval(item.get("message"));
            if item.get("status").and_then(Value::as_i64) == Some(401) || msg.contains("OAuth") {
                return Err(TwitchError::Auth(if msg.is_empty() { "não autorizado".into() } else { msg }));
            }
            return Err(TwitchError::Gql(format!("{}: {}", sval(Some(err)), msg)));
        }
        for e in item.get("errors").and_then(Value::as_array).into_iter().flatten() {
            let msg = e.get("message").map(|m| sval(Some(m))).unwrap_or_else(|| e.to_string());
            match msg.as_str() {
                "service error" | "service timeout" | "service unavailable" | "context deadline exceeded"
                | "request cancelled" => retry = true,
                "PersistedQueryNotFound" => {
                    let name = nonempty(sval(obj(obj(Some(item), "extensions"), "operationName"))).unwrap_or("?".into());
                    return Err(TwitchError::Gql(format!("PersistedQueryNotFound ({name}) — hash desatualizado")));
                }
                "server error" => {}
                m if m.to_lowercase().contains("integrity") => {
                    return Err(TwitchError::Gql(format!("A Twitch exigiu verificação de integridade: {m}")));
                }
                _ => return Err(TwitchError::Gql(msg)),
            }
        }
    }
    Ok(if retry { GqlCheck::Retry } else { GqlCheck::Ok })
}

pub fn parse_current_drop(resp: &Value) -> Option<CurrentDrop> {
    let cur = obj(obj(obj(Some(resp), "data"), "currentUser"), "dropCurrentSession")?;
    if cur.as_object().is_some_and(|o| o.is_empty()) {
        return None;
    }
    let game = obj(Some(cur), "game");
    Some(CurrentDrop {
        drop_id: sval(cur.get("dropID")),
        channel_id: sval(obj(obj(Some(cur), "channel"), "id")),
        game: nonempty(sval(obj(game, "displayName"))).unwrap_or_else(|| sval(obj(game, "name"))),
        cur: int(cur.get("currentMinutesWatched")),
        req: int(cur.get("requiredMinutesWatched")),
    })
}

pub fn parse_inventory(resp: &Value) -> Vec<Campaign> {
    let inv = obj(obj(obj(Some(resp), "data"), "currentUser"), "inventory");
    let camps = obj(inv, "dropCampaignsInProgress").and_then(Value::as_array);
    camps
        .into_iter()
        .flatten()
        .map(|c| {
            let game = obj(Some(c), "game");
            let drops = obj(Some(c), "timeBasedDrops").and_then(Value::as_array).into_iter().flatten().map(|d| {
                let me = obj(Some(d), "self");
                let rewards: Vec<String> = obj(Some(d), "benefitEdges")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .map(|e| sval(obj(obj(Some(e), "benefit"), "name")))
                    .collect();
                let rewards = rewards.join(", ");
                let rewards = rewards.trim_matches(|ch| ch == ',' || ch == ' ').to_string();
                let req = int(d.get("requiredMinutesWatched"));
                let claimed = obj(me, "isClaimed").and_then(Value::as_bool).unwrap_or(false);
                DropInfo {
                    id: sval(d.get("id")),
                    name: nonempty(rewards).or_else(|| nonempty(sval(d.get("name")))).unwrap_or("Drop".into()),
                    cur: if claimed { req } else { int(obj(me, "currentMinutesWatched")) },
                    req,
                    claimed,
                    instance_id: nonempty(sval(obj(me, "dropInstanceID"))),
                }
            });
            Campaign {
                id: sval(c.get("id")),
                name: sval(c.get("name")),
                game: nonempty(sval(obj(game, "displayName"))).unwrap_or_else(|| sval(obj(game, "name"))),
                drops: drops.collect(),
            }
        })
        .collect()
}

pub fn parse_points(resp: &Value) -> PointsCtx {
    let cp = resp.get("data").and_then(|d| find_key(d, "communityPoints"));
    PointsCtx {
        balance: obj(cp, "balance").and_then(Value::as_i64),
        claim_id: nonempty(sval(obj(obj(cp, "availableClaim"), "id"))),
    }
}

/// Data/hora UTC no formato do datetime.isoformat() do Python.
pub fn iso_utc(st: &crate::logbuf::Stamp) -> String {
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:06}+00:00",
        st.year, st.month, st.day, st.hour, st.minute, st.second, u32::from(st.millis) * 1000
    )
}

/// Corpo do evento "minute-watched" (base64 do JSON compacto).
pub fn minute_watched_payload(info: &StreamInfo, user_id: &str, client_time: &str) -> String {
    use base64::Engine as _;
    let uid = if !user_id.is_empty() && user_id.chars().all(|c| c.is_ascii_digit()) {
        user_id.parse::<u64>().map(Value::from).unwrap_or_else(|_| Value::from(user_id))
    } else {
        Value::from(user_id)
    };
    let event = serde_json::json!([{
        "event": "minute-watched",
        "properties": {
            "broadcast_id": info.broadcast_id.clone().unwrap_or_default(),
            "channel_id": info.id.clone().unwrap_or_default(),
            "channel": info.login,
            "client_time": client_time,
            "game": info.game,
            "game_id": info.game_id,
            "hidden": false,
            "is_live": true,
            "live": true,
            "logged_in": true,
            "minutes_logged": 1,
            "muted": false,
            "player": "site",
            "user_id": uid,
        },
    }]);
    base64::engine::general_purpose::STANDARD.encode(event.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::Engine as _;
    use serde_json::json;

    const MASTER: &str = "#EXTM3U
#EXT-X-STREAM-INF:BANDWIDTH=6000000,RESOLUTION=1920x1080,VIDEO=\"chunked\"
https://x/chunked.m3u8
#EXT-X-STREAM-INF:BANDWIDTH=230000,RESOLUTION=284x160,VIDEO=\"160p30\"
https://x/160p30.m3u8
#EXT-X-STREAM-INF:BANDWIDTH=160000,CODECS=\"mp4a.40.2\",VIDEO=\"audio_only\"
https://x/audio_only.m3u8
";

    #[test]
    fn pick_lowest_variant_works() {
        assert_eq!(pick_lowest_variant(MASTER, "https://x/", false).as_deref(), Some("https://x/audio_only.m3u8"));
        assert_eq!(pick_lowest_variant(MASTER, "https://x/", true).as_deref(), Some("https://x/160p30.m3u8"));
        assert_eq!(pick_lowest_variant("#EXTM3U\n", "https://x/", false), None);
    }

    #[test]
    fn extract_token_works() {
        assert_eq!(extract_token("https://www.twitch.tv/#access_token=abc123XYZ&scope=x").as_deref(), Some("abc123XYZ"));
        let raw = "a".repeat(30);
        assert_eq!(extract_token(&format!("  {raw} ")).as_deref(), Some(raw.as_str()));
        assert_eq!(extract_token("oi"), None);
    }

    #[test]
    fn parse_stream_live_and_missing() {
        let user = json!({"id": 77, "displayName": "Canal", "stream": {"id": 9},
            "broadcastSettings": {"title": "live !rubinot", "game": {"id": "5", "name": "tibia", "displayName": "Tibia"}}});
        let s = parse_stream("canal", Some(&user));
        assert!(s.exists && s.live);
        assert_eq!(s.id.as_deref(), Some("77"));
        assert_eq!(s.broadcast_id.as_deref(), Some("9"));
        assert_eq!((s.display.as_str(), s.game.as_str(), s.game_id.as_str()), ("Canal", "Tibia", "5"));
        assert_eq!(s.title, "live !rubinot");
        let off = parse_stream("canal", Some(&json!({"id": "1", "stream": null})));
        assert!(off.exists && !off.live);
        let none = parse_stream("x", None);
        assert!(!none.exists && !none.live);
        assert_eq!(none.display, "x");
        assert_eq!(none.id, None);
    }

    #[test]
    fn persisted_query_not_found_is_gql_error() {
        let r = check_gql(&json!({"errors": [{"message": "PersistedQueryNotFound"}], "extensions": {"operationName": "X"}}));
        match r {
            Err(TwitchError::Gql(m)) => assert!(m.contains("PersistedQueryNotFound (X)"), "{m}"),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn service_error_retries() {
        assert_eq!(check_gql(&json!({"errors": [{"message": "service timeout"}]})), Ok(GqlCheck::Retry));
        assert_eq!(check_gql(&json!({"errors": [{"message": "server error"}], "data": {}})), Ok(GqlCheck::Ok));
        assert_eq!(check_gql(&json!({"data": {}})), Ok(GqlCheck::Ok));
        assert!(matches!(check_gql(&json!({"error": "x", "status": 401})), Err(TwitchError::Auth(_))));
        assert!(matches!(check_gql(&json!({"error": "Unauthorized", "message": "invalid OAuth token"})), Err(TwitchError::Auth(_))));
        assert!(matches!(check_gql(&json!({"errors": [{"message": "failed integrity check"}]})), Err(TwitchError::Gql(_))));
        assert!(matches!(check_gql(&json!([{"data": {}}, {"errors": [{"message": "outra"}]}])), Err(TwitchError::Gql(_))));
        assert_eq!(check_gql(&json!([{"data": {}}, {"errors": [{"message": "service error"}]}])), Ok(GqlCheck::Retry));
    }

    #[test]
    fn inventory_claimed_counts_full() {
        let resp = json!({"data": {"currentUser": {"inventory": {"dropCampaignsInProgress": [
            {"id": "camp", "name": "C", "game": {"name": "jogo", "displayName": "Jogo"}, "timeBasedDrops": [
                {"id": "d1", "name": "x", "requiredMinutesWatched": 60,
                 "self": {"isClaimed": true, "currentMinutesWatched": 3, "dropInstanceID": "inst"},
                 "benefitEdges": [{"benefit": {"name": "Skin"}}, {"benefit": {"name": "Moldura"}}]},
                {"id": "d2", "name": "Outra", "requiredMinutesWatched": 30, "self": {"currentMinutesWatched": 10}}
            ]}
        ]}}}});
        let inv = parse_inventory(&resp);
        assert_eq!(inv.len(), 1);
        assert_eq!(inv[0].game, "Jogo");
        let d1 = &inv[0].drops[0];
        assert!(d1.claimed);
        assert_eq!((d1.cur, d1.req), (60, 60));
        assert_eq!(d1.name, "Skin, Moldura");
        assert_eq!(d1.instance_id.as_deref(), Some("inst"));
        let d2 = &inv[0].drops[1];
        assert_eq!((d2.name.as_str(), d2.cur, d2.req, d2.claimed), ("Outra", 10, 30, false));
        assert_eq!(d2.instance_id, None);
        assert!(parse_inventory(&json!({"data": null})).is_empty());
    }

    #[test]
    fn current_drop_parses() {
        let resp = json!({"data": {"currentUser": {"dropCurrentSession": {"dropID": "d1",
            "channel": {"id": 5}, "game": {"displayName": "Jogo"}, "currentMinutesWatched": 7, "requiredMinutesWatched": 60}}}});
        let cd = parse_current_drop(&resp).unwrap();
        assert_eq!(cd, CurrentDrop { drop_id: "d1".into(), channel_id: "5".into(), game: "Jogo".into(), cur: 7, req: 60 });
        assert_eq!(parse_current_drop(&json!({"data": {"currentUser": {"dropCurrentSession": null}}})), None);
    }

    #[test]
    fn points_find_key() {
        let resp = json!({"data": {"community": {"channel": {"self": {"communityPoints": {"balance": 1234, "availableClaim": {"id": "bau"}}}}}}});
        assert_eq!(parse_points(&resp), PointsCtx { balance: Some(1234), claim_id: Some("bau".into()) });
        assert_eq!(parse_points(&json!({"data": {}})), PointsCtx::default());
    }

    #[test]
    fn spade_payload() {
        let info = StreamInfo { login: "canal".into(), id: Some("77".into()), broadcast_id: Some("9".into()),
            game: "Tibia".into(), game_id: "5".into(), ..Default::default() };
        let b = minute_watched_payload(&info, "42", "2026-12-04T09:05:07.000000+00:00");
        let raw = base64::engine::general_purpose::STANDARD.decode(b).unwrap();
        let v: Value = serde_json::from_slice(&raw).unwrap();
        let p = &v[0]["properties"];
        assert_eq!(v[0]["event"], "minute-watched");
        assert_eq!(p["user_id"], json!(42));
        assert_eq!(p["channel_id"], "77");
        assert_eq!(p["broadcast_id"], "9");
        assert_eq!(p["channel"], "canal");
        assert_eq!(p["minutes_logged"], 1);
        assert_eq!(p["player"], "site");
        assert_eq!(p["client_time"], "2026-12-04T09:05:07.000000+00:00");
        let b2 = minute_watched_payload(&info, "abc", "t");
        let v2: Value = serde_json::from_slice(&base64::engine::general_purpose::STANDARD.decode(b2).unwrap()).unwrap();
        assert_eq!(v2[0]["properties"]["user_id"], "abc");
    }

    #[test]
    fn iso_time_format() {
        let st = crate::logbuf::Stamp { year: 2026, month: 12, day: 4, hour: 9, minute: 5, second: 7, millis: 12, day_of_week: 0 };
        assert_eq!(iso_utc(&st), "2026-12-04T09:05:07.012000+00:00");
    }

    #[test]
    fn hash_override_only_valid() {
        let good = "f".repeat(64);
        let mut ov = HashMap::new();
        ov.insert("Inventory".to_string(), good.clone());
        ov.insert("ClaimDrop".to_string(), "curto".to_string());
        ov.insert("Inexistente".to_string(), "e".repeat(64));
        let c = TwitchClient::new("tok", "dev", "42", &ov);
        let inv = c.op_payload("Inventory", json!({"a": 1}));
        assert_eq!(inv["operationName"], "Inventory");
        assert_eq!(inv["extensions"]["persistedQuery"]["sha256Hash"], json!(good));
        assert_eq!(inv["extensions"]["persistedQuery"]["version"], 1);
        assert_eq!(inv["variables"]["a"], 1);
        let cd = c.op_payload("ClaimDrop", json!({}));
        assert_eq!(cd["extensions"]["persistedQuery"]["sha256Hash"], "a455deea71bdc9015b78eb49f4acfbce8baa7ccbedd28e549bb025bd0f751930");
    }

    #[test]
    fn spade_url_from_html() {
        assert_eq!(find_spade(r#"x,"spade_url":"https://video-edge-1.abc/v1/track","y""#).as_deref(), Some("https://video-edge-1.abc/v1/track"));
        assert_eq!(find_spade(r#"{"SpadeUrl": "https://spade.example.tv/track"}"#).as_deref(), Some("https://spade.example.tv/track"));
        assert_eq!(find_spade("nada aqui"), None);
        let html = r#"<script src="https://static.twitchcdn.net/config/settings.0123456789abcdef0123456789abcdef.js" crossorigin>"#;
        assert_eq!(find_settings_js(html).as_deref(), Some("https://static.twitchcdn.net/config/settings.0123456789abcdef0123456789abcdef.js"));
        assert_eq!(find_settings_js("<script src=\"https://x/app.js\">"), None);
    }

    #[test]
    fn unique_id_cookie() {
        let hdrs = ["foo=1; Path=/", "unique_id=AbC123; Domain=.twitch.tv; Path=/"];
        assert_eq!(cookie_value(hdrs.iter().copied(), "unique_id").as_deref(), Some("AbC123"));
        assert_eq!(cookie_value(["x=1"].iter().copied(), "unique_id"), None);
        let h = rand_hex(32);
        assert_eq!(h.len(), 32);
        assert!(h.chars().all(|c| c.is_ascii_hexdigit()));
        assert_ne!(h, rand_hex(32));
    }

    #[test]
    fn join_url_relative() {
        assert_eq!(join_url("https://h/a/b/index.m3u8", "seg1.ts"), "https://h/a/b/seg1.ts");
        assert_eq!(join_url("https://h/a/b/index.m3u8", "https://o/x.ts"), "https://o/x.ts");
        assert_eq!(join_url("https://h/a/b/index.m3u8", "/v1/x.ts"), "https://h/v1/x.ts");
    }
}
