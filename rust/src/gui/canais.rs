//! Aba Canais: lista em ordem de prioridade, status de cada canal e ações.

use super::model::channel_status;
use crate::app::real_now;
use super::{set_text, sync_list, toast};
use crate::app::{App, Tone};
use crate::config::normalize_channel;
use crate::miner::Snapshot;
use std::sync::Arc;
use winsafe::{co, gui, prelude::*};

#[derive(Clone)]
pub struct Canais {
    pub page: gui::TabPage,
    name: gui::Edit,
    add: gui::Button,
    import: gui::Button,
    hint: gui::Label,
    list: gui::ListView,
    up: gui::Button,
    down: gui::Button,
    boost: gui::Button,
    remove: gui::Button,
    clear: gui::Button,
}

fn btn(page: &gui::TabPage, text: &str, x: i32, y: i32, w: i32) -> gui::Button {
    gui::Button::new(page, gui::ButtonOpts { text, position: gui::dpi(x, y), width: gui::dpi_x(w), height: gui::dpi_y(26), ..Default::default() })
}

impl Canais {
    pub fn new(parent: &gui::WindowMain) -> Canais {
        let page = super::page(parent);
        let name = gui::Edit::new(&page, gui::EditOpts { position: gui::dpi(10, 10), width: gui::dpi_x(220), height: gui::dpi_y(24), ..Default::default() });
        let add = btn(&page, "Adicionar", 238, 9, 100);
        let import = btn(&page, "Importar time RubinOT", 346, 9, 170);
        let hint = gui::Label::new(&page, gui::LabelOpts { text: "", position: gui::dpi(10, 44), size: gui::dpi(890, 18), ..Default::default() });
        let list = gui::ListView::new(&page, gui::ListViewOpts {
            position: gui::dpi(10, 66),
            size: gui::dpi(900, 396),
            control_style: co::LVS::REPORT | co::LVS::SINGLESEL | co::LVS::SHOWSELALWAYS | co::LVS::NOSORTHEADER,
            control_ex_style: co::LVS_EX::FULLROWSELECT | co::LVS_EX::DOUBLEBUFFER,
            columns: &[("#", gui::dpi_x(36)), ("Canal", gui::dpi_x(150)), ("Status", gui::dpi_x(690))],
            ..Default::default()
        });
        let up = btn(&page, "↑", 10, 472, 40);
        let down = btn(&page, "↓", 56, 472, 40);
        let boost = btn(&page, "⚡ Boost", 102, 472, 90);
        let remove = btn(&page, "Remover", 198, 472, 90);
        let clear = btn(&page, "Limpar pulos", 810, 472, 100);
        Canais { page, name, add, import, hint, list, up, down, boost, remove, clear }
    }

    fn selected(&self) -> Option<usize> {
        self.list.items().iter_selected().next().map(|i| i.index() as usize)
    }

    fn select(&self, i: usize) {
        if (i as u32) < self.list.items().count() {
            let _ = self.list.items().get(i as u32).select(true);
        }
    }

    pub fn events(&self, app: &Arc<App>) {
        let (me, a) = (self.clone(), app.clone());
        self.add.on().bn_clicked(move || {
            let name = normalize_channel(&me.name.text().unwrap_or_default());
            let mut chans = a.cfg.channels();
            if name.is_empty() {
                toast(&a, "Digite o nome ou o link do canal", Tone::Red);
            } else if chans.contains(&name) {
                toast(&a, &format!("{name} já está na lista"), Tone::Red);
            } else {
                chans.push(name.clone());
                a.set_channels(&chans);
                let _ = me.name.set_text("");
                toast(&a, &format!("{name} adicionado"), Tone::Green);
                me.refresh(&a, &a.snapshots());
            }
            Ok(())
        });
        let a = app.clone();
        self.import.on().bn_clicked(move || {
            toast(&a, "Buscando o time RubinOT na Twitch…", Tone::Muted);
            a.import_team();
            Ok(())
        });
        for (b, delta) in [(&self.up, -1i64), (&self.down, 1)] {
            let (me, a) = (self.clone(), app.clone());
            b.on().bn_clicked(move || {
                let mut order = a.cfg.channels();
                if let Some(i) = me.selected().filter(|&i| i < order.len()) {
                    let j = (i as i64 + delta).clamp(0, order.len() as i64 - 1) as usize;
                    if i != j {
                        order.swap(i, j);
                        a.set_channels(&order);
                        me.refresh(&a, &a.snapshots());
                        me.select(j);
                    }
                }
                Ok(())
            });
        }
        let (me, a) = (self.clone(), app.clone());
        self.boost.on().bn_clicked(move || {
            if let Some(ch) = me.selected().and_then(|i| a.cfg.channels().get(i).cloned()) {
                let on = !a.cfg.boosts().contains_key(&ch);
                a.set_boost(&ch, on);
                let h = a.cfg.settings().boost_hours;
                if on {
                    toast(&a, &format!("⚡ {ch} priorizado por {h}h"), Tone::Green);
                } else {
                    toast(&a, &format!("Boost removido de {ch}"), Tone::Muted);
                }
                me.refresh(&a, &a.snapshots());
            }
            Ok(())
        });
        let (me, a) = (self.clone(), app.clone());
        self.remove.on().bn_clicked(move || {
            if let Some(i) = me.selected() {
                let mut chans = a.cfg.channels();
                if i < chans.len() {
                    let ch = chans.remove(i);
                    a.set_channels(&chans);
                    toast(&a, &format!("{ch} removido"), Tone::Muted);
                    me.refresh(&a, &a.snapshots());
                }
            }
            Ok(())
        });
        let a = app.clone();
        self.clear.on().bn_clicked(move || {
            a.clear_skips();
            toast(&a, "Pulos limpos", Tone::Green);
            Ok(())
        });
    }

    pub fn refresh(&self, app: &App, snaps: &[Snapshot]) {
        let st = app.cfg.settings();
        let flt = st.title_filter.trim();
        let hint = if flt.is_empty() {
            "Sem filtro de título  ·  ⚡ = prioridade máxima  ·  ↑ ↓ mudam a ordem".to_string()
        } else {
            format!("Filtro de título: só conta live com  \"{flt}\"  no título  ·  ⚡ = prioridade máxima  ·  ↑ ↓ mudam a ordem")
        };
        set_text(self.hint.hwnd(), &hint);
        let boosts = app.cfg.boosts();
        let now = real_now();
        let rows: Vec<Vec<String>> = app
            .cfg
            .channels()
            .iter()
            .enumerate()
            .map(|(i, ch)| {
                let (txt, seal) = channel_status(ch, snaps, &st, &boosts, now);
                let txt = match seal {
                    Some(n) => format!("POSSÍVEL {n}X (TÍTULO)  ·  {txt}"),
                    None => txt,
                };
                vec![(i + 1).to_string(), ch.clone(), txt]
            })
            .collect();
        sync_list(&self.list, &rows);
    }
}
