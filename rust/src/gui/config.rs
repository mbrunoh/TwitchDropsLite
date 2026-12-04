//! Aba Configurações: tudo salvo na hora no config.json.

use super::toast;
use crate::app::{App, Tone};
use crate::config::{data_dir, Settings};
use serde_json::{json, Value};
use std::sync::Arc;
use winsafe::{co, gui, prelude::*};

/// (chave, texto) das caixas de seleção.
const CHECKS: [(&str, &str); 4] = [
    ("autostart", "Iniciar junto com o Windows (abre direto na bandeja)"),
    ("auto_claim_points", "Resgatar baú de pontos do canal"),
    ("join_chat", "Entrar no chat do canal (só leitura, nunca envia mensagens)"),
    ("title_boost", "Priorizar lives com as palavras de 3x/2x abaixo no título"),
];

/// (chave, texto, mínimo, máximo, unidade) dos campos numéricos — limites iguais ao gui.py.
const NUMS: [(&str, &str, i64, i64, &str); 2] = [
    ("boost_hours", "Duração do boost manual (⚡)", 1, 24, "h"),
    ("skip_hours", "Tempo que o canal fica pulado", 1, 72, "h"),
];

/// (chave, texto) dos campos de texto, salvos ao sair do campo.
const TEXTS: [(&str, &str); 3] = [
    ("title_filter", "Filtro de título (o RubinOT exige \"!rubinot\"; vazio = qualquer live):"),
    ("boost_words_3x", "Palavras de 3x no título (separe por vírgula):"),
    ("boost_words_2x", "Palavras de 2x no título (separe por vírgula):"),
];

fn text_value(st: &Settings, key: &str) -> String {
    match key {
        "title_filter" => st.title_filter.clone(),
        "boost_words_3x" => st.boost_words_3x.clone(),
        _ => st.boost_words_2x.clone(),
    }
}

fn check_value(st: &Settings, key: &str) -> bool {
    match key {
        "autostart" => st.autostart,
        "auto_claim_points" => st.auto_claim_points,
        "join_chat" => st.join_chat,
        _ => st.title_boost,
    }
}

fn num_value(st: &Settings, key: &str) -> f64 {
    match key {
        "boost_hours" => st.boost_hours,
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
    texts: Vec<gui::Edit>,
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
        let y0 = 12 + CHECKS.len() as i32 * 26 + 12;
        let texts = TEXTS
            .iter()
            .enumerate()
            .map(|(i, (key, text))| {
                let y = y0 + i as i32 * 32;
                label(&page, text, 14, y + 4, 430);
                gui::Edit::new(&page, gui::EditOpts { text: &text_value(st, key), position: gui::dpi(450, y), width: gui::dpi_x(450), height: gui::dpi_y(24), ..Default::default() })
            })
            .collect();
        let yn = y0 + TEXTS.len() as i32 * 32 + 2;
        let nums = NUMS
            .iter()
            .enumerate()
            .map(|(i, (key, text, _, _, unit))| {
                let y = yn + i as i32 * 32;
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
        let ym = yn + NUMS.len() as i32 * 32 + 6;
        label(&page, "Modo de visualização:", 14, ym + 2, 160);
        let reserva = st.watch_mode == "reserva";
        let mode = gui::RadioGroup::new(&page, &[
            gui::RadioButtonOpts { text: "Leve (sem vídeo, quase zero de rede)", position: gui::dpi(180, ym), size: gui::dpi(260, 22), selected: !reserva, ..Default::default() },
            gui::RadioButtonOpts { text: "Reserva 160p (~100 MB/h)", position: gui::dpi(450, ym), size: gui::dpi(220, 22), selected: reserva, ..Default::default() },
        ]);
        let open_dir = gui::Button::new(&page, gui::ButtonOpts { text: "Abrir pasta de dados", position: gui::dpi(14, 466), width: gui::dpi_x(160), height: gui::dpi_y(26), ..Default::default() });
        label(&page, &data_dir().to_string_lossy(), 184, 471, 720);
        Ajustes { page, checks, nums, texts, mode, open_dir }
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
        for (ed, (key, _)) in self.texts.iter().zip(TEXTS) {
            let (e, a) = (ed.clone(), app.clone());
            ed.on().en_kill_focus(move || {
                let v = e.text().unwrap_or_default().trim().to_string();
                if v != text_value(&a.cfg.settings(), key) {
                    save(&a, key, json!(v));
                }
                Ok(())
            });
        }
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
