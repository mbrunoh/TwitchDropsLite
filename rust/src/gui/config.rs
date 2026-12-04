//! Aba Configurações: tudo salvo na hora no config.json.

use super::toast;
use crate::app::{App, Tone};
use crate::config::{data_dir, Settings};
use serde_json::{json, Value};
use std::sync::Arc;
use winsafe::{co, gui, prelude::*};

/// (chave, texto) das caixas de seleção.
const CHECKS: [(&str, &str); 6] = [
    ("autostart", "Iniciar junto com o Windows (abre direto na bandeja)"),
    ("auto_claim_points", "Resgatar baú de pontos do canal"),
    ("join_chat", "Entrar no chat do canal (só leitura, nunca envia mensagens)"),
    ("title_boost", "Priorizar lives com 2x/3x no título"),
    ("auto_claim_drops", "Resgatar drops oficiais da Twitch automaticamente"),
    ("stall_skip", "Pular canal sem progresso de drop (deixe desligado para o RubinOT)"),
];

/// (chave, texto, mínimo, máximo, unidade) dos campos numéricos — limites iguais ao gui.py.
const NUMS: [(&str, &str, i64, i64, &str); 4] = [
    ("boost_hours", "Duração do boost manual (⚡)", 1, 24, "h"),
    ("fallback_after_min", "Ativar modo reserva após (sem progresso de drop)", 3, 120, "min"),
    ("skip_after_min", "Pular canal após (sem progresso de drop)", 5, 600, "min"),
    ("skip_hours", "Tempo que o canal fica pulado", 1, 72, "h"),
];

fn check_value(st: &Settings, key: &str) -> bool {
    match key {
        "autostart" => st.autostart,
        "auto_claim_points" => st.auto_claim_points,
        "join_chat" => st.join_chat,
        "title_boost" => st.title_boost,
        "auto_claim_drops" => st.auto_claim_drops,
        _ => st.stall_skip,
    }
}

fn num_value(st: &Settings, key: &str) -> f64 {
    match key {
        "boost_hours" => st.boost_hours,
        "fallback_after_min" => st.fallback_after_min,
        "skip_after_min" => st.skip_after_min,
        _ => st.skip_hours,
    }
}

fn save(app: &App, key: &str, v: Value) {
    app.save_setting(key, v);
    toast(app, "✓  Salvo", Tone::Green);
}

#[derive(Clone)]
pub struct Ajustes {
    pub page: gui::TabPage,
    checks: Vec<gui::CheckBox>,
    nums: Vec<gui::Edit>,
    filter: gui::Edit,
    mode: gui::RadioGroup,
    open_dir: gui::Button,
}

fn label(page: &gui::TabPage, text: &str, x: i32, y: i32, w: i32) {
    let _ = gui::Label::new(page, gui::LabelOpts { text, position: gui::dpi(x, y), size: gui::dpi(w, 18), ..Default::default() });
}

impl Ajustes {
    pub fn new(parent: &gui::WindowMain, st: &Settings) -> Ajustes {
        let page = super::page(parent);
        let checks = CHECKS
            .iter()
            .enumerate()
            .map(|(i, (key, text))| {
                gui::CheckBox::new(&page, gui::CheckBoxOpts {
                    text,
                    position: gui::dpi(14, 12 + i as i32 * 26),
                    size: gui::dpi(520, 22),
                    check_state: if check_value(st, key) { co::BST::CHECKED } else { co::BST::UNCHECKED },
                    ..Default::default()
                })
            })
            .collect();
        let y0 = 180;
        label(&page, "Filtro de título (o RubinOT exige \"!rubinot\"; vazio = qualquer live):", 14, y0 + 4, 430);
        let filter = gui::Edit::new(&page, gui::EditOpts { text: &st.title_filter, position: gui::dpi(450, y0), width: gui::dpi_x(170), height: gui::dpi_y(24), ..Default::default() });
        let nums = NUMS
            .iter()
            .enumerate()
            .map(|(i, (key, text, _, _, unit))| {
                let y = y0 + 34 + i as i32 * 32;
                label(&page, text, 14, y + 4, 430);
                label(&page, unit, 530, y + 4, 40);
                gui::Edit::new(&page, gui::EditOpts {
                    text: &(num_value(st, key) as i64).to_string(),
                    position: gui::dpi(450, y),
                    width: gui::dpi_x(70),
                    height: gui::dpi_y(24),
                    control_style: co::ES::AUTOHSCROLL | co::ES::NUMBER,
                    ..Default::default()
                })
            })
            .collect();
        let ym = y0 + 34 + 4 * 32 + 6;
        label(&page, "Modo de visualização:", 14, ym + 2, 160);
        let reserva = st.watch_mode == "reserva";
        let mode = gui::RadioGroup::new(&page, &[
            gui::RadioButtonOpts { text: "Leve (sem vídeo, quase zero de rede)", position: gui::dpi(180, ym), size: gui::dpi(260, 22), selected: !reserva, ..Default::default() },
            gui::RadioButtonOpts { text: "Reserva 160p (~100 MB/h)", position: gui::dpi(450, ym), size: gui::dpi(220, 22), selected: reserva, ..Default::default() },
        ]);
        let open_dir = gui::Button::new(&page, gui::ButtonOpts { text: "Abrir pasta de dados", position: gui::dpi(14, 466), width: gui::dpi_x(160), height: gui::dpi_y(26), ..Default::default() });
        label(&page, &data_dir().to_string_lossy(), 184, 471, 720);
        Ajustes { page, checks, nums, filter, mode, open_dir }
    }

    pub fn events(&self, app: &Arc<App>) {
        for (cb, (key, _)) in self.checks.iter().zip(CHECKS) {
            let (c, a) = (cb.clone(), app.clone());
            cb.on().bn_clicked(move || {
                save(&a, key, json!(c.is_checked()));
                Ok(())
            });
        }
        for (ed, (key, _, lo, hi, _)) in self.nums.iter().zip(NUMS) {
            let (e, a) = (ed.clone(), app.clone());
            ed.on().en_kill_focus(move || {
                let cur = num_value(&a.cfg.settings(), key);
                match e.text().unwrap_or_default().trim().parse::<i64>() {
                    Ok(v) if (lo..=hi).contains(&v) => {
                        if v as f64 != cur {
                            save(&a, key, json!(v));
                        }
                    }
                    _ => {
                        toast(&a, &format!("Use um valor entre {lo} e {hi}"), Tone::Red);
                        let _ = e.set_text(&(cur as i64).to_string());
                    }
                }
                Ok(())
            });
        }
        let (e, a) = (self.filter.clone(), app.clone());
        self.filter.on().en_kill_focus(move || {
            let v = e.text().unwrap_or_default().trim().to_string();
            if v != a.cfg.settings().title_filter {
                save(&a, "title_filter", json!(v));
            }
            Ok(())
        });
        let (m, a) = (self.mode.clone(), app.clone());
        self.mode.on().bn_clicked(move || {
            let v = if m.selected_index() == Some(1) { "reserva" } else { "leve" };
            if v != a.cfg.settings().watch_mode {
                save(&a, "watch_mode", json!(v));
            }
            Ok(())
        });
        let me = self.clone();
        self.open_dir.on().bn_clicked(move || {
            let _ = me.page.hwnd().ShellExecute("open", &data_dir().to_string_lossy(), None, None, co::SW::SHOWNORMAL);
            Ok(())
        });
    }
}
