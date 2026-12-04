//! Aba Painel: lembrete, 4 totais e uma linha por conta.

use super::model::{painel_row, painel_stats, PAINEL_COLS};
use super::{set_text, sync_list};
use crate::app::App;
use crate::miner::Snapshot;
use std::sync::Arc;
use winsafe::{self as w, co, gui, prelude::*};

const TIP: &str = "Para as Live Coins contarem:  personagem online no jogo  ·  Twitch vinculada à conta do RubinOT  ·  \"!rubinot\" no título da live";
const STAT_TITLES: [&str; 4] = ["ASSISTINDO", "TEMPO ASSISTIDO", "LIVE COINS (EST.)", "BAÚS DE PONTOS"];

#[derive(Clone)]
pub struct Painel {
    pub page: gui::TabPage,
    tip: gui::Label,
    tip_close: gui::Button,
    stats: [gui::Label; 4],
    list: gui::ListView,
    skip: gui::Button,
}

impl Painel {
    pub fn new(parent: &gui::WindowMain) -> Painel {
        let page = gui::TabPage::new(parent, gui::TabPageOpts::default());
        let tip = gui::Label::new(&page, gui::LabelOpts { text: TIP, position: gui::dpi(10, 12), size: gui::dpi(840, 18), ..Default::default() });
        let tip_close = gui::Button::new(&page, gui::ButtonOpts { text: "✕", position: gui::dpi(880, 8), width: gui::dpi_x(28), height: gui::dpi_y(24), ..Default::default() });
        let stat = |i: i32| {
            gui::Label::new(&page, gui::LabelOpts {
                text: "",
                position: gui::dpi(10 + i * 225, 42),
                size: gui::dpi(215, 52),
                control_style: co::SS::LEFT,
                window_ex_style: co::WS_EX::CLIENTEDGE,
                ..Default::default()
            })
        };
        let stats = [stat(0), stat(1), stat(2), stat(3)];
        let list = gui::ListView::new(&page, gui::ListViewOpts {
            position: gui::dpi(10, 104),
            size: gui::dpi(900, 360),
            control_style: co::LVS::REPORT | co::LVS::SINGLESEL | co::LVS::SHOWSELALWAYS | co::LVS::NOSORTHEADER,
            control_ex_style: co::LVS_EX::FULLROWSELECT | co::LVS_EX::DOUBLEBUFFER,
            columns: &PAINEL_COLS.iter().map(|(n, wd)| (*n, gui::dpi_x(*wd))).collect::<Vec<_>>(),
            ..Default::default()
        });
        let skip = gui::Button::new(&page, gui::ButtonOpts { text: "Pular canal", position: gui::dpi(10, 472), width: gui::dpi_x(110), height: gui::dpi_y(26), ..Default::default() });
        Painel { page, tip, tip_close, stats, list, skip }
    }

    pub fn events(&self, app: &Arc<App>) {
        let me = self.clone();
        let a = app.clone();
        self.tip_close.on().bn_clicked(move || {
            me.tip.hwnd().ShowWindow(co::SW::HIDE);
            me.tip_close.hwnd().ShowWindow(co::SW::HIDE);
            a.save_setting("hide_tip", serde_json::json!(true));
            Ok(())
        });
        let me = self.clone();
        let a = app.clone();
        self.skip.on().bn_clicked(move || {
            let snaps = a.snapshots();
            let idx = me.list.items().iter_selected().next().map(|i| i.index() as usize).unwrap_or(0);
            if let Some(s) = snaps.get(idx) {
                a.skip_current(&s.user_id);
                a.send(crate::app::UiMsg::Toast("Canal pulado".into(), crate::app::Tone::Green));
            }
            Ok(())
        });
    }

    pub fn apply_tip(&self, hide: bool) {
        let sw = if hide { co::SW::HIDE } else { co::SW::SHOW };
        self.tip.hwnd().ShowWindow(sw);
        self.tip_close.hwnd().ShowWindow(sw);
    }

    pub fn refresh(&self, app: &App, snaps: &[Snapshot]) {
        let paused = app.paused.load(std::sync::atomic::Ordering::Relaxed);
        for (i, (v, sub)) in painel_stats(snaps, paused).iter().enumerate() {
            set_text(self.stats[i].hwnd(), &format!(" {}\n {v}\n {sub}", STAT_TITLES[i]));
        }
        let boosts = app.cfg.boosts();
        let use_title = app.cfg.settings().title_boost;
        let rows: Vec<Vec<String>> = snaps.iter().map(|s| painel_row(s, &boosts, use_title)).collect();
        sync_list(&self.list, &rows);
    }
}

#[allow(dead_code)]
fn _assert_send(_: &w::HWND) {}
