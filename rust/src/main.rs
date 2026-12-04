#![windows_subsystem = "windows"]
#![allow(dead_code, unused_imports)] // ponytail: removido quando a GUI (Task 8+) usar tudo

mod app;
mod autostart;
mod chat;
mod config;
mod gui;
mod login;
mod logbuf;
mod miner;
mod twitch;

use app::{App, UiMsg};
use std::sync::{mpsc, Arc};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("--login") && args.len() >= 2 {
        login::run(std::path::Path::new(&args[1]));
        return;
    }
    let (tx, rx) = mpsc::channel();
    let show_tx = std::sync::Mutex::new(tx.clone());
    // modo de teste (TDL_DATA_DIR) usa outra porta para rodar ao lado do app instalado
    let port = if config::is_isolated() { app::INSTANCE_PORT + 1 } else { app::INSTANCE_PORT };
    let Some(_srv) = app::single_instance(port, move || {
        if let Ok(t) = show_tx.lock() {
            let _ = t.send(UiMsg::Show);
        }
    }) else {
        return; // já estava aberto: a outra instância mostra a janela
    };
    let dir = config::data_dir();
    logbuf::init(dir.join("app.log"));
    let cfg = Arc::new(config::Config::open(dir.join("config.json")));
    let app = App::new(cfg, Arc::new(miner::LiveBackend), tx);
    app.start();
    let start_hidden = args.iter().any(|a| a == "--minimized");
    gui::run(app, rx, start_hidden); // Sair chama app.quit()
    std::process::exit(0);
}
