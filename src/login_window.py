"""Janela de login em processo separado."""
from __future__ import annotations

import os
import time

from twitch_api import LOGIN_URL, extract_token


def run_login(out_path: str) -> None:
    import webview

    win = webview.create_window("Login na Twitch — RubinOT Live Coins", LOGIN_URL,
                                width=520, height=780)

    def watcher():
        while True:
            time.sleep(0.4)
            url = ""
            try:
                url = win.get_current_url() or ""
            except Exception:
                pass
            if "access_token=" not in url:
                try:
                    url = win.evaluate_js("window.location.href") or ""
                except Exception:
                    pass
            token = extract_token(url) if "access_token=" in url else None
            if token:
                with open(out_path, "w", encoding="utf-8") as fh:
                    fh.write(token)
                try:
                    win.destroy()
                except Exception:
                    pass
                os._exit(0)

    webview.start(watcher, private_mode=True)
    os._exit(0)
