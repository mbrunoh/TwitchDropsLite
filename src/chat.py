"""Presença no chat da Twitch (somente leitura, nunca envia mensagens).

Sistemas de pontos de terceiros (como as Live Coins do RubinOT) costumam identificar quem
está assistindo pela lista de usuários conectados ao chat do canal. Esta classe mantém a
conta conectada (IRC via WebSocket) ao chat do canal que está sendo assistido.
"""
from __future__ import annotations

import logging
import threading
import time

IRC_URL = "wss://irc-ws.chat.twitch.tv:443"


class ChatPresence(threading.Thread):
    def __init__(self, login: str, token_getter, log: logging.Logger | None = None):
        super().__init__(daemon=True, name=f"chat-{login}")
        self.login = login.lower()
        self.token_getter = token_getter
        self.log = log or logging.getLogger(f"chat-{login}")
        self._want: str | None = None       # canal desejado
        self._joined: str | None = None     # canal em que estamos de fato
        self._lock = threading.Lock()
        self._stop = threading.Event()
        self._ws = None
        self.connected = False
        self.auth_failed = False

    # ------------------------------------------------------------ API
    def set_channel(self, channel: str | None) -> None:
        with self._lock:
            self._want = channel.lower() if channel else None

    @property
    def joined(self) -> str | None:
        return self._joined if self.connected else None

    def stop(self) -> None:
        self._stop.set()
        try:
            if self._ws:
                self._ws.close()
        except Exception:
            pass

    # ------------------------------------------------------------ loop
    def run(self) -> None:
        backoff = 5
        while not self._stop.is_set():
            if self._want is None:
                self._stop.wait(2)
                continue
            try:
                self._session()
                backoff = 5
            except Exception as exc:  # noqa: BLE001
                self.log.debug("Chat desconectado: %s", exc)
            self.connected = False
            self._joined = None
            if self.auth_failed:
                self.log.warning("O chat recusou o login desta conta. Tentando de novo em 10 min.")
                self._stop.wait(600)
                self.auth_failed = False
            else:
                self._stop.wait(backoff)
                backoff = min(backoff * 2, 120)

    def _session(self) -> None:
        import websocket  # websocket-client

        ws = websocket.create_connection(IRC_URL, timeout=15)
        self._ws = ws
        try:
            ws.send("CAP REQ :twitch.tv/membership")
            ws.send(f"PASS oauth:{self.token_getter()}")
            ws.send(f"NICK {self.login}")
            ws.settimeout(5)
            last_rx = time.time()
            last_ping = time.time()
            welcomed = False
            while not self._stop.is_set():
                # (re)entra/sai do canal conforme o desejado
                if welcomed:
                    with self._lock:
                        want = self._want
                    if want != self._joined:
                        if self._joined:
                            ws.send(f"PART #{self._joined}")
                            self.log.info("Saiu do chat de %s.", self._joined)
                            self._joined = None
                        if want:
                            ws.send(f"JOIN #{want}")
                            self._joined = want
                            self.log.info("Entrou no chat de %s.", want)
                        if want is None:
                            return  # nada para assistir: desconecta
                # keep-alive
                if time.time() - last_ping > 240:
                    ws.send("PING :tmi.twitch.tv")
                    last_ping = time.time()
                if time.time() - last_rx > 360:
                    raise ConnectionError("sem resposta do chat")
                try:
                    data = ws.recv()
                except websocket.WebSocketTimeoutException:
                    continue
                if not data:
                    raise ConnectionError("conexão fechada")
                last_rx = time.time()
                for line in str(data).split("\r\n"):
                    if not line:
                        continue
                    if line.startswith("PING"):
                        ws.send("PONG" + line[4:])
                    elif " 001 " in line:
                        welcomed = True
                        self.connected = True
                    elif "Login authentication failed" in line or "Improperly formatted auth" in line:
                        self.auth_failed = True
                        raise ConnectionError("autenticação do chat falhou")
                    elif " RECONNECT" in line:
                        raise ConnectionError("servidor pediu reconexão")
        finally:
            self._ws = None
            try:
                ws.close()
            except Exception:
                pass
