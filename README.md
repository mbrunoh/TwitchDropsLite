# RubinOT Live Coins

Programa leve para Windows que "assiste" lives da Twitch em segundo plano para
acumular **Live Coins do RubinOT**, sem precisar deixar o navegador aberto.

- Fica no ícone da bandeja (perto do relógio), consumindo bem menos memória que um navegador.
- Você define uma lista de canais **em ordem de prioridade**; ele assiste
  **1 canal por conta**: o primeiro da lista que estiver online.
- Se um canal de prioridade maior entrar ao vivo, ele troca na hora.
- Mantém a visualização das lives e pode resgatar automaticamente o baú de pontos do canal.
- Aceita **várias contas** (cada uma assiste por conta própria).
- Inicia junto com o Windows (pode desligar nas Configurações).

## RubinOT (Live Coins)

O app foi ajustado para o sistema de **Live Coins do RubinOT**:
- Entra no **chat** do canal assistido (só leitura, nunca envia mensagens) e envia os eventos
  de "minuto assistido" da Twitch, além de manter a visualização leve.
- Só considera lives **online**, categorizadas como **Tibia** na Twitch e com **`!rubinot` no título**.
  Configurações permite adicionar outro termo obrigatório ao título, mas não remove esses requisitos.
- Requisitos do próprio RubinOT, que o app **não** consegue fazer por você:
  - **personagem online no jogo** enquanto assiste;
  - a Twitch **vinculada** à conta do RubinOT (Manage Account no site ou janela da Live Store).
- Pela wiki do RubinOT, são 10 Live Coins a cada 5 min, e assistir várias lives ao mesmo tempo não soma.

**Canais com bônus (2x/3x):**
- **⚡ Boost manual:** em *Canais*, clique no ⚡ do canal que está com bônus na Live Store do jogo.
  Ele vira prioridade máxima por 3 h (ajustável em Configurações). Clique de novo para tirar.
- **Palavras-chave:** configure termos em *Configurações* para priorizar canais cujo título os contenha.
- **2x/3x no título:** se o título da live tiver "2x", "x2", "3x", "dobro", "boost"..., o canal
  passa na frente sozinho e aparece com o selo "POSSÍVEL 2X". Não é confirmado pelo jogo.
- Ordem de escolha: ⚡ manual → palavra-chave → 3x no título → 2x no título → ordem normal da lista.

Se depois de uns 15 min com o personagem online as Live Coins não subirem, mude o
**Modo de visualização** para **Reserva (baixa 160p)** em Configurações e teste de novo.

---

## 1. Gerar o .exe (uma vez só)

1. Instale o **Python 3.12** em <https://www.python.org/downloads/>.
   Na instalação, marque **"Add python.exe to PATH"**.
2. Dê dois cliques em **`build.bat`**.
3. Depois de 1–3 minutos, abre a pasta `dist` com o **`RubinOTLiveCoins.exe`**.
4. Mova o .exe para onde quiser e abra.

> O Windows SmartScreen ou o antivírus podem desconfiar do .exe na primeira vez
> (todo programa novo e sem assinatura digital passa por isso). No SmartScreen, clique em
> "Mais informações" → "Executar assim mesmo".

## 2. Usar

1. **Contas** → *Adicionar conta* → *Entrar com a Twitch*. Uma janela separada de login
   será aberta; entre e autorize para conectar a conta automaticamente.
2. **Canais** → digite o nome do canal (ou cole o link) → *Adicionar*.
   Só lives em Tibia com `!rubinot` no título entram na fila. Arraste pelo ⋮⋮ ou use ↑/↓
   para definir a prioridade entre os canais elegíveis.
3. Pronto. Feche a janela: o programa continua na bandeja.
   Clique com o botão direito no ícone para **Abrir**, **Pausar** ou **Sair**.

Ícone **colorido** = assistindo. Ícone **cinza** = pausado ou nenhum canal online.

## 3. Modos de visualização

| Modo | O que faz | Consumo |
|---|---|---|
| **Leve** (padrão) | Mantém a visualização com requisições leves. **Nenhum vídeo é baixado.** | Quase zero de CPU e rede |
| **Reserva** | Baixa a menor qualidade da live (160p) e descarta os dados. | ~100 MB/hora de internet |

O bloco de Live Coins é atualizado a cada segundo e estima 10 moedas a cada 5 minutos assistidos.
O botão *Pular canal* pula a live atual; *Limpar pulos* (aba Canais) desfaz.

## 4. Onde ficam os dados

`%APPDATA%\TwitchDropsLite\`
- `config.json`: canais, configurações e contas. Os tokens ficam criptografados com
  o DPAPI do Windows, ou seja, só o seu usuário do Windows consegue ler.
- `app.log`: histórico (também visível na aba **Log**).

Para desinstalar: desmarque "Iniciar junto com o Windows", saia do programa e apague
o .exe e a pasta acima.

## 5. Problemas comuns

- **"Sessão expirada"**: em *Contas*, clique em *Adicionar conta* e entre de novo com a mesma conta.
- **"PersistedQueryNotFound / hash desatualizado" no log**: a Twitch mudou um identificador
  interno. Os hashes podem ser sobrescritos sem recompilar, no `config.json`:
  ```json
  "gql_hashes": { "Inventory": "novo_hash_de_64_caracteres" }
  ```
  Nomes possíveis: `StreamInfo`, `PlaybackAccessToken`, `ChannelPointsContext`,
  `ClaimCommunityPoints`. Os hashes atualizados podem ser informados no arquivo
  `config.json` sem recompilar.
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
src/miner.py         lógica por conta: prioridade, troca, modos, Live Coins
src/twitch_api.py    login, GQL, HLS, minuto assistido e pontos do canal
src/chat.py          presença no chat (somente leitura)
src/login_window.py  janela separada de login da Twitch
src/config.py        config.json + criptografia DPAPI
src/autostart.py     iniciar com o Windows
src/icon.py          ícone desenhado em código
tests/               testes da lógica (python -m pytest tests)
```
