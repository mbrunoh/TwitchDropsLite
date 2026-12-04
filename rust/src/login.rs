//! Janela de login (processo separado `--login <arquivo>`).
//!
//! Abre a página de login da Twitch no Edge em modo app (o mesmo motor do WebView2, já
//! instalado no Windows), InPrivate e com perfil temporário. A cada 400 ms lê a URL das abas
//! pela porta local do DevTools; quando a Twitch volta com `#access_token=`, grava o token
//! em `out`, fecha o Edge e apaga o perfil.

use crate::twitch::{extract_token, LOGIN_URL};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

/// Procura, na lista de abas do DevTools (`/json/list`), uma página que já voltou com o token.
fn token_in_targets(list: &Value) -> Option<String> {
    list.as_array()?.iter().filter(|t| t["type"] == "page").filter_map(|t| t["url"].as_str()).filter(|u| u.contains("access_token=")).find_map(extract_token)
}

fn edge_path() -> Option<PathBuf> {
    ["ProgramFiles(x86)", "ProgramFiles"]
        .iter()
        .filter_map(std::env::var_os)
        .map(|d| Path::new(&d).join(r"Microsoft\Edge\Application\msedge.exe"))
        .find(|p| p.exists())
}

/// Lê as abas abertas pela porta que o Edge anotou em `DevToolsActivePort`.
fn poll_token(profile: &Path) -> Option<String> {
    let port = std::fs::read_to_string(profile.join("DevToolsActivePort")).ok()?;
    let url = format!("http://127.0.0.1:{}/json/list", port.lines().next()?.trim());
    let list: Value = ureq::get(&url).call().ok()?.into_body().read_json().ok()?;
    token_in_targets(&list)
}

pub fn run(out: &Path) {
    let Some(edge) = edge_path() else {
        log::warn!(target: "login", "Microsoft Edge não encontrado; use a opção de colar o endereço.");
        return;
    };
    let profile = std::env::temp_dir().join(format!("tdl_login_edge_{}", std::process::id()));
    let child = Command::new(edge)
        .arg("--inprivate")
        .arg(format!("--app={LOGIN_URL}"))
        .arg(format!("--user-data-dir={}", profile.display()))
        .args(["--remote-debugging-port=0", "--no-first-run", "--no-default-browser-check", "--disable-sync", "--window-size=520,780"])
        .spawn();
    let Ok(mut child) = child else { return };
    loop {
        std::thread::sleep(Duration::from_millis(400));
        if !matches!(child.try_wait(), Ok(None)) {
            break; // o usuário fechou a janela
        }
        if let Some(token) = poll_token(&profile) {
            let _ = std::fs::write(out, token);
            break;
        }
    }
    let _ = child.kill();
    let _ = child.wait();
    // os processos filhos do Edge soltam os arquivos do perfil logo depois
    for _ in 0..20 {
        if std::fs::remove_dir_all(&profile).is_ok() || !profile.exists() {
            break;
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn finds_token_in_page_url() {
        let list = json!([
            {"type": "background_page", "url": "chrome-extension://x/bg.html"},
            {"type": "page", "url": "https://www.twitch.tv/#access_token=abc123xyz&scope=chat%3Aread&token_type=bearer"}
        ]);
        assert_eq!(token_in_targets(&list).as_deref(), Some("abc123xyz"));
    }

    #[test]
    fn no_token_while_logging_in() {
        let list = json!([{"type": "page", "url": "https://id.twitch.tv/oauth2/authorize?response_type=token"}]);
        assert_eq!(token_in_targets(&list), None);
        assert_eq!(token_in_targets(&json!({"erro": 1})), None);
    }

    #[test]
    fn ignores_iframes() {
        let list = json!([{"type": "iframe", "url": "https://ads.example/#access_token=naoeh"}]);
        assert_eq!(token_in_targets(&list), None);
    }
}
