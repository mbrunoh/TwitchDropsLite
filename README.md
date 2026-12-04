# Twitch Drops Lite

Programa leve para Windows que "assiste" lives da Twitch em segundo plano para
ganhar **drops** e **pontos de canal**, sem precisar deixar o Chrome/Brave aberto.

- Fica no ícone da bandeja (perto do relógio), consumindo bem menos memória que um navegador.
- Você define uma lista de canais **em ordem de prioridade**; ele assiste
  **1 canal por conta**: o primeiro da lista que estiver online.
- Se um canal de prioridade maior entrar ao vivo, ele troca na hora.
- Resgata os drops e o baú de pontos sozinho.
- Aceita **várias contas** (cada uma assiste por conta própria).
- Inicia junto com o Windows (pode desligar nas Configurações).

## RubinOT (Live Coins)

O app foi ajustado para o sistema de **Live Coins do RubinOT**:
- Entra no **chat** do canal assistido (só leitura, nunca envia mensagens) e envia os eventos
  de "minuto assistido" da Twitch, além de manter a visualização leve.
- Por padrão só assiste lives com **`!rubinot` no título** (regra do RubinOT para contar).
  Dá para mudar ou apagar esse filtro em Configurações.
- Requisitos do próprio RubinOT, que o app **não** consegue fazer por você:
  - **personagem online no jogo** enquanto assiste;
  - a Twitch **vinculada** à conta do RubinOT (Manage Account no site ou janela da Live Store).
- Pela wiki do RubinOT, são 10 Live Coins a cada 5 min, e assistir várias lives ao mesmo tempo não soma.

**Canais com bônus (2x/3x):**
- **⚡ Boost manual:** em *Canais*, clique no ⚡ do canal que está com bônus na Live Store do jogo.
  Ele vira prioridade máxima por 3 h (ajustável em Configurações). Clique de novo para tirar.
- **2x/3x no título:** se o título da live tiver "2x", "x2", "3x", "dobro", "boost"..., o canal
  passa na frente sozinho e aparece com o selo "POSSÍVEL 2X". Não é confirmado pelo jogo.
- Ordem de escolha: ⚡ manual → 3x no título → 2x no título → ordem normal da lista.

**Quais lives participam:** o time oficial do RubinOT na Twitch (<https://www.twitch.tv/team/rubinot>)
reúne os streamers parceiros. Em *Canais*, o botão **Importar time RubinOT** adiciona todos ao fim
da sua lista. Só contam as lives que estiverem com `!rubinot` no título.

Se depois de uns 15 min com o personagem online as Live Coins não subirem, mude o
**Modo de visualização** para **Reserva (baixa 160p)** em Configurações e teste de novo.

---

## 1. Gerar o .exe (uma vez só)

1. Instale o **Python 3.12** em <https://www.python.org/downloads/>.
   Na instalação, marque **"Add python.exe to PATH"**.
2. Dê dois cliques em **`build.bat`**.
3. Depois de 1–3 minutos, abre a pasta `dist` com o **`TwitchDropsLite.exe`**.
4. Mova o .exe para onde quiser (ex.: `C:\Programas\TwitchDropsLite\`) e abra.

> O Windows SmartScreen ou o antivírus podem desconfiar do .exe na primeira vez
> (todo programa novo e sem assinatura digital passa por isso). No SmartScreen, clique em
> "Mais informações" → "Executar assim mesmo".

## 2. Usar

1. **Contas** → *Adicionar conta* → *Entrar com a Twitch*. Uma janelinha de login
   da Twitch abre; entre normalmente (com 2FA, se tiver). Ela fecha sozinha.
   - Se a janelinha não funcionar, use a **Opção 2**: abra o link no seu navegador,
     faça login e cole o endereço da página em que você cair
     (`https://www.twitch.tv/#access_token=...`).
2. **Canais** → digite o nome do canal (ou cole o link) → *Adicionar*.
   Arraste pelo ⋮⋮ ou use ↑/↓ para definir a prioridade. O 1º da lista é o mais importante.
3. Pronto. Feche a janela: o programa continua na bandeja.
   Clique com o botão direito no ícone para **Abrir**, **Pausar** ou **Sair**.

Ícone **colorido** = assistindo. Ícone **cinza** = pausado ou nenhum canal online.

## 3. Como funciona (drops oficiais da Twitch)

Essa parte só vale para drops **oficiais** da Twitch e fica desligada por padrão. Para ligar:
Configurações → "Usar o progresso do drop oficial...".

| Modo | O que faz | Consumo |
|---|---|---|
| **Leve** (padrão) | Avisa a Twitch que está assistindo (requisições minúsculas a cada 20s). **Nenhum vídeo é baixado.** | Quase zero de CPU e rede |
| **Reserva** | Se o drop não avançar por 12 min, passa a baixar a menor qualidade da live (160p) e descarta os dados. | ~100 MB/hora de internet |
| **Pular** | Se mesmo assim não avançar por 30 min (o canal ficou sem drops ou você já pegou todos), o canal é pulado por 4h e o próximo da lista é assistido. | — |

Esses tempos podem ser alterados em **Configurações**. Na aba **Status**, o botão
*Pular este canal* pula o canal na hora; *Limpar pulos* (aba Canais) desfaz.

Importante: a Twitch só dá progresso de drop em canais/jogos de uma campanha ativa e,
em alguns jogos, só depois de **vincular a conta do jogo** em
<https://www.twitch.tv/drops/campaigns>. Isso continua sendo com você.

## 4. Onde ficam os dados

`%APPDATA%\TwitchDropsLite\`
- `config.json`: canais, configurações e contas. Os tokens ficam criptografados com
  o DPAPI do Windows, ou seja, só o seu usuário do Windows consegue ler.
- `app.log`: histórico (também visível na aba **Log**).

Para desinstalar: desmarque "Iniciar junto com o Windows", saia do programa e apague
o .exe e a pasta acima.

## 5. Problemas comuns

- **"Sessão expirada"**: em *Contas*, clique em *Adicionar conta* e entre de novo com a mesma conta.
- **Drop não avança**: confira se a campanha está ativa, se o canal está participando e
  se a conta do jogo está vinculada. O log mostra quando entra em modo reserva e quando pula.
- **"PersistedQueryNotFound / hash desatualizado" no log**: a Twitch mudou um identificador
  interno. Os hashes podem ser sobrescritos sem recompilar, no `config.json`:
  ```json
  "gql_hashes": { "Inventory": "novo_hash_de_64_caracteres" }
  ```
  Nomes possíveis: `StreamInfo`, `PlaybackAccessToken`, `CurrentDrop`, `Inventory`,
  `ClaimDrop`, `ChannelPointsContext`, `ClaimCommunityPoints`. Os hashes atualizados costumam
  aparecer no `constants.py` do projeto open-source *TwitchDropsMiner* (DevilXD).
- **Abrir de novo com ele já rodando**: só traz a janela existente para a frente
  (nunca roda duas cópias).

## 6. Aviso

Automatizar a visualização vai contra os Termos de Serviço da Twitch. Ferramentas desse
tipo são usadas há anos sem banimentos em massa conhecidos, mas o risco para a conta existe
e é seu. O programa não envia mensagens no chat nem interage com ninguém.

## Estrutura do código

```
src/main.py          ponto de entrada, bandeja, instância única, contas
src/gui.py           interface (customtkinter, tema escuro)
src/miner.py         lógica por conta: prioridade, troca, modos, resgates
src/twitch_api.py    login, GQL, HLS, minuto assistido, drops, pontos
src/chat.py          presença no chat (somente leitura)
src/login_window.py  janelinha de login (WebView2 do Windows)
src/config.py        config.json + criptografia DPAPI
src/autostart.py     iniciar com o Windows
src/icon.py          ícone desenhado em código
tests/               testes da lógica (python -m pytest tests)
```

## Versão Rust (mais leve)

A pasta `rust/` é a mesma ferramenta reescrita em Rust, com controles nativos do Windows
(sem o tema escuro). Lê o mesmo `config.json` (mesma pasta, mesma criptografia DPAPI),
então dá para trocar e voltar sem refazer nada.

**Gerar:** com o Rust instalado (`rustup`, toolchain MSVC), rode `rust\build.bat`.
Sai `rust\dist\TwitchDropsLite.exe` (~2 MB, sem instalar nada).

**Testar sem mexer no app atual:** aponte para outra pasta de dados. Nesse modo ele usa
outra porta de instância única e nunca mexe na inicialização com o Windows:

```powershell
$env:TDL_DATA_DIR = "$env:TEMP\tdl-teste"
.\rust\dist\TwitchDropsLite.exe
```

**Trocar de vez:** saia do app Python (bandeja → Sair), rode o `.exe` novo uma vez
(sem `TDL_DATA_DIR`) e, se "Iniciar junto com o Windows" estiver ligado, ele regrava a
chave de inicialização apontando para si. Para voltar, faça o mesmo com o `.exe` antigo.

**Login:** "Entrar com a Twitch" abre a autorização da Twitch no Microsoft Edge em modo app
(janela própria, com um perfil guardado em `edge-login` na pasta de dados). Na primeira vez
você entra com usuário e senha; depois a sessão fica salva e basta clicar em autorizar. Para
adicionar outra conta, use "Não é você?" nessa tela. Sem o Edge, use o campo de colar o
endereço na aba Contas.

**Memória** (Windows 11, uma conta, medido com `Get-Process`/contador de desempenho):

| | Python | Rust |
|---|---|---|
| Memória no Gerenciador de Tarefas (WS privado) | 47 MB | 2,2 MB |
| Bytes privados | 88 MB (+1 MB do bootloader) | 3,0 MB |
| Working set total (inclui DLLs do Windows compartilhadas) | 76 MB | 18–20 MB |
| Tamanho do .exe | 27 MB | 2,2 MB |

Números do Rust medidos com a janela fechada e aberta (praticamente iguais) e uma conta
de teste; com farm real eles ainda serão confirmados.

```
rust/src/main.rs     ponto de entrada (instância única, --login)
rust/src/app.rs      núcleo: contas, mineradores, login
rust/src/miner.rs    lógica por conta (porte do miner.py, com os mesmos testes)
rust/src/twitch*.rs  GQL, HLS, minuto assistido, drops, pontos
rust/src/chat.rs     presença no chat (somente leitura)
rust/src/gui/        janela nativa (WinSafe) e bandeja
rust/src/login.rs    login pelo Edge em modo app
rust/build.rs        embute os ícones no .exe (sem rc.exe)
```
