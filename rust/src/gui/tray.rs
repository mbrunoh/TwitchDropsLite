//! Ícone da bandeja (Shell_NotifyIcon) e o menu de contexto.

use winsafe::{self as w, co};

pub const WM_TRAY: u32 = 0x8001; // WM_APP + 1
pub const CMD_OPEN: u16 = 1;
pub const CMD_PAUSE: u16 = 2;
pub const CMD_QUIT: u16 = 3;

const WM_LBUTTONDBLCLK: isize = 0x0203;
const WM_LBUTTONUP: isize = 0x0202;
const WM_RBUTTONUP: isize = 0x0205;
const WM_CONTEXTMENU: isize = 0x007B;

fn data(hwnd: &w::HWND, icon: &w::HICON, tip: &str) -> w::NOTIFYICONDATA {
    let mut nid = w::NOTIFYICONDATA::default();
    // SAFETY: cópias de handles válidos durante a chamada.
    nid.hWnd = unsafe { hwnd.raw_copy() };
    nid.uID = 1;
    nid.uFlags = co::NIF::MESSAGE | co::NIF::ICON | co::NIF::TIP;
    nid.uCallbackMessage = unsafe { co::WM::from_raw(WM_TRAY) };
    nid.hIcon = unsafe { icon.raw_copy() };
    nid.set_szTip(tip);
    nid
}

pub fn add(hwnd: &w::HWND, icon: &w::HICON, tip: &str) {
    let _ = w::Shell_NotifyIcon(co::NIM::ADD, &data(hwnd, icon, tip));
}

pub fn update(hwnd: &w::HWND, icon: &w::HICON, tip: &str) {
    if w::Shell_NotifyIcon(co::NIM::MODIFY, &data(hwnd, icon, tip)).is_err() {
        add(hwnd, icon, tip); // o Explorer reiniciou: recria
    }
}

pub fn remove(hwnd: &w::HWND, icon: &w::HICON) {
    let _ = w::Shell_NotifyIcon(co::NIM::DELETE, &data(hwnd, icon, ""));
}

pub enum TrayAction {
    Open,
    Menu,
    None,
}

pub fn action(lparam: isize) -> TrayAction {
    match lparam & 0xFFFF {
        WM_LBUTTONDBLCLK | WM_LBUTTONUP => TrayAction::Open,
        WM_RBUTTONUP | WM_CONTEXTMENU => TrayAction::Menu,
        _ => TrayAction::None,
    }
}

/// Mostra o menu (Abrir / Pausado / Sair) na posição do mouse e retorna o comando escolhido.
pub fn popup(hwnd: &w::HWND, paused: bool) -> Option<u16> {
    let mut menu = w::HMENU::CreatePopupMenu().ok()?;
    let item = |flags: co::MF, id: u16, text: &str| menu.AppendMenu(flags, w::IdMenu::Id(id), w::BmpPtrStr::from_str(text));
    item(co::MF::STRING, CMD_OPEN, "Abrir").ok()?;
    item(co::MF::STRING | if paused { co::MF::CHECKED } else { co::MF::UNCHECKED }, CMD_PAUSE, "Pausado").ok()?;
    menu.AppendMenu(co::MF::SEPARATOR, w::IdMenu::None, w::BmpPtrStr::None).ok()?;
    item(co::MF::STRING, CMD_QUIT, "Sair").ok()?;
    let pos = w::GetCursorPos().ok()?;
    hwnd.SetForegroundWindow();
    let chosen = menu.TrackPopupMenu(co::TPM::RETURNCMD | co::TPM::RIGHTBUTTON, pos, hwnd).ok().flatten();
    let _ = menu.DestroyMenu();
    chosen.map(|c| c as u16)
}
