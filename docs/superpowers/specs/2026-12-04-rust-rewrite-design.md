# Twitch Drops Lite em Rust — design

Data: 2026-12-04 · Status: rascunho para aprovação

## Intenção

O app fica o dia todo na bandeja. O objetivo é **gastar o mínimo de RAM possível**,
sem número-alvo fixo: quanto menos, melhor.

Medição da versão Python 1.3.0 (PyInstaller `--onefile`, janela escondida, 2026-12-04):

| Processo | Working set | Private bytes |
|---|---|---|
| app Python | 92 MB | 96 MB |
| bootloader PyInstaller | 9 MB | 1,4 MB |

Depois de `EmptyWorkingSet`, o conjunto quente volta a ~28 MB, ou seja, ~65 MB eram runtime/GUI
parados (Python, Tk/customtkinter, Pillow, SSL). Expectativa em Rust: **4–8 MB** (estimativa, a confirmar
medindo).

## Objetivos

- Paridade de funcionalidades com a versão Python 1.3.0 (`src/*.py` é a especificação de comportamento):
  - várias contas, 1 canal por conta, prioridade da lista, troca imediata quando um canal mais prioritário entra ao vivo;
  - filtro de título (`!rubinot` por padrão), prioridade por boost: ⚡ manual → 3x no título → 2x no título → ordem da lista;
  - modos de visualização `leve` (HEAD nos segmentos) e `reserva` (baixa e descarta 160p);
  - evento minute-watched (spade), progresso/resgate de drops, inventário, baú de pontos;
  - presença no chat via IRC/WebSocket, somente leitura;
  - pular canal, limpar pulos, pausar/retomar, importar time da Twitch (`team_members`);
  - stall skip (`fallback_after_min`, `skip_after_min`, `skip_hours`) quando `stall_skip` está ligado;
  - validação/refresh de token, `AuthError` tratado como hoje;
  - todas as configurações de `DEFAULT_SETTINGS`, incluindo override de `gql_hashes`.
- **Compatibilidade total com a instalação atual:**
  - mesmo `%APPDATA%\TwitchDropsLite\config.json`, mesmo formato (`dpapi:` / `plain:` + base64);
  - um arquivo escrito pelo Rust deve continuar legível pelo Python (permite voltar atrás);
  - mesmo `app.log` (rotação 1 MB × 3), mesma porta de instância única `127.0.0.1:47823` com o comando `show`;
  - mesma chave `HKCU\...\Run` valor `TwitchDropsLite` = `"<exe>" --minimized`.
- Um único `.exe`, sem instalador e sem processo bootloader.

## Não-objetivos

- Tema escuro personalizado, cards, arrastar para reordenar (decisão do usuário: controles nativos).
- Suporte a Linux/macOS.
- Mudar a lógica de farm, os endpoints ou as operações GQL. É uma tradução, não um redesenho.

## Anti-objetivos (falha mesmo que funcione)

- Qualquer coisa pesada que fique carregada enquanto o app está só na bandeja: WebView2 no processo
  principal, renderização por GPU, runtime assíncrono (tokio), OpenSSL embutido.
- Regressão no farm: contar menos minutos, perder resgates ou deixar de trocar de canal.
- Perder ou corromper contas/tokens do `config.json` atual.

## Restrições

- Windows 10/11. O WebView2 Runtime só é exigido para a janela de login.
- Rust ainda não está instalado na máquina: será preciso o `rustup` (toolchain `stable-x86_64-pc-windows-msvc`)
  e o Visual Studio Build Tools (C++).

## Abordagens consideradas

1. **WinSafe + `ureq` + `tungstenite`, uma thread por conta.** ← **escolhida**
   Controles nativos do Windows via WinSafe (`gui`, mantido ativamente). HTTP blocking via `ureq` e chat via
   `tungstenite`, ambos com `native-tls` (SChannel do Windows, sem biblioteca SSL própria). O modelo de threads
   é o mesmo do Python, então a tradução é quase direta.
2. **Crate `windows` (Microsoft) puro.** Mesmo resultado de RAM, mas 2–3× mais código de UI. Só se o WinSafe não
   cobrir algo.
3. **`reqwest` + `tokio`.** Runtime e threads extras = mais RAM, sem ganho para ~10 conexões. Contraria o objetivo.

## Design

### Onde fica

Crate novo em `rust/` (`rust/Cargo.toml`, `rust/src/`). O Python continua no repositório até o usuário confirmar
a paridade e decidir removê-lo. *(decisão minha)*

### Módulos (espelham o Python)

| Rust | Python | Conteúdo |
|---|---|---|
| `config.rs` | `config.py` | load/save JSON atômico (tmp + rename), DPAPI (`CryptProtectData`/`CryptUnprotectData`), `normalize_channel`, defaults |
| `twitch.rs` | `twitch_api.py` | headers do client Android, GQL (hash persistido + override), streams, playlist HLS, spade, drops, pontos, team, validate/refresh, `extract_token` |
| `miner.rs` | `miner.py` | thread por conta, mesmo `step()` com os mesmos intervalos, snapshot para a UI |
| `chat.rs` | `chat.py` | thread IRC/WebSocket, JOIN/PART, PING, backoff, pausa de 10 min em falha de auth |
| `gui.rs` | `gui.py` | janela nativa e ícone da bandeja |
| `autostart.rs` | `autostart.py` | chave Run |
| `login.rs` | `login_window.py` | modo `--login <arquivo>` com WebView2 |
| `main.rs` | `main.py` | instância única, log, orquestração |

### Threads

- Thread principal: loop de mensagens do Windows (janela + bandeja).
- Por conta: 1 thread do minerador + 1 thread do chat (igual hoje).
- 1 thread para o servidor de instância única.
- Estado compartilhado: cada minerador publica um snapshot (`Arc<Mutex<Snapshot>>`). Um timer de 1 s roda sempre
  e atualiza a dica e o ícone da bandeja só quando eles mudam (como `update_tray`). A janela só é atualizada quando
  está aberta.
- HTTP: um `ureq::Agent` por conta **com cookies ligados**, como a `requests.Session` do Python, que reenvia os
  cookies da twitch.tv para gql e spade.
- Comandos da UI para o minerador: `poke`, `skip`, `clear_skips`, `stop`, via canal/`Condvar` (equivalente a
  `stop_event.wait`).

### Leveza (decisões para o mínimo de RAM)

- `native-tls` em vez de `rustls`, sem OpenSSL.
- Sem runtime assíncrono. `std::thread::Builder::stack_size(256 KiB)` nas threads de trabalho.
- Ícones `.ico` (ativo/ocioso) embutidos como recurso via `build.rs`. Os arquivos saem uma vez de `src/icon.py` e
  ficam versionados em `rust/assets/`.
- Janela principal **destruída ao fechar**, não só escondida. Na bandeja, fica apenas uma janela invisível que é
  dona do ícone. Se o WinSafe tornar isso inviável, esconder e medir a diferença (ver "Para o construtor").
- Log: buffer circular de ~500 linhas na memória (para a aba Log) + arquivo com rotação. Sem framework de log pesado.
- Perfil release: `lto = true`, `codegen-units = 1`, `panic = "abort"`, `strip = true`, `opt-level = "s"`.
- Respostas HTTP descartadas assim que lidas. Na `reserva`, os segmentos são lidos em blocos de 64 KiB e jogados fora,
  nunca acumulados.

### Interface (controles nativos)

```
┌ Twitch Drops Lite ─────────────────────────────────────────────┐
│ [Painel] [Canais] [Contas] [Configurações] [Log]               │
│ ┌───────────────────────────────────────────────────────────┐  │
│ │ Painel:                                                   │  │
│ │ Lembrete RubinOT (personagem online, Twitch vinculada) [x]│  │
│ │ ASSISTINDO 1/2 │ TEMPO ASSISTIDO 1h20 │ LIVE COINS (EST.) │  │
│ │ 160 │ BAÚS DE PONTOS 3 (saldo)                            │  │
│ │ ListView, uma linha por conta:                            │  │
│ │ Conta │ Canal │ Jogo │ Título │ Boost │ Modo │ Chat │     │  │
│ │ Assistindo há │ Próx. 5 min (faltam m:ss) │ Drop │ Estado │  │
│ │ [Pular canal]                                             │  │
│ ├───────────────────────────────────────────────────────────┤  │
│ │ Canais: [ canal/@/URL ][Adicionar] [Importar time RubinOT]│  │
│ │ ListView: # │ Canal │ Status (ao vivo/offline/pulado/2x)  │  │
│ │ [↑][↓][⚡ Boost][Remover][Limpar pulos]                    │  │
│ ├───────────────────────────────────────────────────────────┤  │
│ │ Contas: ListView (login │ ativa │ estado)                 │  │
│ │ [Entrar com a Twitch] [Colar endereço…] [Ativar/Desativar]│  │
│ │ [Remover]                                                 │  │
│ ├───────────────────────────────────────────────────────────┤  │
│ │ Configurações: checkboxes, campos numéricos, filtro de    │  │
│ │ título, modo Leve/Reserva, [Abrir pasta de dados]         │  │
│ ├───────────────────────────────────────────────────────────┤  │
│ │ Log: Edit multilinha somente leitura [Limpar]             │  │
│ └───────────────────────────────────────────────────────────┘  │
│ ● Farmando — 1 de 2 conta(s) em canal_x     [❚❚ Pausar]        │ ← barra de status
└────────────────────────────────────────────────────────────────┘
```

- O Painel mantém **todo** o conteúdo de `_build_painel`/`_refresh_painel`, apresentado com rótulos e colunas
  em vez de cards: os quatro totais (Live Coins estimadas = `total_sec // 300 * 10`), boost (⚡ manual /
  POSSÍVEL 2X), modo (LEVE / RESERVA 160p), contagem até o próximo bloco de 5 min e o lembrete que pode ser
  fechado (`hide_tip`). O status de cada canal na aba Canais segue as regras de `_refresh_canais`.
- Os avisos rápidos (toasts) viram texto temporário na barra de status.
- A bandeja tem: Abrir (padrão no duplo clique), Pausado (com marca), Sair. O ícone muda entre ativo e ocioso, e a
  dica tem até 127 caracteres, como hoje.
- Sem contas, o app abre direto na aba Contas. `--minimized` inicia só na bandeja.

### Login

- O mesmo `.exe` é aberto como `--login <arquivo>`, num processo separado: janela WebView2 com `LOGIN_URL`, pasta de
  dados temporária e descartável (login limpo, para permitir outra conta). Monitora a URL até achar
  `access_token=`, grava o token no arquivo e sai.
- O processo principal espera esse processo terminar (timeout de 30 min), lê o arquivo e valida (`client_id`
  precisa bater). Depois faz o `upsert` da conta e inicia o minerador.
- O fallback de colar o endereço `#access_token=...` continua.

### Testes

- Portar `tests/test_miner.py` para testes Rust com uma Twitch falsa (trait ou closures injetadas no minerador) e
  relógio falso, cobrindo os mesmos casos.
- Teste de ida e volta do `config.json`: o Rust lê um arquivo gerado pelo Python e o Python lê o arquivo gerado
  pelo Rust. Chaves desconhecidas em `settings` são preservadas e números mantêm o tipo (`12` continua `12`, não
  vira `12.0`). A parte com tokens DPAPI só roda na máquina do usuário, porque eles só abrem para o mesmo usuário do
  Windows.
- **Isolamento durante o desenvolvimento:** builds de teste usam outra pasta de dados (variável de ambiente, ex.
  `TDL_DATA_DIR`) e não mexem na chave Run. O app Python continua instalado e rodando até a troca.

### Critério de sucesso (medição)

Rodar o `.exe` release com 1 conta farmando no modo `leve`, janela fechada, por 10 min. Registrar working set e
private bytes (`Get-Process`) e comparar com os 92/96 MB do Python. Repetir com a janela aberta. Conferir no log
que spade, drops e pontos continuam funcionando.

## Para o construtor decidir

- Crate do WebView2 para `--login`: o mais leve entre `webview2-com` direto e `wry`. Ele só roda no processo filho,
  então importa mais o tamanho do binário e a simplicidade.
- Se o WinSafe permite destruir e recriar a janela principal mantendo o loop de mensagens da bandeja. Se não,
  esconder e medir.
- Layout exato, tamanhos e textos, mantendo os textos em português do Python.
- Script de build (`rust/build.bat` ou instruções no README).
