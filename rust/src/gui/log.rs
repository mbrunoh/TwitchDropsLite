//! Aba Log: as últimas linhas do log (só atualiza enquanto está visível).

use crate::logbuf;
use std::cell::Cell;
use std::rc::Rc;
use winsafe::{co, gui, msg, prelude::*};

#[derive(Clone)]
pub struct Log {
    pub page: gui::TabPage,
    text: gui::Edit,
    clear: gui::Button,
    seq: Rc<Cell<u64>>,
}

impl Log {
    pub fn new(parent: &gui::WindowMain) -> Log {
        let page = super::page(parent);
        let text = gui::Edit::new(&page, gui::EditOpts {
            position: gui::dpi(10, 10),
            width: gui::dpi_x(900),
            height: gui::dpi_y(452),
            control_style: co::ES::MULTILINE | co::ES::READONLY | co::ES::AUTOVSCROLL,
            window_style: co::WS::CHILD | co::WS::VISIBLE | co::WS::TABSTOP | co::WS::VSCROLL,
            ..Default::default()
        });
        let clear = gui::Button::new(&page, gui::ButtonOpts { text: "Limpar", position: gui::dpi(10, 472), width: gui::dpi_x(90), height: gui::dpi_y(26), ..Default::default() });
        Log { page, text, clear, seq: Rc::new(Cell::new(0)) }
    }

    pub fn events(&self) {
        let me = self.clone();
        self.clear.on().bn_clicked(move || {
            logbuf::clear_recent();
            let _ = me.text.set_text("");
            Ok(())
        });
    }

    pub fn refresh(&self) {
        let (seq, new) = logbuf::recent_since(self.seq.get());
        self.seq.set(seq);
        if new.is_empty() {
            return;
        }
        // ponytail: reescreve as ≤500 linhas do anel a cada linha nova; anexar só se pesar
        let all = logbuf::recent_since(0).1.join("\r\n");
        let _ = self.text.set_text(&all);
        let end = all.encode_utf16().count() as i32;
        self.text.set_selection(end, end);
        unsafe { self.text.hwnd().SendMessage(msg::EmScrollCaret {}) };
    }
}
