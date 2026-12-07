"""Um minerador por conta: escolhe o canal, mantém a visualização e resgata bônus de pontos."""
from __future__ import annotations

import logging
import re
import threading
import time
from typing import Callable

import twitch_api as tw
from chat import ChatPresence
from config import Config, REQUIRED_TITLE, decrypt

WATCH_INTERVAL = 20        # s entre "batidas" de visualização
POINTS_INTERVAL = 90       # s entre checagens do baú de pontos
SPADE_INTERVAL = 60        # s entre eventos "minuto assistido"
VALIDATE_INTERVAL = 3600   # s entre validações do token


_BOOST3 = re.compile(r"(?<![a-z0-9])(3x|x3|triplo|triple)(?![a-z0-9])", re.I)
_BOOST2 = re.compile(r"(?<![a-z0-9])(2x|x2|dobro|dobrado|double|boost(ed|ado)?)(?![a-z0-9])", re.I)


def title_boost(title: str) -> int:
    """3 ou 2 se o título sugere multiplicador de Live Coins; 0 caso contrário."""
    title = title or ""
    if _BOOST3.search(title):
        return 3
    if _BOOST2.search(title):
        return 2
    return 0


def keyword_boost(title: str, keywords: str) -> bool:
    title = (title or "").casefold()
    words = (word.strip().casefold() for word in re.split(r"[,;\n]+", keywords or ""))
    return any(word and word in title for word in words)


class Miner(threading.Thread):
    def __init__(self, config: Config, user_id: str, paused: threading.Event,
                 client_factory: Callable[..., tw.TwitchClient] = tw.TwitchClient,
                 clock: Callable[[], float] = time.time):
        super().__init__(daemon=True, name=f"miner-{user_id}")
        self.config = config
        self.user_id = user_id
        acc = config.get_account(user_id) or {}
        self.login = acc.get("login", user_id)
        self.paused = paused
        self.client_factory = client_factory
        self.now = clock
        self.log = logging.getLogger(self.login)
        self.stop_event = threading.Event()
        self.lock = threading.Lock()

        self.client: tw.TwitchClient | None = None
        self.chat: ChatPresence | None = None
        self.auth_failed = False
        self.channels: dict[str, dict] = {}       # login -> info de stream
        self.skipped: dict[str, float] = {}       # login -> pulado até (timestamp)
        self.current: str | None = None
        self.sess: dict = {}
        self.total_watched = 0
        self.state = "iniciando"
        self.state_text = "Iniciando…"
        self._t = {"online": 0.0, "watch": 0.0, "points": 0.0,
                   "validate": 0.0, "spade": 0.0}

    # ------------------------------------------------------------------ API p/ GUI
    def snapshot(self) -> dict:
        with self.lock:
            pending = self._pending_watch_seconds(self.now())
            return {
                "user_id": self.user_id,
                "login": self.login,
                "state": self.state,
                "text": self.state_text,
                "channel": self.current,
                "channel_info": dict(self.channels.get(self.current, {})) if self.current else {},
                "mode": self.sess.get("mode", ""),
                "watched_sec": int(self.sess.get("watched", 0) + pending),
                "total_sec": int(self.total_watched + pending),
                "paused": self.paused.is_set(),
                "chat": self._chat_state(),
                "channels": {k: dict(v) for k, v in self.channels.items()},
                "skipped": dict(self.skipped),
            }

    def stop(self) -> None:
        self.stop_event.set()
        if self.chat:
            self.chat.stop()

    def _chat_state(self) -> str:
        if not self.chat:
            return "desligado"
        if self.chat.auth_failed:
            return "recusado"
        if self.current and self.chat.joined == self.current:
            return "conectado"
        return "conectando" if self.current else "aguardando"

    def _sync_chat(self, st: dict) -> None:
        if st.get("join_chat", True) and self.client:
            if self.chat is None:
                self.chat = ChatPresence(self.login, lambda: self.client.token if self.client else "",
                                         self.log)
                self.chat.start()
            want = None if self.paused.is_set() else self.current
            self.chat.set_channel(want)
        elif self.chat is not None:
            self.chat.stop()
            self.chat = None

    def skip_current(self, hours: float | None = None) -> None:
        with self.lock:
            if self.current:
                hours = hours if hours is not None else self.config.settings["skip_hours"]
                self.skipped[self.current] = self.now() + hours * 3600
                self.log.info("Canal %s pulado manualmente por %sh.", self.current, hours)
                self._t["online"] = 0  # reavalia já

    def clear_skips(self) -> None:
        with self.lock:
            self.skipped.clear()
            self._t["online"] = 0

    def poke(self) -> None:
        """Pede reavaliação imediata (ex.: ordem dos canais mudou)."""
        self._t["online"] = 0

    def commit_watch_time(self) -> None:
        """Fecha o intervalo visível antes de pausar ou retomar a contagem."""
        pending = self._pending_watch_seconds(self.now())
        self.sess["watched"] = self.sess.get("watched", 0) + pending
        self.total_watched += pending
        if self.sess.get("watch_tick_at") is not None:
            self.sess["watch_tick_at"] = self.now()

    def _pending_watch_seconds(self, now: float) -> int:
        tick_at = self.sess.get("watch_tick_at")
        if tick_at is None or self.paused.is_set():
            return 0
        return min(WATCH_INTERVAL, max(0, int(now - tick_at)))

    # ------------------------------------------------------------------ loop
    def _set_state(self, state: str, text: str) -> None:
        with self.lock:
            self.state, self.state_text = state, text

    def run(self) -> None:
        self.log.info("Minerador iniciado.")
        while not self.stop_event.is_set():
            try:
                self.step()
            except tw.AuthError as exc:
                self.log.warning("Problema de autenticação: %s", exc)
                self.client = None
            except Exception as exc:  # noqa: BLE001 — nunca deixar a thread morrer
                self.log.error("Erro: %s", exc)
                self.log.debug("detalhes", exc_info=True)
                self.stop_event.wait(10)
            self.stop_event.wait(1)
        self.log.info("Minerador parado.")

    def step(self) -> None:
        now = self.now()
        if self.client is None:
            if self.auth_failed:
                return
            if not self._authenticate():
                return
        st = self.config.settings
        self._sync_chat(st)

        if now >= self._t["validate"]:
            self._t["validate"] = now + VALIDATE_INTERVAL
            if not self._revalidate():
                return

        if now >= self._t["online"]:
            self._t["online"] = now + max(30, int(st["check_online_sec"]))
            self._refresh_online()
            self._select_channel()

        if self.paused.is_set():
            self._set_state("pausado", "Pausado")
            return

        if not self.current:
            return

        if self.sess:
            desired = "reserva" if st.get("watch_mode") == "reserva" else "leve"
            if self.sess.get("mode") != desired:
                self.sess["mode"] = desired
                self.sess["playlist"] = None
                self.log.info("Modo de visualização: %s.", desired)

        if now >= self._t["watch"]:
            self._t["watch"] = now + WATCH_INTERVAL
            self._watch()
            if not self.current:
                return

        if now >= self._t["spade"]:
            self._t["spade"] = now + SPADE_INTERVAL
            info = self.channels.get(self.current, {})
            if not self.client.minute_watched(info):
                self.log.debug("Evento minute-watched falhou para %s.", self.current)

        if st["auto_claim_points"] and now >= self._t["points"]:
            self._t["points"] = now + POINTS_INTERVAL
            self._check_points()

        self._update_watch_text()

    # ------------------------------------------------------------------ auth
    def _authenticate(self) -> bool:
        acc = self.config.get_account(self.user_id)
        if not acc:
            self.stop()
            return False
        token = decrypt(acc.get("token"))
        if not token:
            return self._auth_fail("Não foi possível ler o token salvo. Faça login novamente.")
        try:
            info = tw.validate_token(token)
        except Exception as exc:  # rede fora
            self._set_state("erro", f"Sem conexão com a Twitch ({exc}). Tentando de novo…")
            self.stop_event.wait(30)
            return False
        if info is None:
            refreshed = tw.refresh_token(decrypt(acc.get("refresh")) or "")
            if not refreshed:
                return self._auth_fail("Sessão expirada. Faça login novamente na aba Contas.")
            token = refreshed["access_token"]
            self.config.update_tokens(self.user_id, token, refreshed.get("refresh_token"))
            self.log.info("Token renovado.")
        self.client = self.client_factory(token, acc["device_id"], self.user_id,
                                          self.config.gql_hashes)
        self._t["validate"] = self.now() + VALIDATE_INTERVAL
        self._set_state("ocioso", "Conectado.")
        self.log.info("Conectado como %s.", self.login)
        return True

    def _revalidate(self) -> bool:
        try:
            if tw.validate_token(self.client.token) is None:
                self.client = None
                return False
        except Exception:
            pass  # rede instável: tenta na próxima
        return True

    def _auth_fail(self, msg: str) -> bool:
        self.auth_failed = True
        self._set_state("auth", msg)
        self.log.error(msg)
        return False

    # ------------------------------------------------------------------ canais
    def _refresh_online(self) -> None:
        wanted = self.config.channels
        if not wanted:
            with self.lock:
                self.channels = {}
            return
        infos = self.client.streams(wanted)
        with self.lock:
            self.channels = {c: infos.get(c, {"login": c, "live": False, "exists": False})
                             for c in wanted}
        for c, info in self.channels.items():
            if not info.get("exists", True):
                self.log.warning("Canal '%s' não existe na Twitch.", c)

    def _select_channel(self) -> None:
        now = self.now()
        order = self.config.channels
        with self.lock:
            for c, until in list(self.skipped.items()):
                if until <= now:
                    del self.skipped[c]
                    self.log.info("Canal %s voltou a ser elegível.", c)
            target = self._pick(order)
        if target == self.current:
            if target is None:
                self._idle_text(order)
            return
        if target is None:
            self.log.info("Parou de assistir %s (offline/pulado/removido).", self.current)
            self.commit_watch_time()
            with self.lock:
                self.current, self.sess = None, {}
            self._idle_text(order)
            return
        prev = self.current
        if prev:
            self.commit_watch_time()
        with self.lock:
            self.current = target
            mode = "reserva" if self.config.settings.get("watch_mode") == "reserva" else "leve"
            self.sess = {"login": target, "mode": mode, "start": now, "last_progress": now, "watched": 0,
                         "channel_id": self.channels[target].get("id")}
        prio = order.index(target) + 1
        why = {0: ", boost manual", 1: ", palavra-chave", 2: ", 3x no título",
               3: ", 2x no título"}.get(self._rank(
                   target, self.config.boosts, self.config.settings.get("title_boost", True),
                   self.config.settings.get("boost_keywords", "")), "")
        if prev:
            self.log.info("Trocando %s -> %s (prioridade %d%s).", prev, target, prio, why)
        else:
            self.log.info("Assistindo %s (prioridade %d%s).", target, prio, why)
        self._t["watch"] = now
        self._t["points"] = now + 10
        self._t["spade"] = now + 5
        if self.chat:
            self.chat.set_channel(target)
        self._update_watch_text()

    def _rank(self, c: str, boosts: dict, use_title: bool, keywords: str) -> int:
        """0 = manual, 1 = palavra-chave, 2 = 3x, 3 = 2x, 4 = normal."""
        if c in boosts:
            return 0
        if keyword_boost(self.channels.get(c, {}).get("title", ""), keywords):
            return 1
        if use_title:
            b = title_boost(self.channels.get(c, {}).get("title", ""))
            if b:
                return 2 if b == 3 else 3
        return 4

    def _pick(self, order: list[str]) -> str | None:
        boosts = self.config.boosts
        use_title = self.config.settings.get("title_boost", True)
        keywords = self.config.settings.get("boost_keywords", "")
        elig = [c for c in order if self._eligible(c)]
        if not elig:
            return None
        return min(elig, key=lambda c: (self._rank(c, boosts, use_title, keywords), order.index(c)))

    def _eligible(self, c: str) -> bool:
        info = self.channels.get(c, {})
        if not info.get("live") or c in self.skipped:
            return False
        game = (info.get("game") or "").strip().casefold()
        title = (info.get("title") or "").casefold()
        if game != "tibia" or REQUIRED_TITLE not in title:
            return False
        flt = (self.config.settings.get("title_filter") or "").strip().casefold()
        return not flt or flt in title

    def _idle_text(self, order: list[str]) -> None:
        if not order:
            self._set_state("ocioso", "Adicione canais na aba Canais.")
        elif self.skipped and all(c in self.skipped or not self.channels.get(c, {}).get("live")
                                  for c in order):
            self._set_state("ocioso", "Nenhum canal elegível online (alguns estão pulados).")
        elif any(self.channels.get(c, {}).get("live") for c in order):
            settings = self.config.settings
            requirements = ["categoria Tibia na Twitch", f"{REQUIRED_TITLE} no título"]
            flt = (settings.get("title_filter") or "").strip()
            if flt and flt.casefold() != REQUIRED_TITLE:
                requirements.append(f'"{flt}" no título')
            self._set_state("ocioso", "Canais online, mas nenhum atende a: "
                            f"{', '.join(requirements)}. Aguardando…")
        else:
            self._set_state("ocioso", "Nenhum canal da lista está online. Aguardando…")

    # ------------------------------------------------------------------ assistir
    def _watch(self) -> None:
        full = self.sess.get("mode") == "reserva"
        res = self.client.watch_tick(self.sess, full=full)
        if res == "offline":
            self.log.info("%s ficou offline.", self.current)
            with self.lock:
                if self.current in self.channels:
                    self.channels[self.current]["live"] = False
            self._select_channel()
        elif res == "ok":
            now = self.now()
            last_tick = self.sess.get("watch_tick_at")
            if last_tick is not None:
                elapsed = max(0, int(now - last_tick))
                self.sess["watched"] = self.sess.get("watched", 0) + elapsed
                self.total_watched += elapsed
            self.sess["watch_tick_at"] = now
        elif res == "erro":
            self.log.debug("Falha numa batida de visualização em %s.", self.current)

    def _update_watch_text(self) -> None:
        if not self.current:
            return
        info = self.channels.get(self.current, {})
        mode = "modo leve" if self.sess.get("mode") == "leve" else "modo reserva (160p)"
        game = f" — {info['game']}" if info.get("game") else ""
        self._set_state("assistindo", f"Assistindo {info.get('display', self.current)}{game} ({mode})")

    # ------------------------------------------------------------------ pontos
    def _check_points(self) -> None:
        try:
            ctx = self.client.points_context(self.current)
        except tw.GQLError as exc:
            self.log.debug("Pontos indisponíveis: %s", exc)
            return
        if ctx.get("claim_id") and self.sess.get("channel_id"):
            try:
                if self.client.claim_points(self.sess["channel_id"], ctx["claim_id"]):
                    self.log.info("Baú de pontos resgatado em %s.", self.current)
            except tw.GQLError as exc:
                self.log.warning("Erro ao resgatar baú de pontos: %s", exc)
