//! Aba Contas: contas conectadas, login e ativar/remover.

use super::model::short;
use super::{sync_list, toast};
use crate::app::{App, Tone};
use crate::miner::Snapshot;
use crate::twitch::LOGIN_URL;
use std::sync::Arc;
use winsafe::{co, gui, prelude::*};

const HELP: &str = "O login é feito pela própria Twitch; o app nunca vê sua senha. Sessão expirou? Entre de novo com a mesma conta.";
const PASTE_HELP: &str = "Ou pelo navegador: abra a página de login, entre, copie o endereço em que cair (https://www.twitch.tv/#access_token=...) e cole aqui:";

#[derive(Clone)]
pub struct Contas {
    pub page: gui::TabPage,
    list: gui::ListView,
    login: gui::Button,
    toggle: gui::Button,
    remove: gui::Button,
    browser: gui::Button,
    url: gui::Edit,
    confirm: gui::Button,
}

fn btn(page: &gui::TabPage, text: &str, x: i32, y: i32, w: i32) -> gui::Button {
    gui::Button::new(page, gui::ButtonOpts { text, position: gui::dpi(x, y), width: gui::dpi_x(w), height: gui::dpi_y(26), ..Default::default() })
}

impl Contas {
    pub fn new(parent: &gui::WindowMain) -> Contas {
        let page = super::page(parent);
        let login = btn(&page, "Entrar com a Twitch", 10, 9, 160);
        let _ = gui::Label::new(&page, gui::LabelOpts { text: HELP, position: gui::dpi(182, 14), size: gui::dpi(720, 18), ..Default::default() });
        let list = gui::ListView::new(&page, gui::ListViewOpts {
            position: gui::dpi(10, 44),
            size: gui::dpi(900, 330),
            control_style: co::LVS::REPORT | co::LVS::SINGLESEL | co::LVS::SHOWSELALWAYS | co::LVS::NOSORTHEADER,
            control_ex_style: co::LVS_EX::FULLROWSELECT | co::LVS_EX::DOUBLEBUFFER,
            columns: &[("Conta", gui::dpi_x(160)), ("Ativa", gui::dpi_x(60)), ("Estado", gui::dpi_x(660))],
            ..Default::default()
        });
        let toggle = btn(&page, "Ativar / Desativar", 10, 382, 150);
        let remove = btn(&page, "Remover", 166, 382, 90);
        let _ = gui::Label::new(&page, gui::LabelOpts { text: PASTE_HELP, position: gui::dpi(10, 424), size: gui::dpi(900, 18), ..Default::default() });
        let browser = btn(&page, "Abrir no navegador", 10, 448, 150);
        let url = gui::Edit::new(&page, gui::EditOpts { position: gui::dpi(166, 449), width: gui::dpi_x(640), height: gui::dpi_y(24), ..Default::default() });
        let confirm = btn(&page, "Confirmar", 812, 448, 98);
        Contas { page, list, login, toggle, remove, browser, url, confirm }
    }

    fn selected_uid(&self, app: &App) -> Option<String> {
        let i = self.list.items().iter_selected().next()?.index() as usize;
        app.cfg.accounts().get(i).map(|a| a.user_id.clone())
    }

    pub fn events(&self, app: &Arc<App>) {
        let a = app.clone();
        self.login.on().bn_clicked(move || {
            toast(&a, "Janela de login aberta. Entre com sua conta da Twitch…", Tone::Muted);
            a.login_embedded();
            Ok(())
        });
        let (me, a) = (self.clone(), app.clone());
        self.toggle.on().bn_clicked(move || {
            if let Some(uid) = me.selected_uid(&a) {
                a.toggle_account(&uid);
                me.refresh(&a, &a.snapshots());
            }
            Ok(())
        });
        let (me, a) = (self.clone(), app.clone());
        self.remove.on().bn_clicked(move || {
            if let Some(uid) = me.selected_uid(&a) {
                let ans = me.page.hwnd().MessageBox("Remover esta conta do aplicativo?", crate::config::APP_TITLE, co::MB::YESNO | co::MB::ICONQUESTION);
                if ans == Ok(co::DLGID::YES) {
                    a.remove_account(&uid);
                    toast(&a, "Conta removida", Tone::Muted);
                    me.refresh(&a, &a.snapshots());
                }
            }
            Ok(())
        });
        let me = self.clone();
        self.browser.on().bn_clicked(move || {
            let _ = me.page.hwnd().ShellExecute("open", LOGIN_URL, None, None, co::SW::SHOWNORMAL);
            Ok(())
        });
        let (me, a) = (self.clone(), app.clone());
        self.confirm.on().bn_clicked(move || {
            let text = me.url.text().unwrap_or_default();
            if text.trim().is_empty() {
                toast(&a, "Cole o endereço da página da Twitch", Tone::Red);
            } else {
                toast(&a, "Verificando…", Tone::Muted);
                let _ = me.url.set_text("");
                a.login_with_text(text);
            }
            Ok(())
        });
    }

    pub fn refresh(&self, app: &App, snaps: &[Snapshot]) {
        let rows: Vec<Vec<String>> = app
            .cfg
            .accounts()
            .iter()
            .map(|a| {
                let s = snaps.iter().find(|s| s.user_id == a.user_id);
                let state = match s {
                    _ if !a.enabled => "Desativada".to_string(),
                    None => "Parada".to_string(),
                    Some(s) => short(&s.text, 120),
                };
                vec![a.login.clone(), if a.enabled { "sim" } else { "não" }.to_string(), state]
            })
            .collect();
        sync_list(&self.list, &rows);
    }
}
