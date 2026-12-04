# Twitch Drops Lite em Rust — plano de implementação

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Reescrever o app de bandeja TwitchDropsLite (Python 1.3.0) em Rust, com paridade de funcionalidades e o menor consumo de RAM possível.

**Architecture:** Um único `.exe` em `rust/`. A thread principal roda o loop de mensagens do Windows (janela WinSafe + ícone da bandeja). Cada conta tem 1 thread de minerador e 1 de chat. O minerador é uma máquina de estados (`step()`) testável com Twitch e relógio falsos, igual ao Python. `src/*.py` é a especificação de comportamento: em caso de dúvida, faça o que o Python faz.

**Tech Stack:** Rust stable (MSVC), `winsafe` (gui, user, kernel, shell, advapi), `ureq` 3 (native-tls, cookies, json, gzip), `tungstenite` (native-tls), `serde_json` (preserve_order), `log`, `time`, `base64`, `rand`. Dev: `tempfile`.

**Spec:** `docs/superpowers/specs/2026-12-04-rust-rewrite-design.md`

## Global Constraints

- Tudo vive em `rust/`. Não alterar nada em `src/`, `tests/` nem nos `.bat` do Python.
- Sem runtime assíncrono (tokio/async-std), sem `reqwest`, sem `rustls`/OpenSSL, sem crate `regex` (usar parsing manual; `regex-lite` só se inevitável).
- `ureq` com `default-features = false`, TLS sempre configurado no Agent com `TlsProvider::NativeTls`. Preferir as raízes do Windows a raízes embutidas, se o ureq permitir com native-tls.
- Perfil release: `lto = true`, `codegen-units = 1`, `panic = "abort"`, `strip = true`, `opt-level = "s"`. Perfil dev: `debug = 0`, para economizar disco.
- Threads de trabalho criadas com `std::thread::Builder::new().stack_size(256 * 1024)`.
- `#![windows_subsystem = "windows"]` no binário (sem console).
- Dados em `%APPDATA%\TwitchDropsLite\`, ou em `%TDL_DATA_DIR%` se a variável existir. Com `TDL_DATA_DIR` definido, **nunca** tocar a chave Run.
- `config.json`: mesmo formato do Python, chaves desconhecidas preservadas, números mantêm o tipo, gravação atômica (`.tmp` + rename), indentação de 2 espaços, UTF-8 sem escapar acentos.
- Tokens: `dpapi:` + base64 (CryptProtectData, sem entropia, flags 0); `plain:` + base64 como fallback de leitura.
- Log: `app.log`, rotação 1 000 000 bytes × 3 backups (`app.log.1`..`.3`), formato `[dd/mm HH:MM:SS] [origem] mensagem`, nível INFO.
- Instância única: TCP `127.0.0.1:47823`; a segunda instância envia `show` e sai.
- Autostart: `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`, valor `TwitchDropsLite` = `"<caminho do exe>" --minimized`.
- Constantes Twitch (`CLIENT_ID`, `USER_AGENT`, `LOGIN_URL`, `DEFAULT_OPS`, `RAW_STREAM_QUERY`, URLs) copiadas literalmente de `src/twitch_api.py`.
- Intervalos do minerador (s): watch 20, drop 60, points 90, inventory 300, spade 60, validate 3600. Online = `max(30, check_online_sec)`.
- Textos da interface e do log: os mesmos do Python, em português.
- `APP_TITLE = "Twitch Drops Lite"`, `APP_VERSION = "2.0.0"`.
- Toda task termina com `cargo test` e `cargo clippy -- -D warnings` limpos, rodados em `rust/`.

## Review Focus

1. **Token expira no meio do farm** (GQL 401): o minerador descarta o client, reautentica (validate → refresh) e continua, sem matar a thread nem repetir o erro sem parar. → teste `auth_error_reconnects` (Task 5).
2. **Sem internet ao iniciar** (validate falha por rede): estado `erro` com "Sem conexão com a Twitch", nova tentativa depois de 30 s, sem marcar `auth_failed`. → teste `network_down_retries` (Task 5).
3. **`config.json` ausente, corrompido ou escrito pelo Python com chaves extras:** abre com os padrões; um arquivo corrompido vira `config.json.corrompido`; chaves extras e inteiros sobrevivem a um save. → testes `corrupt_file_is_moved_aside` e `roundtrip_preserves_unknown_and_ints` (Task 1).
4. **Canal assistido removido da lista ou lista esvaziada:** para de assistir e mostra "Adicione canais na aba Canais.". → teste `removed_channel_stops` (Task 5).
5. **Hash GQL desatualizado** (`PersistedQueryNotFound`): vira erro `Gql` com "PersistedQueryNotFound (<op>)", e `streams` passa para a consulta crua de forma permanente. → teste `persisted_query_not_found_is_gql_error` (Task 3) e fallback em `streams` (Task 4).

---

### Task 1: Crate, configuração e DPAPI

**Files:**
- Create: `rust/Cargo.toml`, `rust/.gitignore` (`/target`), `rust/src/main.rs` (só `mod config; fn main() {}` por enquanto), `rust/src/config.rs`

**Interfaces:**
- Produces:
  - `pub const APP_TITLE: &str; pub const APP_VERSION: &str;`
  - `pub fn data_dir() -> PathBuf` (cria a pasta; respeita `TDL_DATA_DIR`)
  - `pub fn normalize_channel(text: &str) -> String`
  - `pub fn encrypt(text: Option<&str>) -> Option<String>` / `pub fn decrypt(v: Option<&str>) -> Option<String>`
  - `pub struct Settings { autostart: bool, auto_claim_drops: bool, auto_claim_points: bool, fallback_after_min: f64, skip_after_min: f64, skip_hours: f64, check_online_sec: f64, join_chat: bool, title_filter: String, watch_mode: String, stall_skip: bool, hide_tip: bool, title_boost: bool, boost_hours: f64 }` (todos `pub`, `Clone`)
  - `pub struct Account { pub login: String, pub user_id: String, pub device_id: String, pub token: Option<String>, pub refresh: Option<String>, pub enabled: bool }` (token/refresh ainda criptografados)
  - `pub struct Config` (interno: `path` + `Mutex<serde_json::Value>`; `Send + Sync`) com `open(path: PathBuf) -> Config`, `channels() -> Vec<String>`, `set_channels(&[String])`, `boosts() -> HashMap<String, f64>` (só os com `until > agora real`), `set_boost(&str, Option<f64>)`, `settings() -> Settings`, `update_setting(&str, serde_json::Value)`, `gql_hashes() -> HashMap<String, String>`, `accounts() -> Vec<Account>`, `get_account(&str) -> Option<Account>`, `upsert_account(login, user_id, device_id, token: &str, refresh: Option<&str>)`, `update_tokens(user_id, token: &str, refresh: Option<&str>)`, `set_account_enabled(&str, bool)`, `remove_account(&str)`. Todo método que altera grava o arquivo.

- [ ] **Step 1: Escrever os testes em `config.rs` (`#[cfg(test)]`)**
  - `normalize`: `normalize_channel("https://www.twitch.tv/Gaules?x=1") == "gaules"`, `normalize_channel("@Alanzoka") == "alanzoka"`, `normalize_channel("  ") == ""`.
  - `dpapi_roundtrip`: `decrypt(encrypt(Some("tok")).as_deref()) == Some("tok")`, e `encrypt(Some("tok"))` começa com `"dpapi:"`; `encrypt(None) == None`.
  - `plain_decodes`: `decrypt(Some("plain:dG9r")) == Some("tok")`.
  - `defaults_when_missing`: `Config::open(tmp/"c.json")` → `settings().title_filter == "!rubinot"`, `watch_mode == "leve"`, `check_online_sec == 60.0`, `channels().is_empty()`.
  - `corrupt_file_is_moved_aside`: grava `"{nao json"` → `open` funciona com padrões e existe `c.json.corrompido`.
  - `roundtrip_preserves_unknown_and_ints`: grava `{"channels":["a"],"settings":{"skip_hours":4,"futuro":true},"extra":{"x":1}}`, `open`, `set_channels(&["b"])`, relê o arquivo como `Value`: `settings.skip_hours` é inteiro `4`, `settings.futuro == true`, `extra.x == 1`, `channels == ["b"]`.
  - `set_channels_dedups_and_normalizes`: `set_channels(&["@A", "a", "B"])` → `["a", "b"]`.
  - `accounts_flow`: `upsert_account("conta","42","dev","tok",Some("ref"))` → `get_account("42")` com `enabled == true` e `decrypt(token) == "tok"`; `update_tokens("42","t2",None)` mantém o refresh; `set_account_enabled("42", false)`; `remove_account("42")` → `accounts().is_empty()`.
  - `boosts_expire`: `set_boost("c", Some(agora + 3600.0))` e `set_boost("d", Some(agora - 1.0))` → `boosts()` contém só `"c"`; `set_boost("c", None)` remove.
- [ ] **Step 2: Rodar `cargo test` e ver falhar** (funções não existem).
- [ ] **Step 3: Implementar `config.rs`** — merge de padrões igual a `Config.load` (padrões atualizados com o `settings` lido, outras chaves copiadas como estão); `serde_json` com `preserve_order`; números de `Settings` lidos com `as_f64()`; DPAPI via `winsafe` (feature `crypt`/`kernel`, o que expuser `CryptProtectData`) ou FFI direta para `crypt32`.
- [ ] **Step 4: Rodar `cargo test` e `cargo clippy -- -D warnings`.** Esperado: tudo passa.
- [ ] **Step 5: Commit** `feat(rust): config.json compatível e DPAPI`

---

### Task 2: Log com rotação e buffer para a aba Log

**Files:**
- Create: `rust/src/logbuf.rs`
- Modify: `rust/src/main.rs` (`mod logbuf;`)

**Interfaces:**
- Produces:
  - `pub fn init(path: PathBuf)` — instala um `log::Log` global (INFO+) que grava no arquivo com rotação e guarda as últimas 500 linhas num anel em memória.
  - `pub fn recent_since(seq: u64) -> (u64, Vec<String>)` — linhas mais novas que `seq` e o novo `seq`, para a GUI ler sem copiar tudo.
  - `pub fn clear_recent()`
  - Convenção: a origem é o `target` do `log` (ex.: `log::info!(target: &login, ...)`, `"app"`, `"twitch"`).
  - `pub fn format_line(dt: time::OffsetDateTime, target: &str, msg: &str) -> String` (horário local)

- [ ] **Step 1: Testes**
  - `format_matches_python`: `format_line(2026-12-04 09:05:07, "app", "oi") == "[04/12 09:05:07] [app] oi"`.
  - `ring_keeps_500`: escrever 600 linhas → `recent_since(0).1.len() == 500`, a primeira é a linha 101.
  - `rotation`: com um limite de teste de 100 bytes (constante injetável no construtor interno), escrever até rodar → existem `app.log` e `app.log.1`, e nunca `app.log.4`.
- [ ] **Step 2: Ver falhar.**
- [ ] **Step 3: Implementar.** Horário local via `time` (`local-offset`); se o offset falhar, usar UTC.
- [ ] **Step 4: `cargo test` + clippy passam.**
- [ ] **Step 5: Commit** `feat(rust): log com rotação e buffer`

---

### Task 3: Twitch — tipos e funções puras

**Files:**
- Create: `rust/src/twitch.rs` (parte pura + tipos + trait `Api`)

**Interfaces:**
- Produces:
  - Constantes do Python (`CLIENT_ID`, `CLIENT_URL`, `USER_AGENT`, `GQL_URL`, `LOGIN_URL`, `RAW_STREAM_QUERY`, `DEFAULT_OPS: &[(&str, &str, &str)]` = nome lógico, operationName, sha256).
  - `pub enum TwitchError { Auth(String), Gql(String), Net(String) }` (`Display` em português como no Python)
  - `pub struct StreamInfo { login, exists: bool, live: bool, id: Option<String>, display, broadcast_id: Option<String>, game, game_id, title }` (`Clone`, `Default`)
  - `pub struct CurrentDrop { drop_id, channel_id, game, cur: i64, req: i64 }`
  - `pub struct DropInfo { id, name, cur: i64, req: i64, claimed: bool, instance_id: Option<String> }`; `pub struct Campaign { id, name, game, drops: Vec<DropInfo> }`
  - `pub struct PointsCtx { balance: Option<i64>, claim_id: Option<String> }`
  - `pub struct TokenInfo { login, user_id, client_id }`; `pub struct Refreshed { access_token: String, refresh_token: Option<String> }`
  - `pub enum Tick { Ok, Offline, Erro }`
  - `pub struct WatchSession { pub login: String, pub playlist: Option<String>, pub playlist_full: bool, pub seen: Vec<String> }`
  - `pub trait Api: Send { fn token(&self) -> String; fn streams(&mut self, logins: &[String]) -> Result<HashMap<String, StreamInfo>, TwitchError>; fn watch_tick(&mut self, s: &mut WatchSession, full: bool) -> Tick; fn minute_watched(&mut self, info: &StreamInfo) -> bool; fn current_drop(&mut self, channel_id: &str) -> Result<Option<CurrentDrop>, TwitchError>; fn inventory(&mut self) -> Result<Vec<Campaign>, TwitchError>; fn claim_drop(&mut self, instance_id: &str) -> Result<bool, TwitchError>; fn points_context(&mut self, login: &str) -> Result<PointsCtx, TwitchError>; fn claim_points(&mut self, channel_id: &str, claim_id: &str) -> Result<bool, TwitchError>; fn team_members(&mut self, team: &str) -> Result<Vec<String>, TwitchError>; }`
  - Funções puras: `extract_token(&str) -> Option<String>`, `pick_lowest_variant(master: &str, base_url: &str, video_only: bool) -> Option<String>`, `parse_stream(login: &str, user: Option<&Value>) -> StreamInfo`, `find_key<'a>(v: &'a Value, key: &str) -> Option<&'a Value>`, `pub enum GqlCheck { Ok, Retry }` + `check_gql(data: &Value) -> Result<GqlCheck, TwitchError>`, `parse_current_drop(&Value) -> Option<CurrentDrop>`, `parse_inventory(&Value) -> Vec<Campaign>`, `parse_points(&Value) -> PointsCtx`, `minute_watched_payload(info: &StreamInfo, user_id: &str, client_time: &str) -> String` (o base64 do JSON compacto), `join_url(base: &str, rel: &str) -> String` (equivalente ao `urljoin` para URLs absolutas e relativas de playlist).

- [ ] **Step 1: Testes** (ports diretos + Review Focus)
  - `pick_lowest_variant`: o `master` de `tests/test_miner.py::test_pick_lowest_variant` → `"https://x/audio_only.m3u8"`; com `video_only` → `"https://x/160p30.m3u8"`.
  - `extract_token`: de `"https://www.twitch.tv/#access_token=abc123XYZ&scope=x"` → `"abc123XYZ"`; um token puro de 30 caracteres alfanuméricos → ele mesmo; `"oi"` → `None`.
  - `parse_stream_live_and_missing`: um `user` com `stream.id = 9` e `broadcastSettings.game.displayName = "Tibia"` → `live`, `broadcast_id == Some("9")`, `game == "Tibia"`; `None` → `exists == false`, `display == login`.
  - `persisted_query_not_found_is_gql_error`: `{"errors":[{"message":"PersistedQueryNotFound"}],"extensions":{"operationName":"X"}}` → `Err(Gql(m))` com `m` contendo `"PersistedQueryNotFound (X)"`.
  - `service_error_retries`: `{"errors":[{"message":"service timeout"}]}` → `Ok(Retry)`; `"server error"` → `Ok(Ok)`; `{"error":"x","status":401}` → `Err(Auth)`; mensagem com `"integrity"` → `Err(Gql)`; uma lista de itens é verificada item por item.
  - `inventory_claimed_counts_full`: drop com `self.isClaimed = true` e `requiredMinutesWatched = 60` → `cur == 60`, `claimed`; o nome vem dos `benefitEdges` juntados com `", "`.
  - `points_find_key`: `communityPoints` aninhado a qualquer profundidade → `balance` e `claim_id`.
  - `spade_payload`: decodificar o base64 → JSON array com `event == "minute-watched"`, `properties.user_id` **numérico** 42 para `"42"`, `channel_id`, `broadcast_id`, `minutes_logged == 1`, `player == "site"`.
  - `join_url_relative`: `join_url("https://h/a/b/index.m3u8", "seg1.ts") == "https://h/a/b/seg1.ts"`; com URL absoluta, retorna ela mesma.
- [ ] **Step 2: Ver falhar.**
- [ ] **Step 3: Implementar** — os parsers seguem `src/twitch_api.py` campo a campo (`or ""` / `or 0` viram defaults).
- [ ] **Step 4: `cargo test` + clippy.**
- [ ] **Step 5: Commit** `feat(rust): tipos e parsers da Twitch`

---

### Task 4: Twitch — cliente HTTP real

**Files:**
- Modify: `rust/src/twitch.rs` (ou `rust/src/twitch/client.rs`, se o arquivo passar de ~600 linhas)

**Interfaces:**
- Consumes: tudo da Task 3.
- Produces: `pub struct TwitchClient` com `pub fn new(token: &str, device_id: &str, user_id: &str, hash_overrides: &HashMap<String, String>) -> TwitchClient`, `impl Api for TwitchClient`; funções livres `pub fn validate_token(token: &str) -> Result<Option<TokenInfo>, TwitchError>`, `pub fn refresh_token(refresh: &str) -> Option<Refreshed>`, `pub fn new_device_id() -> String`; `pub fn agent() -> ureq::Agent` (native-tls, cookies, `http_status_as_error(false)`, timeout global de 15 s).

- [ ] **Step 1: Teste** `hash_override_only_valid`: um override com 64 caracteres troca o sha; com outro tamanho, ou um nome desconhecido, é ignorado (testar via `op_payload(name, vars) -> Value`, tornada `pub(crate)`).
- [ ] **Step 2: Ver falhar.**
- [ ] **Step 3: Implementar**, espelhando o Python:
  - `gql`: 3 tentativas; esperas de `2 + 3·tentativa` em erro de rede e `3 + 5·tentativa` em 5xx/429/`Retry`; 401 vira `Auth`.
  - `streams`: lotes de 20, fallback permanente para `RAW_STREAM_QUERY` em `PersistedQueryNotFound`.
  - `watch_tick`: no modo leve, HEAD nos últimos 6 segmentos; no reserva, GET lendo em blocos de 64 KiB e descartando, com `seen` limitado a 60.
  - `spade_url`: busca na twitch.tv, com cache estático `OnceLock<String>` e fallback `https://spade.twitch.tv/track`.
  - `team_members`: até 10 páginas.
  - `new_device_id`: cookie `unique_id` da twitch.tv, ou 32 hex aleatórios.
  - Um `ureq::Agent` por `TwitchClient`.
- [ ] **Step 4: Teste manual de fumaça** — `#[test] #[ignore] fn live_smoke()`, que lê `TDL_TOKEN` do ambiente, chama `validate_token` e `streams(&["gaules".into()])` e imprime. Rodar `cargo test -- --ignored live_smoke` com um token real, se houver; senão, registrar que foi pulado.
- [ ] **Step 5: `cargo test` + clippy, depois commit** `feat(rust): cliente HTTP da Twitch`

---

### Task 5: Minerador

**Files:**
- Create: `rust/src/miner.rs`

**Interfaces:**
- Consumes: `Config`, `Settings`, `decrypt` (Task 1); `Api`, tipos e `validate_token`/`refresh_token`/`TwitchClient` (Tasks 3–4).
- Produces:
  - `pub fn title_boost(title: &str) -> u8` (3, 2 ou 0). Sem regex: separar o título minúsculo em tokens alfanuméricos ASCII e comparar com `{3x, x3, triplo, triple}` → 3 e `{2x, x2, dobro, dobrado, double, boost, boosted, boostado}` → 2.
  - `pub trait ChatLink: Send { fn set_channel(&self, ch: Option<&str>); fn joined(&self) -> Option<String>; fn auth_failed(&self) -> bool; fn stop(&self); }`
  - `pub trait Backend: Send + Sync { fn validate(&self, token: &str) -> Result<Option<TokenInfo>, TwitchError>; fn refresh(&self, refresh: &str) -> Option<Refreshed>; fn client(&self, token: &str, device_id: &str, user_id: &str, hashes: &HashMap<String, String>) -> Box<dyn Api>; fn chat(&self, login: &str, token: Arc<Mutex<String>>) -> Box<dyn ChatLink>; }`
  - `pub struct Snapshot` (`Clone`), com os campos de `Miner.snapshot()` no Python: `user_id, login, state, text, channel: Option<String>, channel_info: StreamInfo, mode, drop: Option<DropView{id,name,game,cur,req}>, points: Option<i64>, bonus_claimed, drops_claimed, watched_sec, total_sec, paused, chat: &'static str, channels: HashMap<String, StreamInfo>, skipped: HashMap<String, f64>, inventory: Vec<Campaign>`
  - `pub struct Miner` com `pub fn new(cfg: Arc<Config>, user_id: &str, paused: Arc<AtomicBool>, backend: Arc<dyn Backend>, clock: Box<dyn Fn() -> f64 + Send>) -> Miner`, `pub fn step(&mut self)`, `pub fn snapshot(&self) -> Snapshot`, `pub fn poke(&mut self)`, `pub fn skip_current(&mut self, hours: Option<f64>)`, `pub fn clear_skips(&mut self)`. Os campos `current`, `sess`, `skipped`, `drops_claimed`, `bonus_claimed` ficam `pub(crate)` para os testes.
  - `pub struct MinerHandle` com `pub fn spawn(m: Miner) -> MinerHandle`, `snapshot()`, `poke()`, `skip_current()`, `clear_skips()`, `stop()`. A thread: aplica os comandos pendentes, chama `step`, publica o snapshot e espera 1 s num `Condvar` (que `stop` acorda); nos erros, espera 10 s. `Auth` → descarta o client. O nome da thread é `miner-<user_id>` e o stack é de 256 KiB.
  - `pub struct LiveBackend;` implementa `Backend` com as funções reais (o chat vem da Task 6; até lá, um `ChatLink` nulo).

- [ ] **Step 1: Portar os testes de `tests/test_miner.py`** — `FakeApi`, `FakeChat` e `FakeBackend` com estado compartilhado (`Arc<Mutex<FakeState>>`) e relógio falso começando em `1_000_000.0`; `run_for(m, clock, secs)` chama `step` e avança 1 s. Nomes e asserções iguais aos do Python: `priority_and_switch`, `offline_moves_to_next`, `fallback_then_skip`, `progress_keeps_light_mode`, `claims` (espera `claimed == ["42#camp#d1"]`), `paused_does_not_watch`, `no_skip_without_stall_option`, `title_filter_and_chat_and_spade`, `reserve_mode_setting`, `title_boost_regex` (os 6 casos), `boost_priority` (o boost manual usa o relógio real + 3600). Mais os do Review Focus:
  - `auth_error_reconnects`: `FakeApi.streams` retorna `Err(Auth)` uma vez → no próximo `step`, `backend.validate` é chamado de novo e `current` volta a ser `"b"`.
  - `network_down_retries`: `validate` retorna `Err(Net)` → `snapshot().state == "erro"` e o texto começa com `"Sem conexão com a Twitch"`; `auth_failed` continua `false`.
  - `removed_channel_stops`: assistindo `"b"`, `set_channels(&[])` + `poke` → `current == None` e `snapshot().text == "Adicione canais na aba Canais."`.
- [ ] **Step 2: Ver falhar.**
- [ ] **Step 3: Implementar `miner.rs`** — tradução de `src/miner.py`, método por método. A espera de 30 s em erro de rede não bloqueia `step`: grava `retry_at = now + 30` e retorna, para os testes não travarem.
- [ ] **Step 4: `cargo test` + clippy.**
- [ ] **Step 5: Commit** `feat(rust): minerador com testes portados`

---

### Task 6: Presença no chat

**Files:**
- Create: `rust/src/chat.rs`
- Modify: `rust/src/miner.rs` (`LiveBackend::chat` passa a criar `ChatPresence`)

**Interfaces:**
- Consumes: `ChatLink` (Task 5).
- Produces:
  - `pub enum ChatEvent { Pong(String), Welcome, AuthFailed, Reconnect, Other }` + `pub fn handle_line(line: &str) -> ChatEvent`
  - `pub fn join_plan(want: Option<&str>, joined: Option<&str>) -> (Vec<String>, Option<String>)` (comandos a enviar e o novo `joined`)
  - `pub struct ChatPresence` (`impl ChatLink`) com `pub fn start(login: &str, token: Arc<Mutex<String>>) -> ChatPresence` (thread `chat-<login>`, stack de 256 KiB)

- [ ] **Step 1: Testes**
  - `handle_line`: `"PING :tmi.twitch.tv"` → `Pong("PONG :tmi.twitch.tv")`; `":tmi.twitch.tv 001 conta :Welcome"` → `Welcome`; `":tmi NOTICE * :Login authentication failed"` → `AuthFailed`; `"Improperly formatted auth"` → `AuthFailed`; `":tmi RECONNECT"` → `Reconnect`.
  - `join_plan`: `(Some("b"), Some("a"))` → `["PART #a", "JOIN #b"]`, `Some("b")`; `(None, Some("a"))` → `["PART #a"]`, `None`; `(Some("a"), Some("a"))` → `[]`.
- [ ] **Step 2: Ver falhar.**
- [ ] **Step 3: Implementar** o loop de `src/chat.py`:
  - envio inicial de `CAP REQ :twitch.tv/membership`, `PASS oauth:<token>` e `NICK <login>`;
  - timeout de leitura de 5 s, PING a cada 240 s, queda depois de 360 s sem receber nada;
  - backoff de 5 s dobrando até 120 s, e 600 s depois de `AuthFailed`;
  - desconectar quando `want` for `None`;
  - `stop()` fecha o socket e acorda a thread.
  - URL: `wss://irc-ws.chat.twitch.tv:443`, `tungstenite` com native-tls.
- [ ] **Step 4: `cargo test` + clippy.**
- [ ] **Step 5: Commit** `feat(rust): presença no chat`

---

### Task 7: Núcleo do app — instância única, autostart, contas e comandos

**Files:**
- Create: `rust/src/app.rs`, `rust/src/autostart.rs`
- Modify: `rust/src/main.rs`

**Interfaces:**
- Consumes: Tasks 1–6.
- Produces:
  - `autostart.rs`: `pub fn command_line(exe: &Path) -> String` (`"\"<exe>\" --minimized"`); `pub fn set_enabled(on: bool) -> std::io::Result<()>` (não faz nada se `TDL_DATA_DIR` estiver definido).
  - `pub enum UiMsg { Show, Toast(String, Tone), LoginResult(bool, String), Quit }`, `pub enum Tone { Green, Red, Muted }`
  - `pub struct App` com `cfg: Arc<Config>`, `paused: Arc<AtomicBool>`, `tx: mpsc::Sender<UiMsg>` e métodos com os mesmos nomes de `main.py::App`: `start_miner`, `stop_miner`, `snapshots() -> Vec<Snapshot>`, `skip_current`, `clear_skips`, `set_channels`, `set_boost(ch, on)`, `import_team()`, `toggle_pause`, `save_setting(key, Value)` (com `"autostart"` chama `set_enabled`), `toggle_account`, `remove_account`, `login_with_text`, `login_embedded`, `finish_login(text) -> Result<String, String>` e `quit`.
  - `pub fn single_instance(port: u16, on_show: impl Fn() + Send + 'static) -> Option<TcpListener>`
  - `main.rs`: `--login <arquivo>` → `login::run` (Task 10; até lá um stub que sai); senão instância única → `logbuf::init` → `App` → `gui::run` (Task 8; até lá o app roda sem janela até receber Ctrl+C) → `process::exit(0)`.

- [ ] **Step 1: Testes**
  - `command_line_quotes`: `command_line(Path::new(r"C:\a b\x.exe")) == "\"C:\\a b\\x.exe\" --minimized"`.
  - `second_instance_shows_first`: numa porta livre, `single_instance(p, cb1)` → `Some`; `single_instance(p, cb2)` → `None` e `cb1` é chamado em até 2 s.
  - `finish_login_errors` (com um `Backend` falso): sem token → mensagem `"Não encontrei o token. Cole o endereço completo, que contém '#access_token='."`; `client_id` diferente → `"Esse token é de outro aplicativo. Use o link de login gerado por este programa."`; validate `None` → `"Token inválido ou expirado. Tente de novo."`; sucesso → `Ok("conta")`, a conta salva e ativa, e `device_id` preservado se ela já existia.
- [ ] **Step 2: Ver falhar.**
- [ ] **Step 3: Implementar.** `App` recebe `Arc<dyn Backend>`, para ser testável. `import_team` usa o client de um minerador ativo ou um `TwitchClient` sem `Authorization`, e manda os toasts com os textos de `main.py`.
- [ ] **Step 4: `cargo test` + clippy. Manual:** `$env:TDL_DATA_DIR="$env:TEMP\tdl-teste"; cargo run`, abrir uma segunda vez → a segunda sai na hora (ver no log).
- [ ] **Step 5: Commit** `feat(rust): núcleo do app`

---

### Task 8: Janela, bandeja, barra de status e Painel

**Files:**
- Create: `rust/src/gui/mod.rs`, `rust/src/gui/tray.rs`, `rust/src/gui/painel.rs`
- Modify: `rust/src/main.rs`

**Interfaces:**
- Consumes: `App`, `UiMsg`, `Snapshot`, `logbuf`.
- Produces:
  - `pub fn run(app: App, rx: mpsc::Receiver<UiMsg>, start_hidden: bool)` — bloqueia até Sair.
  - `pub fn tray_title(snaps: &[Snapshot], paused: bool) -> String` (o texto de `update_tray`, cortado em 127 caracteres)
  - `pub fn live_coins(total_sec: u64) -> u64` (`total_sec / 300 * 10`) e `pub fn next_block(total_sec: u64) -> (u64, u64)` (progresso e segundos que faltam para o próximo bloco de 5 min, como em `_refresh_painel`)
  - `pub fn fmt_dur(sec: u64) -> String` (igual a `gui.py::fmt_dur`)

- [ ] **Step 1: Testes das funções puras**
  - `tray_title`: pausado → `"Twitch Drops Lite — pausado"`; uma conta em `"b"` com drop 5/60 → contém `"conta: b 5/60m"`; mais de 127 caracteres → cortado em 127.
  - `live_coins(299) == 0`, `live_coins(600) == 20`; `next_block(320) == (20, 280)`.
  - `fmt_dur`: os mesmos casos que `gui.py::fmt_dur` produz (ler a função e copiar 3 exemplos).
- [ ] **Step 2: Ver falhar.**
- [ ] **Step 3: Implementar a janela WinSafe**
  - **Bandeja e ciclo de vida:**
    - uma janela invisível dona do ícone da bandeja (`Shell_NotifyIcon`), com menu Abrir (padrão no duplo clique) / Pausado (com marca) / Sair;
    - ícones ativo/ocioso vindos dos recursos (Task 10; até lá, o ícone padrão do Windows);
    - a janela principal é criada ao abrir e destruída ao fechar. Se o WinSafe não permitir, esconder e anotar no commit.
  - **Timers:**
    - timer de 250 ms: drena `rx`;
    - a cada 4 ticks: `tray_title` + troca de ícone só quando mudam; refresh da janela só se ela existir.
  - **Abas e barra de status:**
    - abas Painel | Canais | Contas | Configurações | Log (só o Painel nesta task; as outras ficam vazias);
    - barra de status com o ponto de estado e o texto de `_refresh_sidebar` (Sem contas / Pausado / Atenção / Farmando / Aguardando), o botão Pausar/Retomar e toasts temporários de 2,2 s.
  - **Painel:**
    - lembrete com botão fechar (`hide_tip`);
    - 4 totais: ASSISTINDO, TEMPO ASSISTIDO, LIVE COINS (EST.) e BAÚS DE PONTOS;
    - ListView com as colunas da spec;
    - botão "Pular canal" da conta selecionada.
  - Sem contas, abre direto na aba Contas; `--minimized` inicia só na bandeja.
- [ ] **Step 4: `cargo test` + clippy. Manual** com `TDL_DATA_DIR` e uma conta de teste: o ícone aparece; Abrir/Fechar funcionam; Pausado marca e desmarca; o Painel atualiza a cada segundo; Sair encerra o processo.
- [ ] **Step 5: Commit** `feat(rust): janela, bandeja e painel`

---

### Task 9: Abas Canais, Contas, Configurações e Log

**Files:**
- Create: `rust/src/gui/canais.rs`, `rust/src/gui/contas.rs`, `rust/src/gui/config.rs`, `rust/src/gui/log.rs`

**Interfaces:**
- Consumes: Task 8 (`gui::run` e a estrutura das abas), métodos de `App`.
- Produces: `pub fn channel_status(ch: &str, snaps: &[Snapshot], settings: &Settings, boosts: &HashMap<String, f64>, now: f64) -> (String, Option<u8>)` — o texto do status e o selo de boost, seguindo `gui.py::_refresh_canais`.

- [ ] **Step 1: Testes de `channel_status`**: pulado → começa com `"PULADO ATÉ"`; ao vivo sem o filtro no título → `"ignorado"` (texto exato do Python); inexistente → `"não encontrado"`; com boost manual → começa com `"⚡ BOOST ATÉ"`; título com 2x → selo `Some(2)`.
- [ ] **Step 2: Ver falhar.**
- [ ] **Step 3: Implementar as abas**
  - **Canais:**
    - campo + Adicionar (com `normalize_channel`; vazio ou duplicado → toast);
    - Importar time RubinOT;
    - ListView (# │ Canal │ Status);
    - ↑ / ↓ / ⚡ Boost / Remover / Limpar pulos.
  - **Contas:**
    - ListView (login │ ativa │ estado);
    - Entrar com a Twitch (`login_embedded`);
    - Colar endereço… (um diálogo com Edit + OK chama `login_with_text`);
    - Ativar/Desativar;
    - Remover, com confirmação via `MessageBox`;
    - o resultado de `UiMsg::LoginResult` aparece na barra de status.
  - **Configurações:**
    - checkboxes: autostart, auto_claim_drops, auto_claim_points, join_chat, title_boost, stall_skip;
    - campos numéricos com limites e unidade iguais a `gui.py::_build_config`;
    - filtro de título (salva ao perder o foco ou com Enter);
    - Leve/Reserva em radio buttons;
    - Abrir pasta de dados (`ShellExecute` em `data_dir()`).
  - **Log:** Edit multilinha somente leitura, alimentado por `logbuf::recent_since` (só enquanto a aba está visível) + botão Limpar.
- [ ] **Step 4: `cargo test` + clippy. Manual** com `TDL_DATA_DIR`: adicionar, reordenar, dar boost e remover canal; desativar e reativar conta; mudar cada configuração e conferir no `config.json`; o Log mostra linhas novas.
- [ ] **Step 5: Commit** `feat(rust): abas canais, contas, configurações e log`

---

### Task 10: Login embutido, ícones, build e medição

**Files:**
- Create: `rust/src/login.rs`, `rust/build.rs`, `rust/assets/icon_on.ico`, `rust/assets/icon_off.ico`, `rust/app.rc` (ou o que o crate de recurso escolhido pedir), `rust/build.bat`
- Modify: `rust/src/main.rs`, `README.md` (seção "Versão Rust")

**Interfaces:**
- Consumes: `twitch::LOGIN_URL`, `twitch::extract_token`; `App::login_embedded` (Task 7) já abre `<exe> --login <arquivo temporário>` e lê o arquivo.
- Produces: `pub fn run(out: &Path)` — janela WebView2 520×780 com o título `"Login na Twitch — Twitch Drops Lite"`. Pasta de dados do WebView2 temporária e apagada ao sair. A cada 400 ms confere a URL; com `access_token=`, grava o token em `out` e sai.

- [ ] **Step 1: Gerar os ícones** com o Python atual: `python -c "import sys; sys.path.insert(0,'src'); from icon import make_icon; make_icon(64, True).save('rust/assets/icon_on.ico'); make_icon(64, False).save('rust/assets/icon_off.ico')"` (conferir a assinatura de `make_icon` em `src/icon.py` antes). Embutir via `build.rs` (`embed-resource` ou `winresource`, o mais leve) e usar o ativo como ícone do `.exe`.
- [ ] **Step 2: Implementar `login.rs`** com `webview2-com` direto ou `wry`. Escolher o que der menos código e menos dependências; registrar a escolha no commit.
- [ ] **Step 3: `rust/build.bat`**: `cargo build --release` e copiar `target\release\twitch_drops_lite.exe` para `rust\dist\TwitchDropsLite.exe`. No README, explicar como gerar, como testar com `TDL_DATA_DIR` e como fazer a troca: fechar o Python, rodar o `.exe` novo uma vez para regravar a chave Run.
- [ ] **Step 4: Verificação ponta a ponta** (com `TDL_DATA_DIR` e uma conta real de teste):
  - o login embutido adiciona a conta;
  - a opção colar endereço também funciona;
  - farmar 10 min no modo `leve`: o log mostra "Assistindo …", "Entrou no chat de …" e nenhum erro repetido;
  - `cargo test` passa;
  - ida e volta com o Python: `python -c "import sys; sys.path.insert(0,'src'); import config; c=config.Config(r'<TDL_DATA_DIR>\config.json'); print(c.channels, [a['login'] for a in c.accounts], config.decrypt(c.accounts[0]['token'])[:4])"` imprime os canais, as contas e o começo do token gravados pelo Rust.
- [ ] **Step 5: Medição** — com a janela fechada depois de 10 min, rodar `Get-Process TwitchDropsLite | Select-Object Id, WorkingSet64, PrivateMemorySize64` e registrar os números no README, ao lado dos 92 MB / 96 MB do Python. Repetir com a janela aberta. Se passar de ~10 MB fechada, investigar antes de concluir (ex.: janela escondida em vez de destruída, raízes TLS embutidas).
- [ ] **Step 6: Commit** `feat(rust): login, ícones, build e medição`
