"""Twitch Drops Lite — ponto de entrada."""
from __future__ import annotations

import logging
import os
import queue
import socket
import subprocess
import sys
import tempfile
import threading
from logging.handlers import RotatingFileHandler

# garante que os módulos ao lado deste arquivo sejam encontrados
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

import autostart  # noqa: E402
import twitch_api as tw  # noqa: E402
from config import APP_TITLE, LOG_PATH, Config  # noqa: E402
from miner import Miner  # noqa: E402

INSTANCE_PORT = 47823  # porta local (127.0.0.1) usada para garantir uma única instância


class QueueLogHandler(logging.Handler):
    def __init__(self, q: queue.Queue):
        super().__init__()
        self.q = q

    def emit(self, record):
        try:
            self.q.put_nowait(self.format(record))
        except Exception:
            pass


def setup_logging(q: queue.Queue) -> None:
    fmt = logging.Formatter("[%(asctime)s] [%(name)s] %(message)s", "%d/%m %H:%M:%S")
    root = logging.getLogger()
    root.setLevel(logging.INFO)
    fh = RotatingFileHandler(LOG_PATH, maxBytes=1_000_000, backupCount=3, encoding="utf-8")
    fh.setFormatter(fmt)
    root.addHandler(fh)
    qh = QueueLogHandler(q)
    qh.setFormatter(logging.Formatter("[%(asctime)s] [%(name)s] %(message)s", "%H:%M:%S"))
    root.addHandler(qh)
    if sys.stderr is not None:
        sh = logging.StreamHandler()
        sh.setFormatter(fmt)
        root.addHandler(sh)
    for noisy in ("urllib3", "requests", "PIL"):
        logging.getLogger(noisy).setLevel(logging.WARNING)


class App:
    def __init__(self, start_hidden: bool):
        self.cmd: queue.Queue = queue.Queue()
        self.log_queue: queue.Queue = queue.Queue()
        setup_logging(self.log_queue)
        self.log = logging.getLogger("app")
        self.config = Config()
        self.paused = threading.Event()
        self.miners: dict[str, Miner] = {}
        self.tray = None
        self._tray_state = None
        try:
            autostart.set_enabled(self.config.settings["autostart"])
        except OSError as exc:
            self.log.warning("Não consegui configurar a inicialização automática: %s", exc)

        from gui import MainWindow
        no_accounts = not self.config.accounts
        self.window = MainWindow(self, start_hidden=start_hidden and not no_accounts)
        if no_accounts:
            self.window.show("contas")
        self._start_tray()
        for acc in self.config.accounts:
            if acc.get("enabled", True):
                self.start_miner(acc["user_id"])
        self.log.info("Twitch Drops Lite iniciado. %d conta(s), %d canal(is).",
                      len(self.config.accounts), len(self.config.channels))

    # ------------------------------------------------------------ mineradores
    def start_miner(self, uid: str) -> None:
        self.stop_miner(uid)
        m = Miner(self.config, uid, self.paused)
        self.miners[uid] = m
        m.start()

    def stop_miner(self, uid: str) -> None:
        m = self.miners.pop(uid, None)
        if m:
            m.stop()

    def snapshots(self) -> list[dict]:
        return [m.snapshot() for m in list(self.miners.values())]

    def skip_current(self, uid: str) -> None:
        if uid in self.miners:
            self.miners[uid].skip_current()

    def clear_skips(self) -> None:
        for m in self.miners.values():
            m.clear_skips()
        self.log.info("Pulos limpos.")

    def set_channels(self, channels: list[str]) -> None:
        self.config.set_channels(channels)
        for m in self.miners.values():
            m.poke()

    def set_boost(self, channel: str, on: bool) -> None:
        import time as _t
        hours = float(self.config.settings.get("boost_hours", 3))
        self.config.set_boost(channel, _t.time() + hours * 3600 if on else None)
        self.log.info("Boost manual %s em %s%s.", "ativado" if on else "removido", channel,
                      f" por {hours:g}h" if on else "")
        for m in self.miners.values():
            m.poke()

    def import_team(self, team: str = "rubinot") -> None:
        threading.Thread(target=self._import_team, args=(team,), daemon=True).start()

    def _import_team(self, team: str) -> None:
        client = next((m.client for m in self.miners.values() if m.client), None)
        if client is None:
            class _Anon(tw.TwitchClient):
                def _headers(self):
                    h = super()._headers()
                    h.pop("Authorization", None)
                    return h
            client = _Anon("", "", "0")
        try:
            members = client.team_members(team)
        except Exception as exc:
            self.log.warning("Não consegui ler o time %s: %s", team, exc)
            self.cmd.put(("toast", ("Não consegui ler o time da Twitch", "red")))
            return
        current = self.config.channels
        new = [m for m in members if m not in current]
        if new:
            self.set_channels(current + new)
        self.log.info("Time %s: %d membros, %d adicionados ao fim da lista.", team, len(members), len(new))
        self.cmd.put(("toast", (f"{len(new)} canal(is) do time adicionados" if new
                                else "Todos os canais do time já estão na lista", "green" if new else "muted")))

    def toggle_pause(self) -> None:
        if self.paused.is_set():
            self.paused.clear()
            self.log.info("Retomado.")
        else:
            self.paused.set()
            self.log.info("Pausado.")
        for m in self.miners.values():
            m.poke()

    def save_settings(self, **kw) -> None:
        self.config.update_settings(**kw)
        if "autostart" in kw:
            try:
                autostart.set_enabled(kw["autostart"])
            except OSError as exc:
                self.log.warning("Falha ao ajustar inicialização automática: %s", exc)

    # ------------------------------------------------------------ contas
    def toggle_account(self, uid: str) -> None:
        acc = self.config.get_account(uid)
        if not acc:
            return
        enabled = not acc.get("enabled", True)
        self.config.set_account_enabled(uid, enabled)
        if enabled:
            self.start_miner(uid)
        else:
            self.stop_miner(uid)

    def remove_account(self, uid: str) -> None:
        self.stop_miner(uid)
        self.config.remove_account(uid)

    def login_with_text(self, text: str) -> None:
        threading.Thread(target=self._finish_login, args=(text,), daemon=True).start()

    def login_embedded(self) -> None:
        threading.Thread(target=self._embedded_login_thread, daemon=True).start()

    def _embedded_login_thread(self) -> None:
        out = os.path.join(tempfile.gettempdir(), f"tdl_login_{os.getpid()}.txt")
        try:
            os.remove(out)
        except OSError:
            pass
        if getattr(sys, "frozen", False):
            cmd = [sys.executable, "--login", out]
        else:
            cmd = [sys.executable, os.path.abspath(__file__), "--login", out]
        try:
            flags = getattr(subprocess, "CREATE_NO_WINDOW", 0)
            subprocess.run(cmd, creationflags=flags, timeout=1800)
        except Exception as exc:
            self.cmd.put(("login_result", (False, f"Não consegui abrir a janela de login ({exc}). "
                                                  "Use a opção 2.")))
            return
        token = None
        try:
            with open(out, encoding="utf-8") as fh:
                token = fh.read().strip()
            os.remove(out)
        except OSError:
            pass
        if not token:
            self.cmd.put(("login_result", (False, "A janela de login foi fechada sem concluir. "
                                                  "Tente de novo ou use a opção 2.")))
            return
        self._finish_login(token)

    def _finish_login(self, text: str) -> None:
        token = tw.extract_token(text)
        if not token:
            self.cmd.put(("login_result", (False, "Não encontrei o token. Cole o endereço completo, "
                                                  "que contém '#access_token='.")))
            return
        try:
            info = tw.validate_token(token)
        except Exception as exc:
            self.cmd.put(("login_result", (False, f"Sem conexão com a Twitch: {exc}")))
            return
        if not info:
            self.cmd.put(("login_result", (False, "Token inválido ou expirado. Tente de novo.")))
            return
        if info.get("client_id") != tw.CLIENT_ID:
            self.cmd.put(("login_result", (False, "Esse token é de outro aplicativo. Use o link de "
                                                  "login gerado por este programa.")))
            return
        uid, login = str(info["user_id"]), info["login"]
        existing = self.config.get_account(uid)
        device_id = existing["device_id"] if existing else tw.new_device_id()
        self.config.upsert_account(login, uid, device_id, token, None)
        self.config.set_account_enabled(uid, True)
        self.start_miner(uid)
        self.log.info("Conta %s adicionada.", login)
        self.cmd.put(("login_result", (True, f"Conta '{login}' conectada!")))

    # ------------------------------------------------------------ bandeja
    def _start_tray(self) -> None:
        try:
            import pystray
            from icon import make_icon
        except Exception as exc:
            self.log.warning("Ícone da bandeja indisponível: %s", exc)
            return
        self._icons = {True: make_icon(64, True), False: make_icon(64, False)}
        menu = pystray.Menu(
            pystray.MenuItem("Abrir", lambda *_: self.cmd.put(("show", None)), default=True),
            pystray.MenuItem("Pausado", lambda *_: self.cmd.put(("pause", None)),
                             checked=lambda item: self.paused.is_set()),
            pystray.Menu.SEPARATOR,
            pystray.MenuItem("Sair", lambda *_: self.cmd.put(("quit", None))),
        )
        self.tray = pystray.Icon("TwitchDropsLite", self._icons[True], APP_TITLE, menu)
        self.tray.run_detached()

    def update_tray(self, snaps: list[dict]) -> None:
        if not self.tray:
            return
        if self.paused.is_set():
            title = f"{APP_TITLE} — pausado"
        else:
            parts = []
            for s in snaps:
                if s["channel"]:
                    d = s["drop"]
                    prog = f" {d['cur']}/{d['req']}m" if d and d.get("req") else ""
                    parts.append(f"{s['login']}: {s['channel']}{prog}")
                else:
                    parts.append(f"{s['login']}: ocioso")
            title = APP_TITLE + ("\n" + "\n".join(parts) if parts else "")
        active = not self.paused.is_set() and any(s["channel"] for s in snaps)
        state = (title[:127], active)
        if state != self._tray_state:
            self._tray_state = state
            try:
                self.tray.title = state[0]
                self.tray.icon = self._icons[active]
            except Exception:
                pass

    # ------------------------------------------------------------ ciclo de vida
    def run(self) -> None:
        self.window.run()

    def quit(self) -> None:
        self.log.info("Saindo…")
        for uid in list(self.miners):
            self.stop_miner(uid)
        if self.tray:
            try:
                self.tray.stop()
            except Exception:
                pass
        self.window.root.destroy()


def single_instance(app_cmd_queue_holder: dict) -> socket.socket | None:
    """Retorna o socket servidor se esta for a primeira instância; senão avisa a outra e retorna None."""
    srv = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
    try:
        srv.bind(("127.0.0.1", INSTANCE_PORT))
    except OSError:
        srv.close()
        try:
            with socket.create_connection(("127.0.0.1", INSTANCE_PORT), timeout=2) as c:
                c.sendall(b"show")
        except OSError:
            pass
        return None
    srv.listen(2)

    def serve():
        while True:
            try:
                conn, _ = srv.accept()
                with conn:
                    if conn.recv(16) == b"show" and "q" in app_cmd_queue_holder:
                        app_cmd_queue_holder["q"].put(("show", None))
            except OSError:
                return

    threading.Thread(target=serve, daemon=True).start()
    return srv


def main() -> None:
    args = sys.argv[1:]
    if args[:1] == ["--login"] and len(args) >= 2:
        from login_window import run_login
        run_login(args[1])
        return

    holder: dict = {}
    srv = single_instance(holder)
    if srv is None:
        return  # já estava aberto: a outra instância mostra a janela
    app = App(start_hidden="--minimized" in args)
    holder["q"] = app.cmd
    app.run()
    srv.close()
    os._exit(0)


if __name__ == "__main__":
    main()
