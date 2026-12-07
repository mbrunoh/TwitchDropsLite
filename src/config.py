"""Configuração persistente do RubinOT Live Coins.

Tudo fica em %APPDATA%\\TwitchDropsLite\\config.json.
Os tokens das contas são criptografados com o DPAPI do Windows
(só o seu usuário do Windows consegue descriptografar).
"""
from __future__ import annotations

import base64
import copy
import json
import os
import sys
import threading

APP_NAME = "TwitchDropsLite"
APP_TITLE = "RubinOT Live Coins"
APP_VERSION = "1.3.0"
REQUIRED_TITLE = "!rubinot"

DEFAULT_SETTINGS = {
    "autostart": True,             # iniciar junto com o Windows
    "auto_claim_points": True,     # resgatar o baú de pontos do canal
    "skip_hours": 4,               # por quantas horas o canal fica pulado
    "check_online_sec": 60,        # intervalo de checagem de canais online
    "join_chat": True,             # entrar no chat do canal (somente leitura) — usado por sistemas como o RubinOT
    "title_filter": "",            # filtro extra opcional para o título
    "watch_mode": "leve",          # "leve" (sem baixar vídeo) ou "reserva" (baixa 160p e descarta)
    "hide_tip": False,             # esconder o lembrete do painel
    "title_boost": True,           # priorizar lives com 2x/3x no título
    "boost_keywords": "",          # palavras no título que priorizam o canal
    "boost_hours": 3,              # duração do boost marcado manualmente
}


def data_dir() -> str:
    base = os.environ.get("APPDATA") or os.path.join(os.path.expanduser("~"), ".config")
    path = os.path.join(base, APP_NAME)
    os.makedirs(path, exist_ok=True)
    return path


CONFIG_PATH = os.path.join(data_dir(), "config.json")
LOG_PATH = os.path.join(data_dir(), "app.log")


# --------------------------------------------------------------------------- #
# Criptografia dos tokens (DPAPI no Windows)
# --------------------------------------------------------------------------- #
if sys.platform == "win32":
    import ctypes
    from ctypes import wintypes

    class _DATA_BLOB(ctypes.Structure):
        _fields_ = [("cbData", wintypes.DWORD), ("pbData", ctypes.POINTER(ctypes.c_char))]

    _crypt32 = ctypes.windll.crypt32
    _kernel32 = ctypes.windll.kernel32

    def _blob(data: bytes):
        buf = ctypes.create_string_buffer(data, len(data))
        return _DATA_BLOB(len(data), ctypes.cast(buf, ctypes.POINTER(ctypes.c_char))), buf

    def _dpapi(data: bytes, protect: bool) -> bytes:
        blob_in, _keep = _blob(data)
        blob_out = _DATA_BLOB()
        fn = _crypt32.CryptProtectData if protect else _crypt32.CryptUnprotectData
        if not fn(ctypes.byref(blob_in), None, None, None, None, 0, ctypes.byref(blob_out)):
            raise OSError("Falha no DPAPI")
        try:
            return ctypes.string_at(blob_out.pbData, blob_out.cbData)
        finally:
            _kernel32.LocalFree(blob_out.pbData)


def encrypt(text: str | None) -> str | None:
    if not text:
        return None
    raw = text.encode("utf-8")
    if sys.platform == "win32":
        try:
            return "dpapi:" + base64.b64encode(_dpapi(raw, True)).decode()
        except OSError:
            pass
    return "plain:" + base64.b64encode(raw).decode()


def decrypt(value: str | None) -> str | None:
    if not value:
        return None
    kind, _, payload = value.partition(":")
    data = base64.b64decode(payload)
    if kind == "dpapi":
        if sys.platform != "win32":
            return None
        try:
            return _dpapi(data, False).decode("utf-8")
        except OSError:
            return None
    return data.decode("utf-8")


# --------------------------------------------------------------------------- #
# Config
# --------------------------------------------------------------------------- #
class Config:
    def __init__(self, path: str = CONFIG_PATH):
        self.path = path
        self._lock = threading.RLock()
        self.data = {
            "channels": [],          # lista de logins em ordem de prioridade
            "accounts": [],          # [{login, user_id, device_id, token, refresh, enabled}]
            "settings": dict(DEFAULT_SETTINGS),
            "gql_hashes": {},        # sobrescrever hashes de GQL se a Twitch mudar algo
            "boosts": {},            # canal -> boost manual válido até (timestamp)
        }
        self.load()

    # ---- arquivo ----
    def load(self) -> None:
        with self._lock:
            if not os.path.exists(self.path):
                return
            try:
                with open(self.path, "r", encoding="utf-8") as fh:
                    loaded = json.load(fh)
            except (OSError, ValueError):
                # arquivo corrompido: guarda uma cópia e começa do zero
                try:
                    os.replace(self.path, self.path + ".corrompido")
                except OSError:
                    pass
                return
            for key in ("channels", "accounts", "gql_hashes", "boosts"):
                if key in loaded:
                    self.data[key] = loaded[key]
            settings = dict(DEFAULT_SETTINGS)
            settings.update(loaded.get("settings", {}))
            migrated = False
            for key in ("auto_claim_drops", "fallback_after_min", "skip_after_min", "stall_skip"):
                if key in settings:
                    del settings[key]
                    migrated = True
            self.data["settings"] = settings
            old_hashes = {"CurrentDrop", "Inventory", "ClaimDrop"}
            hashes = self.data["gql_hashes"]
            clean_hashes = {key: value for key, value in hashes.items() if key not in old_hashes}
            migrated = migrated or clean_hashes != hashes
            self.data["gql_hashes"] = clean_hashes
            if migrated:
                self.save()

    def save(self) -> None:
        with self._lock:
            tmp = self.path + ".tmp"
            with open(tmp, "w", encoding="utf-8") as fh:
                json.dump(self.data, fh, indent=2, ensure_ascii=False)
            os.replace(tmp, self.path)

    # ---- canais ----
    @property
    def channels(self) -> list[str]:
        with self._lock:
            return list(self.data["channels"])

    def set_channels(self, channels: list[str]) -> None:
        clean: list[str] = []
        for ch in channels:
            ch = normalize_channel(ch)
            if ch and ch not in clean:
                clean.append(ch)
        with self._lock:
            self.data["channels"] = clean
            self.save()

    # ---- boosts manuais ----
    @property
    def boosts(self) -> dict[str, float]:
        import time as _t
        now = _t.time()
        with self._lock:
            return {k: v for k, v in self.data.get("boosts", {}).items() if v > now}

    def set_boost(self, channel: str, until: float | None) -> None:
        with self._lock:
            b = self.data.setdefault("boosts", {})
            if until:
                b[channel] = until
            else:
                b.pop(channel, None)
            self.save()

    # ---- settings ----
    @property
    def settings(self) -> dict:
        with self._lock:
            return dict(self.data["settings"])

    def update_settings(self, **kwargs) -> None:
        with self._lock:
            self.data["settings"].update(kwargs)
            self.save()

    @property
    def gql_hashes(self) -> dict:
        with self._lock:
            return dict(self.data.get("gql_hashes", {}))

    # ---- contas ----
    @property
    def accounts(self) -> list[dict]:
        with self._lock:
            return copy.deepcopy(self.data["accounts"])

    def get_account(self, user_id: str) -> dict | None:
        with self._lock:
            for acc in self.data["accounts"]:
                if acc["user_id"] == user_id:
                    return copy.deepcopy(acc)
        return None

    def upsert_account(self, login: str, user_id: str, device_id: str,
                       token: str, refresh: str | None) -> None:
        with self._lock:
            acc = None
            for a in self.data["accounts"]:
                if a["user_id"] == user_id:
                    acc = a
                    break
            if acc is None:
                acc = {"user_id": user_id, "enabled": True}
                self.data["accounts"].append(acc)
            acc.update(login=login, device_id=device_id,
                       token=encrypt(token), refresh=encrypt(refresh))
            self.save()

    def update_tokens(self, user_id: str, token: str, refresh: str | None) -> None:
        with self._lock:
            for a in self.data["accounts"]:
                if a["user_id"] == user_id:
                    a["token"] = encrypt(token)
                    if refresh:
                        a["refresh"] = encrypt(refresh)
            self.save()

    def set_account_enabled(self, user_id: str, enabled: bool) -> None:
        with self._lock:
            for a in self.data["accounts"]:
                if a["user_id"] == user_id:
                    a["enabled"] = enabled
            self.save()

    def remove_account(self, user_id: str) -> None:
        with self._lock:
            self.data["accounts"] = [a for a in self.data["accounts"] if a["user_id"] != user_id]
            self.save()


def normalize_channel(text: str) -> str:
    """Aceita 'gaules', '@gaules' ou 'https://www.twitch.tv/gaules'."""
    text = (text or "").strip().lower()
    if "twitch.tv/" in text:
        text = text.split("twitch.tv/", 1)[1]
    text = text.lstrip("@").split("/")[0].split("?")[0].strip()
    return "".join(c for c in text if c.isalnum() or c == "_")
