//! Configuração persistente: %APPDATA%\TwitchDropsLite\config.json (ou %TDL_DATA_DIR%).
//! Mesmo formato da versão Python; tokens criptografados com o DPAPI do Windows.

use base64::Engine as _;
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;

pub const APP_NAME: &str = "TwitchDropsLite";
pub const APP_TITLE: &str = "Twitch Drops Lite";
pub const APP_VERSION: &str = "2.0.0";

fn default_settings() -> Value {
    json!({
        "autostart": true,
        "auto_claim_points": true,
        "skip_hours": 4,
        "check_online_sec": 60,
        "join_chat": true,
        "title_filter": "!rubinot",
        "watch_mode": "leve",
        "hide_tip": false,
        "title_boost": true,
        "boost_words_3x": "3x, x3, triplo, triple",
        "boost_words_2x": "2x, x2, dobro, dobrado, double, boost, boosted, boostado",
        "boost_hours": 3,
    })
}

/// Pasta de dados: %TDL_DATA_DIR% se definida (testes), senão %APPDATA%\TwitchDropsLite.
pub fn data_dir() -> PathBuf {
    let p = match std::env::var_os("TDL_DATA_DIR") {
        Some(d) if !d.is_empty() => PathBuf::from(d),
        _ => {
            let base = std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(|| {
                PathBuf::from(std::env::var_os("USERPROFILE").unwrap_or_default()).join(".config")
            });
            base.join(APP_NAME)
        }
    };
    let _ = std::fs::create_dir_all(&p);
    p
}

/// True quando rodando com pasta de dados isolada (não mexer na chave Run).
pub fn is_isolated() -> bool {
    std::env::var_os("TDL_DATA_DIR").is_some_and(|d| !d.is_empty())
}

/// Aceita 'gaules', '@gaules' ou 'https://www.twitch.tv/gaules'.
pub fn normalize_channel(text: &str) -> String {
    let mut t = text.trim().to_lowercase();
    if let Some(i) = t.find("twitch.tv/") {
        t = t[i + "twitch.tv/".len()..].to_string();
    }
    let t = t.trim_start_matches('@');
    let t = t.split('/').next().unwrap_or("");
    let t = t.split('?').next().unwrap_or("").trim();
    t.chars().filter(|c| c.is_alphanumeric() || *c == '_').collect()
}

// --------------------------------------------------------------------------- DPAPI
mod dpapi {
    use std::ffi::c_void;
    use std::ptr::{null, null_mut};

    #[repr(C)]
    struct Blob {
        cb: u32,
        pb: *mut u8,
    }

    #[link(name = "crypt32")]
    extern "system" {
        fn CryptProtectData(
            data_in: *const Blob, descr: *const u16, entropy: *const Blob, reserved: *mut c_void,
            prompt: *const c_void, flags: u32, data_out: *mut Blob,
        ) -> i32;
        fn CryptUnprotectData(
            data_in: *const Blob, descr: *mut *mut u16, entropy: *const Blob, reserved: *mut c_void,
            prompt: *const c_void, flags: u32, data_out: *mut Blob,
        ) -> i32;
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn LocalFree(h: *mut c_void) -> *mut c_void;
    }

    pub fn run(data: &[u8], protect: bool) -> Option<Vec<u8>> {
        let mut buf = data.to_vec();
        let input = Blob { cb: buf.len() as u32, pb: buf.as_mut_ptr() };
        let mut out = Blob { cb: 0, pb: null_mut() };
        // SAFETY: ponteiros válidos durante a chamada; a saída é liberada com LocalFree.
        unsafe {
            let ok = if protect {
                CryptProtectData(&input, null(), null(), null_mut(), null(), 0, &mut out)
            } else {
                CryptUnprotectData(&input, null_mut(), null(), null_mut(), null(), 0, &mut out)
            };
            if ok == 0 || out.pb.is_null() {
                return None;
            }
            let v = std::slice::from_raw_parts(out.pb, out.cb as usize).to_vec();
            LocalFree(out.pb as *mut c_void);
            Some(v)
        }
    }
}

fn b64() -> base64::engine::GeneralPurpose {
    base64::engine::general_purpose::STANDARD
}

pub fn encrypt(text: Option<&str>) -> Option<String> {
    let text = text.filter(|t| !t.is_empty())?;
    match dpapi::run(text.as_bytes(), true) {
        Some(enc) => Some(format!("dpapi:{}", b64().encode(enc))),
        None => Some(format!("plain:{}", b64().encode(text))),
    }
}

pub fn decrypt(value: Option<&str>) -> Option<String> {
    let value = value.filter(|v| !v.is_empty())?;
    let (kind, payload) = value.split_once(':').unwrap_or((value, ""));
    let data = b64().decode(payload).ok()?;
    let raw = if kind == "dpapi" { dpapi::run(&data, false)? } else { data };
    String::from_utf8(raw).ok()
}

// --------------------------------------------------------------------------- tipos
#[derive(Clone, Debug)]
pub struct Settings {
    pub autostart: bool,
    pub auto_claim_points: bool,
    pub skip_hours: f64,
    pub check_online_sec: f64,
    pub join_chat: bool,
    pub title_filter: String,
    pub watch_mode: String,
    pub hide_tip: bool,
    pub title_boost: bool,
    /// Palavras-chave separadas por vírgula; uma frase vale se as palavras aparecem em sequência.
    pub boost_words_3x: String,
    pub boost_words_2x: String,
    pub boost_hours: f64,
}

impl Default for Settings {
    fn default() -> Settings {
        Settings::from_value(&Value::Null)
    }
}

impl Settings {
    fn from_value(v: &Value) -> Settings {
        let d = default_settings();
        let get = |k: &str| v.get(k).filter(|x| !x.is_null()).unwrap_or(&d[k]).clone();
        let b = |k: &str| get(k).as_bool().unwrap_or_else(|| d[k].as_bool().unwrap_or(false));
        let f = |k: &str| get(k).as_f64().unwrap_or_else(|| d[k].as_f64().unwrap_or(0.0));
        let s = |k: &str| get(k).as_str().map(str::to_string).unwrap_or_default();
        Settings {
            autostart: b("autostart"),
            auto_claim_points: b("auto_claim_points"),
            skip_hours: f("skip_hours"),
            check_online_sec: f("check_online_sec"),
            join_chat: b("join_chat"),
            title_filter: s("title_filter"),
            watch_mode: s("watch_mode"),
            hide_tip: b("hide_tip"),
            title_boost: b("title_boost"),
            boost_words_3x: s("boost_words_3x"),
            boost_words_2x: s("boost_words_2x"),
            boost_hours: f("boost_hours"),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Account {
    pub login: String,
    pub user_id: String,
    pub device_id: String,
    /// Ainda criptografado ("dpapi:..."); use `decrypt`.
    pub token: Option<String>,
    pub refresh: Option<String>,
    pub enabled: bool,
}

fn id_of(v: &Value) -> String {
    match v.get("user_id") {
        Some(Value::String(x)) => x.clone(),
        Some(Value::Null) | None => String::new(),
        Some(other) => other.to_string(),
    }
}

impl Account {
    fn from_value(v: &Value) -> Account {
        let s = |k: &str| v.get(k).and_then(Value::as_str).map(str::to_string);
        Account {
            login: s("login").unwrap_or_default(),
            user_id: id_of(v),
            device_id: s("device_id").unwrap_or_default(),
            token: s("token"),
            refresh: s("refresh"),
            enabled: v.get("enabled").and_then(Value::as_bool).unwrap_or(true),
        }
    }
}

fn now() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

// --------------------------------------------------------------------------- Config
pub struct Config {
    path: PathBuf,
    data: Mutex<Value>,
    /// O arquivo existe mas não deu para ler nem guardar à parte: nunca sobrescrever.
    read_only: bool,
}

impl Config {
    pub fn open(path: PathBuf) -> Config {
        let mut data = json!({
            "channels": [],
            "accounts": [],
            "settings": default_settings(),
            "gql_hashes": {},
            "boosts": {},
        });
        let mut read_only = false;
        match std::fs::read(&path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => {
                log::error!(target: "app", "Não consegui ler {}: {e}. As mudanças não serão salvas até reiniciar.", path.display());
                read_only = true;
            }
            Ok(raw) => match serde_json::from_slice::<Value>(&raw) {
                Ok(Value::Object(loaded)) => {
                    let obj = data.as_object_mut().expect("objeto");
                    for (k, v) in loaded {
                        match (k.as_str(), v) {
                            ("settings", Value::Object(src)) => {
                                if let Some(dst) = obj["settings"].as_object_mut() {
                                    dst.extend(src);
                                }
                            }
                            ("settings", _) => {}
                            (_, v) => {
                                obj.insert(k, v);
                            }
                        }
                    }
                }
                _ => {
                    // arquivo corrompido (ou não UTF-8): guarda uma cópia e começa do zero
                    let mut bad = path.clone().into_os_string();
                    bad.push(".corrompido");
                    read_only = std::fs::rename(&path, bad).is_err();
                }
            },
        }
        Config { path, data: Mutex::new(data), read_only }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Value> {
        self.data.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn save(&self, data: &Value) {
        if self.read_only {
            return;
        }
        let mut tmp = self.path.clone().into_os_string();
        tmp.push(".tmp");
        let text = serde_json::to_string_pretty(data).unwrap_or_default();
        if std::fs::write(&tmp, text).is_ok() {
            let _ = std::fs::rename(&tmp, &self.path);
        }
    }

    fn mutate(&self, f: impl FnOnce(&mut Map<String, Value>)) {
        let mut d = self.lock();
        if let Some(obj) = d.as_object_mut() {
            f(obj);
        }
        self.save(&d);
    }

    // ---- canais
    pub fn channels(&self) -> Vec<String> {
        let d = self.lock();
        d["channels"]
            .as_array()
            .map(|a| a.iter().filter_map(|c| c.as_str().map(str::to_string)).collect())
            .unwrap_or_default()
    }

    pub fn set_channels(&self, channels: &[String]) {
        let mut clean: Vec<String> = Vec::new();
        for c in channels {
            let c = normalize_channel(c);
            if !c.is_empty() && !clean.contains(&c) {
                clean.push(c);
            }
        }
        self.mutate(|o| {
            o.insert("channels".into(), json!(clean));
        });
    }

    // ---- boosts manuais (relógio real, como no Python)
    pub fn boosts(&self) -> HashMap<String, f64> {
        let t = now();
        let d = self.lock();
        d["boosts"]
            .as_object()
            .map(|b| {
                b.iter()
                    .filter_map(|(k, v)| v.as_f64().filter(|u| *u > t).map(|u| (k.clone(), u)))
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn set_boost(&self, channel: &str, until: Option<f64>) {
        self.mutate(|o| {
            let b = o.entry("boosts").or_insert_with(|| json!({}));
            if !b.is_object() {
                *b = json!({});
            }
            let b = b.as_object_mut().expect("objeto");
            match until {
                Some(u) => {
                    b.insert(channel.into(), json!(u));
                }
                None => {
                    b.remove(channel);
                }
            }
        });
    }

    // ---- settings
    pub fn settings(&self) -> Settings {
        Settings::from_value(&self.lock()["settings"])
    }

    pub fn update_setting(&self, key: &str, value: Value) {
        self.mutate(|o| {
            if let Some(s) = o.get_mut("settings").and_then(Value::as_object_mut) {
                s.insert(key.into(), value);
            }
        });
    }

    pub fn gql_hashes(&self) -> HashMap<String, String> {
        let d = self.lock();
        d["gql_hashes"]
            .as_object()
            .map(|h| h.iter().filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_string()))).collect())
            .unwrap_or_default()
    }

    // ---- contas
    pub fn accounts(&self) -> Vec<Account> {
        let d = self.lock();
        d["accounts"].as_array().map(|a| a.iter().map(Account::from_value).collect()).unwrap_or_default()
    }

    pub fn get_account(&self, user_id: &str) -> Option<Account> {
        self.accounts().into_iter().find(|a| a.user_id == user_id)
    }

    fn with_account(&self, user_id: &str, f: impl FnOnce(&mut Map<String, Value>)) {
        self.mutate(|o| {
            let acc = o
                .get_mut("accounts")
                .and_then(Value::as_array_mut)
                .and_then(|a| a.iter_mut().find(|x| id_of(x) == user_id));
            if let Some(m) = acc.and_then(Value::as_object_mut) {
                f(m);
            }
        });
    }

    pub fn upsert_account(&self, login: &str, user_id: &str, device_id: &str, token: &str, refresh: Option<&str>) {
        let (tok, rf) = (encrypt(Some(token)), encrypt(refresh));
        self.mutate(|o| {
            let list = o.entry("accounts").or_insert_with(|| json!([]));
            if !list.is_array() {
                *list = json!([]);
            }
            let list = list.as_array_mut().expect("lista");
            if !list.iter().any(|x| id_of(x) == user_id) {
                list.push(json!({"user_id": user_id, "enabled": true}));
            }
            if let Some(m) = list.iter_mut().find(|x| id_of(x) == user_id).and_then(Value::as_object_mut) {
                m.insert("login".into(), json!(login));
                m.insert("device_id".into(), json!(device_id));
                m.insert("token".into(), json!(tok));
                m.insert("refresh".into(), json!(rf));
            }
        });
    }

    pub fn update_tokens(&self, user_id: &str, token: &str, refresh: Option<&str>) {
        let (tok, rf) = (encrypt(Some(token)), encrypt(refresh));
        self.with_account(user_id, |m| {
            m.insert("token".into(), json!(tok));
            if rf.is_some() {
                m.insert("refresh".into(), json!(rf));
            }
        });
    }

    pub fn set_account_enabled(&self, user_id: &str, enabled: bool) {
        self.with_account(user_id, |m| {
            m.insert("enabled".into(), json!(enabled));
        });
    }

    pub fn remove_account(&self, user_id: &str) {
        self.mutate(|o| {
            if let Some(a) = o.get_mut("accounts").and_then(Value::as_array_mut) {
                a.retain(|x| id_of(x) != user_id);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    fn tmp_cfg() -> (tempfile::TempDir, PathBuf) {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("c.json");
        (d, p)
    }

    fn now() -> f64 {
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs_f64()
    }

    #[test]
    fn normalize() {
        assert_eq!(normalize_channel("https://www.twitch.tv/Gaules?x=1"), "gaules");
        assert_eq!(normalize_channel("@Alanzoka"), "alanzoka");
        assert_eq!(normalize_channel("  "), "");
    }

    #[test]
    fn dpapi_roundtrip() {
        let enc = encrypt(Some("tok")).unwrap();
        assert!(enc.starts_with("dpapi:"));
        assert_eq!(decrypt(Some(&enc)).as_deref(), Some("tok"));
        assert_eq!(encrypt(None), None);
        assert_eq!(encrypt(Some("")), None);
    }

    #[test]
    fn plain_decodes() {
        assert_eq!(decrypt(Some("plain:dG9r")).as_deref(), Some("tok"));
        assert_eq!(decrypt(None), None);
    }

    #[test]
    fn defaults_when_missing() {
        let (_d, p) = tmp_cfg();
        let c = Config::open(p);
        let s = c.settings();
        assert_eq!(s.title_filter, "!rubinot");
        assert_eq!(s.watch_mode, "leve");
        assert_eq!(s.check_online_sec, 60.0);
        assert!(s.autostart && s.join_chat && s.title_boost);
        assert_eq!(s.boost_words_3x, "3x, x3, triplo, triple");
        assert_eq!(s.boost_words_2x, "2x, x2, dobro, dobrado, double, boost, boosted, boostado");
        assert!(c.channels().is_empty());
    }

    #[test]
    fn corrupt_file_is_moved_aside() {
        let (d, p) = tmp_cfg();
        std::fs::write(&p, "{nao json").unwrap();
        let c = Config::open(p);
        assert_eq!(c.settings().watch_mode, "leve");
        assert!(d.path().join("c.json.corrompido").exists());
    }

    #[test]
    fn non_utf8_file_is_moved_aside() {
        let (d, p) = tmp_cfg();
        std::fs::write(&p, b"{\"channels\":[\"canal\xe7\"],\"accounts\":[{\"user_id\":\"1\"}]}").unwrap();
        let c = Config::open(p);
        assert!(d.path().join("c.json.corrompido").exists(), "arquivo ANSI deve ser guardado, não sobrescrito");
        c.set_channels(&["novo".to_string()]);
        assert!(std::fs::read(d.path().join("c.json.corrompido")).unwrap().contains(&0xe7));
    }

    #[test]
    fn unreadable_file_is_never_overwritten() {
        use std::os::windows::fs::OpenOptionsExt;
        let (_d, p) = tmp_cfg();
        let original = r#"{"channels":["a"],"accounts":[{"user_id":"1","login":"x"}]}"#;
        std::fs::write(&p, original).unwrap();
        let lock = std::fs::OpenOptions::new().read(true).share_mode(0).open(&p).unwrap();
        let c = Config::open(p.clone());
        drop(lock);
        c.set_channels(&["b".to_string()]);
        assert_eq!(std::fs::read_to_string(&p).unwrap(), original);
    }

    #[test]
    fn roundtrip_preserves_unknown_and_ints() {
        let (_d, p) = tmp_cfg();
        std::fs::write(
            &p,
            r#"{"channels":["a"],"settings":{"skip_hours":4,"futuro":true},"extra":{"x":1}}"#,
        )
        .unwrap();
        let c = Config::open(p.clone());
        assert_eq!(c.settings().skip_hours, 4.0);
        c.set_channels(&["b".to_string()]);
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
        assert_eq!(v["settings"]["skip_hours"], json!(4));
        assert!(v["settings"]["skip_hours"].is_u64());
        assert_eq!(v["settings"]["futuro"], json!(true));
        assert_eq!(v["extra"]["x"], json!(1));
        assert_eq!(v["channels"], json!(["b"]));
    }

    #[test]
    fn set_channels_dedups_and_normalizes() {
        let (_d, p) = tmp_cfg();
        let c = Config::open(p);
        c.set_channels(&["@A".into(), "a".into(), "B".into()]);
        assert_eq!(c.channels(), vec!["a", "b"]);
    }

    #[test]
    fn accounts_flow() {
        let (_d, p) = tmp_cfg();
        let c = Config::open(p.clone());
        c.upsert_account("conta", "42", "dev", "tok", Some("ref"));
        let a = c.get_account("42").unwrap();
        assert!(a.enabled);
        assert_eq!(a.login, "conta");
        assert_eq!(a.device_id, "dev");
        assert_eq!(decrypt(a.token.as_deref()).as_deref(), Some("tok"));
        c.update_tokens("42", "t2", None);
        let a = c.get_account("42").unwrap();
        assert_eq!(decrypt(a.token.as_deref()).as_deref(), Some("t2"));
        assert_eq!(decrypt(a.refresh.as_deref()).as_deref(), Some("ref"));
        c.set_account_enabled("42", false);
        assert!(!Config::open(p.clone()).get_account("42").unwrap().enabled);
        c.remove_account("42");
        assert!(c.accounts().is_empty());
    }

    #[test]
    fn boosts_expire() {
        let (_d, p) = tmp_cfg();
        let c = Config::open(p);
        c.set_boost("c", Some(now() + 3600.0));
        c.set_boost("d", Some(now() - 1.0));
        let b = c.boosts();
        assert!(b.contains_key("c") && !b.contains_key("d"));
        c.set_boost("c", None);
        assert!(!c.boosts().contains_key("c"));
    }

    #[test]
    fn writes_unescaped_utf8_with_indent() {
        let (_d, p) = tmp_cfg();
        let c = Config::open(p.clone());
        c.update_setting("title_filter", json!("ação"));
        let raw = std::fs::read_to_string(&p).unwrap();
        assert!(raw.contains("ação"));
        assert!(raw.contains("\n  \""));
        assert_eq!(Config::open(p).settings().title_filter, "ação");
    }
}
