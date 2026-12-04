//! Textos da interface calculados a partir dos snapshots (sem Win32, testável).

use crate::config::APP_TITLE;
use crate::miner::{title_boost, Snapshot};
use std::collections::HashMap;

pub fn fmt_dur(sec: u64) -> String {
    let m = sec / 60;
    if m < 60 {
        format!("{m} min")
    } else {
        format!("{}h {:02}m", m / 60, m % 60)
    }
}

pub fn short(text: &str, n: usize) -> String {
    let t = text.trim();
    if t.chars().count() <= n {
        t.to_string()
    } else {
        format!("{}…", t.chars().take(n - 1).collect::<String>())
    }
}

/// 1234567 -> "1.234.567"
pub fn thousands(n: i64) -> String {
    let digits = n.unsigned_abs().to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push('.');
        }
        out.push(c);
    }
    if n < 0 { format!("-{out}") } else { out }
}

pub fn live_coins(total_sec: u64) -> u64 {
    total_sec / 300 * 10
}

/// (segundos já feitos no bloco de 5 min, segundos que faltam)
pub fn next_block(watched_sec: u64) -> (u64, u64) {
    let done = watched_sec % 300;
    (done, 300 - done)
}

pub fn next_block_text(watched_sec: u64) -> String {
    let rem = next_block(watched_sec).1;
    format!("faltam {}:{:02}", rem / 60, rem % 60)
}

fn display(s: &Snapshot) -> String {
    let d = &s.channel_info.display;
    if d.is_empty() { s.channel.clone().unwrap_or_default() } else { d.clone() }
}

/// Texto da dica do ícone da bandeja (máx. 127 caracteres), como `update_tray` do Python.
pub fn tray_title(snaps: &[Snapshot], paused: bool) -> String {
    let title = if paused {
        format!("{APP_TITLE} — pausado")
    } else {
        let parts: Vec<String> = snaps
            .iter()
            .map(|s| match &s.channel {
                Some(ch) => {
                    let prog = s.drop.as_ref().filter(|d| d.req > 0).map(|d| format!(" {}/{}m", d.cur, d.req)).unwrap_or_default();
                    format!("{}: {ch}{prog}", s.login)
                }
                None => format!("{}: ocioso", s.login),
            })
            .collect();
        if parts.is_empty() { APP_TITLE.to_string() } else { format!("{APP_TITLE}\n{}", parts.join("\n")) }
    };
    title.chars().take(127).collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dot {
    Faint,
    Muted,
    Red,
    Green,
    Amber,
}

/// Estado geral (ponto, título, detalhe), como `_refresh_sidebar`.
pub fn sidebar(snaps: &[Snapshot], paused: bool) -> (Dot, String, String) {
    let watching: Vec<&Snapshot> = snaps.iter().filter(|s| s.channel.is_some()).collect();
    let problem = snaps.iter().find(|s| s.state == "auth" || s.state == "erro");
    if snaps.is_empty() {
        (Dot::Faint, "Sem contas".into(), "Conecte uma conta para começar.".into())
    } else if paused {
        (Dot::Muted, "Pausado".into(), "Nada está sendo assistido.".into())
    } else if let Some(p) = problem {
        (Dot::Red, "Atenção".into(), short(&p.text, 70))
    } else if !watching.is_empty() {
        let mut names: Vec<String> = watching.iter().map(|s| display(s)).collect();
        names.sort();
        names.dedup();
        (Dot::Green, "Farmando".into(), format!("{} de {} conta(s) em {}", watching.len(), snaps.len(), short(&names.join(", "), 40)))
    } else {
        (Dot::Amber, "Aguardando".into(), "Nenhum canal elegível online.".into())
    }
}

/// Os 4 totais do Painel: (valor, detalhe) de ASSISTINDO, TEMPO ASSISTIDO, LIVE COINS (EST.), BAÚS DE PONTOS.
pub fn painel_stats(snaps: &[Snapshot], paused: bool) -> [(String, String); 4] {
    let watching: Vec<&Snapshot> = snaps.iter().filter(|s| s.channel.is_some() && !s.paused).collect();
    let watch = match watching.first() {
        Some(w) => {
            let extra = if watching.len() > 1 { format!("  +{} conta(s)", watching.len() - 1) } else { String::new() };
            (short(&display(w), 16), short(&w.channel_info.game, 26) + &extra)
        }
        None => ("—".into(), if paused { "pausado".into() } else { "nenhum canal elegível".into() }),
    };
    let total: u64 = snaps.iter().map(|s| s.total_sec).sum();
    let time = (if snaps.is_empty() { "—".into() } else { fmt_dur(total) }, "desde que o app abriu".into());
    let coins: u64 = snaps.iter().map(|s| live_coins(s.total_sec)).sum();
    let bonus: u32 = snaps.iter().map(|s| s.bonus_claimed).sum();
    let pts = snaps.iter().find_map(|s| s.points);
    [
        watch,
        time,
        (thousands(coins as i64), "10 a cada 5 min".into()),
        (bonus.to_string(), pts.map(|p| format!("saldo: {} pts", thousands(p))).unwrap_or("automático".into())),
    ]
}

pub const PAINEL_COLS: &[(&str, i32)] = &[
    ("Conta", 90),
    ("Canal", 110),
    ("Jogo", 90),
    ("Título", 170),
    ("Boost", 100),
    ("Modo", 115),
    ("Chat", 95),
    ("Assistindo há", 85),
    ("Próx. 5 min", 80),
    ("Drop", 110),
    ("Estado", 95),
];

/// Uma linha do Painel por conta (colunas de PAINEL_COLS).
pub fn painel_row(s: &Snapshot, boosts: &HashMap<String, f64>, use_title: bool) -> Vec<String> {
    let pill = if s.paused {
        "PAUSADO"
    } else if s.state == "assistindo" {
        "● AO VIVO"
    } else if s.state == "auth" || s.state == "erro" {
        "ATENÇÃO"
    } else {
        "AGUARDANDO"
    };
    let Some(ch) = s.channel.as_ref().filter(|_| !s.paused) else {
        let head = if s.paused { "Pausado" } else { "Nada para assistir agora" };
        let detail = if s.paused { "Clique em Retomar na barra de status." } else { s.text.as_str() };
        let mut r = vec![s.login.clone(), head.into(), String::new(), detail.into()];
        r.resize(PAINEL_COLS.len() - 1, String::new());
        r.push(pill.into());
        return r;
    };
    let info = &s.channel_info;
    let tb = if use_title { title_boost(&info.title) } else { 0 };
    let boost = if boosts.contains_key(ch) {
        "⚡ BOOST MANUAL".to_string()
    } else if tb > 0 {
        format!("POSSÍVEL {tb}X")
    } else {
        String::new()
    };
    let chat = match s.chat {
        "conectado" => "CHAT ✓",
        "conectando" => "CHAT …",
        "recusado" => "CHAT RECUSADO",
        "desligado" => "CHAT DESLIGADO",
        _ => "CHAT —",
    };
    let mode = if s.mode == "reserva" { "MODO RESERVA 160p" } else { "MODO LEVE" };
    let drop = s.drop.as_ref().filter(|d| d.req > 0).map(|d| format!("{}/{} min", d.cur, d.req)).unwrap_or_default();
    vec![
        s.login.clone(),
        display(s),
        info.game.clone(),
        short(&info.title, 90),
        boost,
        mode.into(),
        chat.into(),
        fmt_dur(s.watched_sec),
        next_block_text(s.watched_sec),
        drop,
        pill.into(),
    ]
}

/// "HH:MM" local de um instante `t` (epoch), sabendo que agora é `now`.
pub fn clock_hm(t: f64, now: f64) -> String {
    let l = crate::logbuf::local_now();
    let day = l.hour as i64 * 3600 + l.minute as i64 * 60 + l.second as i64;
    let at = (day + (t - now) as i64).rem_euclid(86_400);
    format!("{:02}:{:02}", at / 3600, at % 3600 / 60)
}

/// Texto do status de um canal na aba Canais e o selo de boost do título (igual a `_refresh_canais`).
pub fn channel_status(ch: &str, snaps: &[Snapshot], settings: &crate::config::Settings, boosts: &HashMap<String, f64>, now: f64) -> (String, Option<u8>) {
    let flt = settings.title_filter.trim();
    let info = snaps.iter().find_map(|s| s.channels.get(ch));
    let watching = snaps.iter().any(|s| s.channel.as_deref() == Some(ch));
    let skipped = snaps.iter().filter_map(|s| s.skipped.get(ch)).copied().filter(|&t| t > now).reduce(f64::max);
    let connected = snaps.iter().any(|s| s.state != "auth" && s.state != "erro");
    let sub = match info {
        None if connected => "verificando…".to_string(),
        None => "conecte uma conta para verificar".to_string(),
        Some(i) if !i.exists => "canal não encontrado".to_string(),
        Some(i) if i.live && !flt.is_empty() && !i.title.to_lowercase().contains(&flt.to_lowercase()) => format!("ao vivo, mas sem \"{flt}\" no título (ignorado)"),
        Some(i) if i.live => [i.game.clone(), short(&i.title, 55)].into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join("  ·  "),
        Some(_) => "offline".to_string(),
    };
    let mut parts = Vec::new();
    if let Some(&until) = boosts.get(ch) {
        parts.push(format!("⚡ BOOST ATÉ {}", clock_hm(until, now)));
    }
    if watching {
        parts.push("▶ ASSISTINDO".to_string());
    } else if let Some(t) = skipped {
        parts.push(format!("PULADO ATÉ {}", clock_hm(t, now)));
    }
    parts.push(sub);
    let tb = match info {
        Some(i) if settings.title_boost && i.live && !boosts.contains_key(ch) => title_boost(&i.title),
        _ => 0,
    };
    (parts.join("  ·  "), (tb > 0).then_some(tb))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::miner::{DropView, Snapshot};
    use crate::twitch::StreamInfo;
    use std::collections::HashMap;

    fn snap(login: &str, channel: Option<&str>) -> Snapshot {
        Snapshot {
            user_id: "1".into(),
            login: login.into(),
            state: if channel.is_some() { "assistindo".into() } else { "ocioso".into() },
            text: "Nenhum canal da lista está online. Aguardando…".into(),
            channel: channel.map(str::to_string),
            channel_info: StreamInfo {
                login: channel.unwrap_or("").into(),
                display: channel.map(str::to_uppercase).unwrap_or_default(),
                game: "Tibia".into(),
                title: "live !rubinot 2x".into(),
                live: true,
                ..Default::default()
            },
            mode: "leve".into(),
            chat: "conectado",
            ..Default::default()
        }
    }

    #[test]
    fn fmt_dur_like_python() {
        assert_eq!(fmt_dur(0), "0 min");
        assert_eq!(fmt_dur(59 * 60 + 59), "59 min");
        assert_eq!(fmt_dur(3600 + 5 * 60), "1h 05m");
        assert_eq!(fmt_dur(26 * 3600), "26h 00m");
    }

    #[test]
    fn short_and_thousands() {
        assert_eq!(short("  abc  ", 5), "abc");
        assert_eq!(short("abcdef", 4), "abc…");
        assert_eq!(thousands(1234567), "1.234.567");
        assert_eq!(thousands(999), "999");
    }

    #[test]
    fn coins_and_block() {
        assert_eq!(live_coins(299), 0);
        assert_eq!(live_coins(600), 20);
        assert_eq!(next_block(320), (20, 280));
        assert_eq!(next_block_text(320), "faltam 4:40");
    }

    #[test]
    fn tray_title_texts() {
        assert_eq!(tray_title(&[], true), "Twitch Drops Lite — pausado");
        let mut s = snap("conta", Some("b"));
        s.drop = Some(DropView { id: "d".into(), name: "x".into(), game: "g".into(), cur: 5, req: 60 });
        let t = tray_title(&[s, snap("outra", None)], false);
        assert!(t.contains("conta: b 5/60m"), "{t}");
        assert!(t.contains("outra: ocioso"), "{t}");
        let many: Vec<Snapshot> = (0..20).map(|i| snap(&format!("conta_longa_{i}"), Some("canal_bem_longo"))).collect();
        assert_eq!(tray_title(&many, false).chars().count(), 127);
    }

    #[test]
    fn sidebar_states() {
        assert_eq!(sidebar(&[], false).1, "Sem contas");
        assert_eq!(sidebar(&[snap("c", Some("b"))], true).1, "Pausado");
        let mut bad = snap("c", None);
        bad.state = "auth".into();
        bad.text = "Sessão expirada.".into();
        assert_eq!(sidebar(&[bad], false), (Dot::Red, "Atenção".into(), "Sessão expirada.".into()));
        let (d, st, sub) = sidebar(&[snap("c", Some("b")), snap("d", None)], false);
        assert_eq!((d, st.as_str()), (Dot::Green, "Farmando"));
        assert_eq!(sub, "1 de 2 conta(s) em B");
        assert_eq!(sidebar(&[snap("c", None)], false).1, "Aguardando");
    }

    #[test]
    fn painel_stats_values() {
        let mut a = snap("a", Some("b"));
        a.total_sec = 900;
        a.bonus_claimed = 2;
        a.points = Some(12345);
        let st = painel_stats(&[a], false);
        assert_eq!(st[0], ("B".to_string(), "Tibia".to_string()));
        assert_eq!(st[1].0, "15 min");
        assert_eq!(st[2].0, "30");
        assert_eq!(st[3], ("2".to_string(), "saldo: 12.345 pts".to_string()));
        assert_eq!(painel_stats(&[], false)[0], ("—".to_string(), "nenhum canal elegível".to_string()));
    }

    #[test]
    fn painel_row_columns() {
        let mut s = snap("conta", Some("b"));
        s.watched_sec = 320;
        let boosts: HashMap<String, f64> = HashMap::new();
        let r = painel_row(&s, &boosts, true);
        assert_eq!(r[0], "conta");
        assert_eq!(r[1], "B");
        assert_eq!(r[4], "POSSÍVEL 2X");
        assert_eq!(r[5], "MODO LEVE");
        assert_eq!(r[6], "CHAT ✓");
        assert_eq!(r[7], "5 min");
        assert_eq!(r[8], "faltam 4:40");
        assert_eq!(r[10], "● AO VIVO");
        let mut b = HashMap::new();
        b.insert("b".to_string(), 1.0);
        assert_eq!(painel_row(&s, &b, true)[4], "⚡ BOOST MANUAL");
        let idle = painel_row(&snap("x", None), &boosts, true);
        assert_eq!(idle[1], "Nada para assistir agora");
        assert_eq!(idle[10], "AGUARDANDO");
    }

    fn settings(filter: &str) -> crate::config::Settings {
        crate::config::Settings {
            autostart: true,
            auto_claim_drops: true,
            auto_claim_points: true,
            fallback_after_min: 10.0,
            skip_after_min: 20.0,
            skip_hours: 4.0,
            check_online_sec: 60.0,
            join_chat: true,
            title_filter: filter.into(),
            watch_mode: "leve".into(),
            stall_skip: false,
            hide_tip: false,
            title_boost: true,
            boost_hours: 3.0,
        }
    }

    fn known(ch: &str, live: bool, title: &str) -> Snapshot {
        let mut s = snap("ana", None);
        s.channels.insert(ch.into(), StreamInfo { login: ch.into(), exists: true, live, title: title.into(), game: "Tibia".into(), ..Default::default() });
        s
    }

    #[test]
    fn channel_status_skipped() {
        let mut s = known("gaules", false, "");
        s.skipped.insert("gaules".into(), 1_000.0 + 3600.0);
        let (txt, _) = channel_status("gaules", &[s], &settings(""), &HashMap::new(), 1_000.0);
        assert!(txt.starts_with("PULADO ATÉ "), "{txt}");
    }

    #[test]
    fn channel_status_live_without_filter_is_ignored() {
        let s = known("gaules", true, "jogando cs");
        let (txt, _) = channel_status("gaules", &[s], &settings("!rubinot"), &HashMap::new(), 0.0);
        assert_eq!(txt, "ao vivo, mas sem \"!rubinot\" no título (ignorado)");
    }

    #[test]
    fn channel_status_not_found_and_unknown() {
        let mut s = snap("ana", None);
        s.channels.insert("xyz".into(), StreamInfo { login: "xyz".into(), exists: false, ..Default::default() });
        let (txt, _) = channel_status("xyz", std::slice::from_ref(&s), &settings(""), &HashMap::new(), 0.0);
        assert_eq!(txt, "canal não encontrado");
        let (txt, _) = channel_status("novo", &[s], &settings(""), &HashMap::new(), 0.0);
        assert_eq!(txt, "verificando…");
        let (txt, _) = channel_status("novo", &[], &settings(""), &HashMap::new(), 0.0);
        assert_eq!(txt, "conecte uma conta para verificar");
    }

    #[test]
    fn channel_status_manual_boost_and_title_seal() {
        let s = known("gaules", true, "live !rubinot 2x");
        let boosts = HashMap::from([("gaules".to_string(), 5_000.0)]);
        let (txt, seal) = channel_status("gaules", std::slice::from_ref(&s), &settings(""), &boosts, 0.0);
        assert!(txt.starts_with("⚡ BOOST ATÉ "), "{txt}");
        assert_eq!(seal, None);
        let (txt, seal) = channel_status("gaules", &[s], &settings(""), &HashMap::new(), 0.0);
        assert_eq!(seal, Some(2));
        assert_eq!(txt, "Tibia  ·  live !rubinot 2x");
    }

    #[test]
    fn channel_status_watching_and_offline() {
        let mut s = known("gaules", true, "oi");
        s.channel = Some("gaules".into());
        let (txt, _) = channel_status("gaules", &[s], &settings(""), &HashMap::new(), 0.0);
        assert_eq!(txt, "▶ ASSISTINDO  ·  Tibia  ·  oi");
        let s = known("gaules", false, "");
        assert_eq!(channel_status("gaules", &[s], &settings(""), &HashMap::new(), 0.0).0, "offline");
    }
}
