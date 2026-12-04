//! Janela principal (WinSafe, controles nativos) e ícone da bandeja.
//! A janela é escondida ao fechar (o WinSafe exige criar as janelas antes do loop).

mod canais;
mod config;
mod contas;
mod log;
pub mod model;
mod painel;
mod tray;

use crate::app::{App, Tone, UiMsg};
use crate::config::{APP_TITLE, APP_VERSION};
use model::{sidebar, tray_title};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::Ordering;
use std::sync::mpsc::Receiver;
use std::sync::Arc;
use std::time::{Duration, Instant};
use winsafe::{self as w, co, gui, msg, prelude::*};

const TIMER_ID: usize = 1;
const TICK_MS: u32 = 250;

/// SetWindowText só quando o texto mudou (evita piscar).
pub(crate) fn set_text(hwnd: &w::HWND, text: &str) {
    if hwnd.GetWindowText().map(|t| t != text).unwrap_or(true) {
        let _ = hwnd.SetWindowText(text);
    }
}

/// Atualiza as linhas de um ListView mexendo só no que mudou.
pub(crate) fn sync_list<T: Default + 'static>(lv: &gui::ListView<T>, rows: &[Vec<String>]) {
    let items = lv.items();
    if items.count() as usize != rows.len() {
        lv.set_redraw(false);
        let _ = items.delete_all();
        for r in rows {
            let _ = items.add(r, None, T::default());
        }
        lv.set_redraw(true);
        return;
    }
    for (item, row) in items.iter().zip(rows) {
        for (c, t) in row.iter().enumerate() {
            if item.text(c as u32) != *t {
                let _ = item.set_text(c as u32, t);
            }
        }
    }
}

/// Página de aba com o fundo cinza dos diálogos (igual ao dos labels e checkboxes).
pub(crate) fn page(parent: &gui::WindowMain) -> gui::TabPage {
    gui::TabPage::new(parent, gui::TabPageOpts { class_bg_brush: gui::Brush::Color(co::COLOR::BTNFACE), ..Default::default() })
}

/// Mensagem curta na barra de status (via canal da UI, de qualquer aba).
pub(crate) fn toast(app: &App, text: &str, tone: Tone) {
    app.send(UiMsg::Toast(text.to_string(), tone));
}

struct State {
    rx: Receiver<UiMsg>,
    ticks: u32,
    tray: (String, bool),
    quitting: bool,
    toast_until: Option<Instant>,
    icons: Vec<w::guard::DestroyIconGuard>,
}

#[derive(Clone)]
struct Ui {
    wnd: gui::WindowMain,
    tab: gui::Tab,
    painel: painel::Painel,
    canais: canais::Canais,
    contas: contas::Contas,
    ajustes: config::Ajustes,
    log: log::Log,
    status: gui::Label,
    pause: gui::Button,
    app: Arc<App>,
    st: Rc<RefCell<State>>,
}

impl Ui {
    fn new(app: Arc<App>, rx: Receiver<UiMsg>) -> Ui {
        let wnd = gui::WindowMain::new(gui::WindowMainOpts {
            title: &format!("{APP_TITLE} {APP_VERSION}"),
            size: gui::dpi(940, 600),
            class_icon: gui::Icon::Idi(co::IDI::APPLICATION), // ponytail: Icon::Id(1) quando a Task 10 embutir os .ico
            ..Default::default()
        });
        let painel = painel::Painel::new(&wnd);
        let canais = canais::Canais::new(&wnd);
        let contas = contas::Contas::new(&wnd);
        let ajustes = config::Ajustes::new(&wnd, &app.cfg.settings());
        let log = log::Log::new(&wnd);
        let tab = gui::Tab::new(&wnd, gui::TabOpts {
            position: gui::dpi(8, 8),
            size: gui::dpi(924, 540),
            pages: &[
                ("Painel", painel.page.clone()),
                ("Canais", canais.page.clone()),
                ("Contas", contas.page.clone()),
                ("Configurações", ajustes.page.clone()),
                ("Log", log.page.clone()),
            ],
            ..Default::default()
        });
        let status = gui::Label::new(&wnd, gui::LabelOpts { text: "Iniciando…", position: gui::dpi(14, 562), size: gui::dpi(782, 20), ..Default::default() });
        let pause = gui::Button::new(&wnd, gui::ButtonOpts { text: "❚❚  Pausar", position: gui::dpi(812, 556), width: gui::dpi_x(118), height: gui::dpi_y(28), ..Default::default() });
        let st = Rc::new(RefCell::new(State { rx, ticks: 0, tray: (String::new(), false), quitting: false, toast_until: None, icons: Vec::new() }));
        Ui { wnd, tab, painel, canais, contas, ajustes, log, status, pause, app, st }
    }

    fn hwnd(&self) -> &w::HWND {
        self.wnd.hwnd()
    }

    fn icon(&self, active: bool) -> Option<w::HICON> {
        let st = self.st.borrow();
        let i = if active { 0 } else { 1 };
        // SAFETY: os ícones vivem em State até o fim do programa.
        st.icons.get(i).or(st.icons.first()).map(|g| unsafe { g.raw_copy() })
    }

    fn show(&self, tab: Option<usize>) {
        self.hwnd().ShowWindow(co::SW::SHOW);
        self.hwnd().ShowWindow(co::SW::RESTORE);
        self.hwnd().SetForegroundWindow();
        if let Some(i) = tab {
            self.select_tab(i);
        }
        self.refresh();
    }

    fn select_tab(&self, i: usize) {
        // TCM_SETCURFOCUS gera TCN_SELCHANGE, que faz o Tab trocar a página
        unsafe { self.tab.hwnd().SendMessage(msg::TcmSetCurFocus { index: i as u32 }) };
    }

    fn quit(&self) {
        self.st.borrow_mut().quitting = true;
        self.app.quit();
        if let Some(icon) = self.icon(true) {
            tray::remove(self.hwnd(), &icon);
        }
        let _ = self.hwnd().DestroyWindow();
    }

    fn toast(&self, text: &str, _tone: Tone) {
        set_text(self.status.hwnd(), text);
        self.st.borrow_mut().toast_until = Some(Instant::now() + Duration::from_millis(2200));
    }

    fn visible(&self) -> bool {
        self.hwnd().IsWindowVisible() && !self.hwnd().IsIconic()
    }

    fn refresh(&self) {
        let snaps = self.app.snapshots();
        let paused = self.app.paused.load(Ordering::Relaxed);
        // bandeja: só quando muda
        let title = tray_title(&snaps, paused);
        let active = !paused && snaps.iter().any(|s| s.channel.is_some());
        let changed = self.st.borrow().tray != (title.clone(), active);
        if changed {
            if let Some(icon) = self.icon(active) {
                tray::update(self.hwnd(), &icon, &title);
            }
            self.st.borrow_mut().tray = (title, active);
        }
        if !self.visible() {
            return;
        }
        let (_, state, sub) = sidebar(&snaps, paused);
        let toast_active = self.st.borrow().toast_until.is_some_and(|t| Instant::now() < t);
        if !toast_active {
            set_text(self.status.hwnd(), &format!("{state} — {sub}"));
        }
        set_text(self.pause.hwnd(), if paused { "▶  Retomar" } else { "❚❚  Pausar" });
        // só a aba visível é atualizada
        if self.painel.page.hwnd().IsWindowVisible() {
            self.painel.refresh(&self.app, &snaps);
        } else if self.canais.page.hwnd().IsWindowVisible() {
            self.canais.refresh(&self.app, &snaps);
        } else if self.contas.page.hwnd().IsWindowVisible() {
            self.contas.refresh(&self.app, &snaps);
        } else if self.log.page.hwnd().IsWindowVisible() {
            self.log.refresh();
        }
    }

    fn tick(&self) {
        loop {
            let m = self.st.borrow().rx.try_recv();
            match m {
                Ok(UiMsg::Show) => self.show(None),
                Ok(UiMsg::Quit) => return self.quit(),
                Ok(UiMsg::Toast(t, tone)) => self.toast(&t, tone),
                Ok(UiMsg::LoginResult(true, text)) => {
                    self.show(Some(0));
                    self.toast(&text, Tone::Green);
                }
                Ok(UiMsg::LoginResult(false, text)) => self.toast(&text, Tone::Red),
                Err(_) => break,
            }
        }
        let n = {
            let mut st = self.st.borrow_mut();
            st.ticks = st.ticks.wrapping_add(1);
            st.ticks
        };
        if n.is_multiple_of(4) {
            self.refresh();
        }
    }

    fn events(&self) {
        let me = self.clone();
        self.wnd.on().wm_create(move |_: msg::WmCreate| {
            {
                let mut st = me.st.borrow_mut();
                let hinst = w::HINSTANCE::GetModuleHandle(None).unwrap_or(w::HINSTANCE::NULL);
                for id in [1u16, 2] {
                    if let Ok(i) = hinst.LoadIcon(w::IdIdiStr::Id(id)) {
                        st.icons.push(i);
                    }
                }
                if st.icons.is_empty() {
                    if let Ok(i) = w::HINSTANCE::NULL.LoadIcon(w::IdIdiStr::Idi(co::IDI::APPLICATION)) {
                        st.icons.push(i);
                    }
                }
            }
            if let Some(icon) = me.icon(false) {
                tray::add(me.hwnd(), &icon, APP_TITLE);
            }
            me.painel.apply_tip(me.app.cfg.settings().hide_tip);
            me.hwnd().SetTimer(TIMER_ID, TICK_MS, None)?;
            Ok(0)
        });
        let me = self.clone();
        self.wnd.on().wm_timer(TIMER_ID, move || {
            me.tick();
            Ok(())
        });
        let me = self.clone();
        self.wnd.on().wm_close(move || {
            if me.st.borrow().quitting {
                let _ = me.hwnd().DestroyWindow();
            } else {
                me.hwnd().ShowWindow(co::SW::HIDE); // fecha para a bandeja
            }
            Ok(())
        });
        let me = self.clone();
        self.wnd.on().wm(unsafe { co::WM::from_raw(tray::WM_TRAY) }, move |p: msg::Wm| {
            match tray::action(p.lparam) {
                tray::TrayAction::Open => me.show(None),
                tray::TrayAction::Menu => match tray::popup(me.hwnd(), me.app.paused.load(Ordering::Relaxed)) {
                    Some(tray::CMD_OPEN) => me.show(None),
                    Some(tray::CMD_PAUSE) => {
                        me.app.toggle_pause();
                        me.refresh();
                    }
                    Some(tray::CMD_QUIT) => me.quit(),
                    _ => {}
                },
                tray::TrayAction::None => {}
            }
            Ok(0)
        });
        let me = self.clone();
        self.pause.on().bn_clicked(move || {
            me.app.toggle_pause();
            me.refresh();
            Ok(())
        });
        self.painel.events(&self.app);
        self.canais.events(&self.app);
        self.contas.events(&self.app);
        self.ajustes.events(&self.app);
        self.log.events();
    }
}

/// Roda a interface até o usuário escolher Sair.
pub fn run(app: Arc<App>, rx: Receiver<UiMsg>, start_hidden: bool) {
    let no_accounts = app.cfg.accounts().is_empty();
    let ui = Ui::new(app, rx);
    ui.events();
    if no_accounts {
        let me = ui.clone();
        ui.wnd.on().wm_show_window(move |_| {
            me.select_tab(2);
            Ok(())
        });
    }
    let show = if start_hidden && !no_accounts { co::SW::HIDE } else { co::SW::SHOW };
    if let Err(e) = ui.wnd.run_main(Some(show)) {
        ::log::error!(target: "app", "Erro na interface: {e}");
    }
}
