"""Um "minerador" por conta: escolhe o canal, mantém a visualização, resgata drops e pontos."""
from __future__ import annotations

import logging
import re
import threading
import time
from typing import Callable

import twitch_api as tw
from chat import ChatPresence
from config import Config, decrypt

WATCH_INTERVAL = 20        # s entre "batidas" de visualização
DROP_CHECK_INTERVAL = 60   # s entre checagens do progresso do drop atual
POINTS_INTERVAL = 90       # s entre checagens do baú de pontos
INVENTORY_INTERVAL = 300   # s entre leituras do inventário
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
        self.inventory: list[dict] = []
        self.drop_names: dict[str, tuple[str, str]] = {}
        self.drops_claimed = 0
        self.bonus_claimed = 0
        self.points_balance: int | None = None
        self.total_watched = 0
        self.state = "iniciando"
        self.state_text = "Iniciando…"
        self._inv_signal: tuple | None = None
        self._claim_failures: set[str] = set()
        self._t = {"online": 0.0, "watch": 0.0, "drop": 0.0, "points": 0.0,
                   "inv": 0.0, "validate": 0.0, "spade": 0.0}

    # ------------------------------------------------------------------ API p/ GUI
    def snapshot(self) -> dict:
        with self.lock:
            drop = self.sess.get("drop")
            return {
                "user_id": self.user_id,
                "login": self.login,
                "state": self.state,
                "text": self.state_text,
                "channel": self.current,
                "channel_info": dict(self.channels.get(self.current, {})) if self.current else {},
                "mode": self.sess.get("mode", ""),
                "drop": dict(drop) if drop else None,
                "points": self.points_balance,
                "bonus_claimed": self.bonus_claimed,
                "drops_claimed": self.drops_claimed,
                "watched_sec": int(self.sess.get("watched", 0)),
                "total_sec": int(self.total_watched),
                "paused": self.paused.is_set(),
                "chat": self._chat_state(),
                "channels": {k: dict(v) for k, v in self.channels.items()},
                "skipped": dict(self.skipped),
                "inventory": [dict(c, drops=[dict(d) for d in c["drops"]]) for c in self.inventory],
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

        if now >= self._t["inv"]:
            self._t["inv"] = now + INVENTORY_INTERVAL
            self._refresh_inventory(claim=st["auto_claim_drops"])

        if self.paused.is_set():
            self._set_state("pausado", "Pausado")
            return

        if not self.current:
            return

        if not st.get("stall_skip", False) and self.sess:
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

        if now >= self._t["drop"]:
            self._t["drop"] = now + DROP_CHECK_INTERVAL
            self._check_drop(st)

        if st["auto_claim_points"] and now >= self._t["points"]:
            self._t["points"] = now + POINTS_INTERVAL
            self._check_points()

        if st.get("stall_skip", False):
            self._check_stall(st)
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
            with self.lock:
                self.current, self.sess = None, {}
            self._idle_text(order)
            return
        prev = self.current
        with self.lock:
            self.current = target
            mode = "reserva" if self.config.settings.get("watch_mode") == "reserva" else "leve"
            self.sess = {"login": target, "mode": mode, "start": now, "last_progress": now, "watched": 0,
                         "progress_key": None, "progress_known": False, "drop": None,
                         "channel_id": self.channels[target].get("id")}
            self.points_balance = None
        prio = order.index(target) + 1
        why = {0: ", boost manual", 1: ", 3x no título", 2: ", 2x no título"}.get(
            self._rank(target, self.config.boosts, self.config.settings.get("title_boost", True)), "")
        if prev:
            self.log.info("Trocando %s -> %s (prioridade %d%s).", prev, target, prio, why)
        else:
            self.log.info("Assistindo %s (prioridade %d%s).", target, prio, why)
        self._t["watch"] = now
        self._t["drop"] = now + DROP_CHECK_INTERVAL
        self._t["points"] = now + 10
        self._t["spade"] = now + 5
        if self.chat:
            self.chat.set_channel(target)
        self._update_watch_text()

    def _rank(self, c: str, boosts: dict, use_title: bool) -> int:
        """0 = boost manual, 1 = 3x no título, 2 = 2x no título, 3 = normal."""
        if c in boosts:
            return 0
        if use_title:
            b = title_boost(self.channels.get(c, {}).get("title", ""))
            if b:
                return 1 if b == 3 else 2
        return 3

    def _pick(self, order: list[str]) -> str | None:
        boosts = self.config.boosts
        use_title = self.config.settings.get("title_boost", True)
        elig = [c for c in order if self._eligible(c)]
        if not elig:
            return None
        return min(elig, key=lambda c: (self._rank(c, boosts, use_title), order.index(c)))

    def _eligible(self, c: str) -> bool:
        info = self.channels.get(c, {})
        if not info.get("live") or c in self.skipped:
            return False
        flt = (self.config.settings.get("title_filter") or "").strip().lower()
        return not flt or flt in (info.get("title") or "").lower()

    def _idle_text(self, order: list[str]) -> None:
        if not order:
            self._set_state("ocioso", "Adicione canais na aba Canais.")
        elif self.skipped and all(c in self.skipped or not self.channels.get(c, {}).get("live")
                                  for c in order):
            self._set_state("ocioso", "Nenhum canal elegível online (alguns estão pulados).")
        elif any(self.channels.get(c, {}).get("live") for c in order):
            flt = self.config.settings.get("title_filter") or ""
            self._set_state("ocioso", f"Canais online, mas nenhum com '{flt}' no título. Aguardando…")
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
            self.sess["watched"] = self.sess.get("watched", 0) + WATCH_INTERVAL
            self.total_watched += WATCH_INTERVAL
        elif res == "erro":
            self.log.debug("Falha numa batida de visualização em %s.", self.current)

    def _mark_progress(self, key: tuple) -> None:
        s = self.sess
        if s.get("progress_key") is not None and key != s["progress_key"]:
            s["last_progress"] = self.now()
        elif s.get("progress_key") is None:
            # primeira leitura: só registra a referência
            pass
        s["progress_key"] = key
        s["progress_known"] = True

    def _check_drop(self, st: dict) -> None:
        cid = self.sess.get("channel_id")
        if not cid:
            return
        try:
            cd = self.client.current_drop(cid)
        except tw.GQLError as exc:
            self.log.debug("Drop atual indisponível: %s", exc)
            return
        if cd is not None and cd["channel_id"] and cd["channel_id"] != str(cid):
            cd = None  # sessão de outro canal: não conta
        if cd is None:
            # sessão vazia conta como leitura bem-sucedida, sem progresso
            self.sess["progress_known"] = True
            with self.lock:
                self.sess["drop"] = None
            return
        name, game = self.drop_names.get(cd["drop_id"], ("", cd["game"]))
        prev = self.sess.get("drop")
        with self.lock:
            self.sess["drop"] = {"id": cd["drop_id"], "name": name or "Drop", "game": game or cd["game"],
                                 "cur": cd["cur"], "req": cd["req"]}
        self._mark_progress(("drop", cd["drop_id"], cd["cur"]))
        if prev and prev.get("cur") != cd["cur"] and self.sess.get("mode") == "reserva":
            self.log.info("Progresso detectado no modo reserva.")
        if not name:
            self._t["inv"] = 0  # drop novo: busca nome no inventário
        if cd["req"] and cd["cur"] >= cd["req"] and st["auto_claim_drops"]:
            self._t["inv"] = self.now() + 5  # resgata logo

    def _check_stall(self, st: dict) -> None:
        s = self.sess
        if not s or not s.get("progress_known"):
            return
        idle = self.now() - s["last_progress"]
        if s["mode"] == "leve" and idle >= st["fallback_after_min"] * 60:
            s["mode"] = "reserva"
            s["playlist"] = None
            self.log.warning("Sem progresso há %d min no modo leve: ativando modo reserva "
                             "(baixa o stream na menor qualidade e descarta).", idle // 60)
        if idle >= st["skip_after_min"] * 60:
            until = self.now() + st["skip_hours"] * 3600
            self.log.warning("Sem progresso de drop em %s há %d min: pulando por %sh.",
                             self.current, idle // 60, st["skip_hours"])
            with self.lock:
                self.skipped[self.current] = until
            self._select_channel()

    def _update_watch_text(self) -> None:
        if not self.current:
            return
        info = self.channels.get(self.current, {})
        mode = "modo leve" if self.sess.get("mode") == "leve" else "modo reserva (160p)"
        game = f" — {info['game']}" if info.get("game") else ""
        self._set_state("assistindo", f"Assistindo {info.get('display', self.current)}{game} ({mode})")

    # ------------------------------------------------------------------ inventário / drops
    def _refresh_inventory(self, claim: bool) -> None:
        try:
            inv = self.client.inventory()
        except tw.GQLError as exc:
            self.log.warning("Não foi possível ler o inventário: %s", exc)
            return
        names = {}
        for c in inv:
            for d in c["drops"]:
                names[d["id"]] = (d["name"], c["game"])
        with self.lock:
            self.inventory = inv
            self.drop_names = names
            if self.sess.get("drop") and self.sess["drop"]["id"] in names:
                self.sess["drop"]["name"], self.sess["drop"]["game"] = names[self.sess["drop"]["id"]]
        # o inventário também serve como sinal de progresso
        signal = tuple(sorted((d["id"], d["cur"], d["claimed"]) for c in inv for d in c["drops"]))
        if self.current and self.sess:
            if self._inv_signal is not None and signal != self._inv_signal:
                self.sess["last_progress"] = self.now()
            self.sess["progress_known"] = True
        self._inv_signal = signal
        if claim:
            for c in inv:
                for d in c["drops"]:
                    if d["claimed"] or not d["req"] or d["cur"] < d["req"]:
                        continue
                    inst = d["instance_id"] or f"{self.user_id}#{c['id']}#{d['id']}"
                    if inst in self._claim_failures:
                        continue
                    try:
                        ok = self.client.claim_drop(inst)
                    except tw.GQLError as exc:
                        ok = False
                        self.log.warning("Erro ao resgatar drop: %s", exc)
                    if ok:
                        d["claimed"] = True
                        self.drops_claimed += 1
                        self.log.info("Drop resgatado: %s (%s)", d["name"], c["game"])
                    else:
                        self._claim_failures.add(inst)
                        self.log.warning("Não consegui resgatar '%s' (%s). Resgate manualmente em "
                                         "twitch.tv/drops/inventory.", d["name"], c["game"])

    # ------------------------------------------------------------------ pontos
    def _check_points(self) -> None:
        try:
            ctx = self.client.points_context(self.current)
        except tw.GQLError as exc:
            self.log.debug("Pontos indisponíveis: %s", exc)
            return
        with self.lock:
            self.points_balance = ctx.get("balance")
        if ctx.get("claim_id") and self.sess.get("channel_id"):
            try:
                if self.client.claim_points(self.sess["channel_id"], ctx["claim_id"]):
                    self.bonus_claimed += 1
                    self.log.info("Baú de pontos resgatado em %s.", self.current)
            except tw.GQLError as exc:
                self.log.warning("Erro ao resgatar baú de pontos: %s", exc)
