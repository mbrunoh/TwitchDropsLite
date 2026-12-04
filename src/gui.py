"""Interface (tema escuro) feita com customtkinter."""
from __future__ import annotations

import logging
import os
import sys
import time
import tkinter as tk
import webbrowser
from tkinter import messagebox
from typing import TYPE_CHECKING

import customtkinter as ctk

from config import APP_TITLE, APP_VERSION, data_dir, normalize_channel
from miner import title_boost
from twitch_api import LOGIN_URL

if TYPE_CHECKING:
    from main import App

log = logging.getLogger("gui")

# ----------------------------------------------------------------------------- paleta
BG = "#0D0F13"
SIDEBAR = "#111419"
CARD = "#161A21"
CARD2 = "#1C212A"
CARD3 = "#232935"
BORDER = "#242A35"
TEXT = "#E8EBF1"
MUTED = "#8C95A8"
FAINT = "#5A6274"
ACCENT = "#7C6CFF"
ACCENT_H = "#6B5AF2"
SKY = "#38BDF8"
GREEN = "#34D399"
AMBER = "#FBBF24"
RED = "#F87171"

FAMILY = "Segoe UI" if sys.platform == "win32" else "DejaVu Sans"
MONO = "Cascadia Mono" if sys.platform == "win32" else "DejaVu Sans Mono"


def F(size: int = 13, bold: bool = False) -> ctk.CTkFont:
    return ctk.CTkFont(family=FAMILY, size=size, weight="bold" if bold else "normal")


def blend(c1: str, c2: str, t: float) -> str:
    a = [int(c1[i:i + 2], 16) for i in (1, 3, 5)]
    b = [int(c2[i:i + 2], 16) for i in (1, 3, 5)]
    return "#" + "".join(f"{int(x + (y - x) * t):02x}" for x, y in zip(a, b))


def tint(color: str, base: str = CARD, t: float = 0.18) -> str:
    return blend(base, color, t)


def fmt_dur(sec: int) -> str:
    m = int(sec) // 60
    if m < 60:
        return f"{m} min"
    return f"{m // 60}h {m % 60:02d}m"


def setw(w, **kw) -> None:
    """configure() só quando algo mudou (evita piscar)."""
    last = getattr(w, "_last_kw", {})
    diff = {k: v for k, v in kw.items() if last.get(k) != v}
    if diff:
        w.configure(**diff)
        last.update(diff)
        w._last_kw = last


def short(text: str, n: int) -> str:
    text = (text or "").strip()
    return text if len(text) <= n else text[: n - 1] + "…"


# ----------------------------------------------------------------------------- componentes
def card(parent, **kw) -> ctk.CTkFrame:
    opts = dict(fg_color=CARD, corner_radius=14, border_width=1, border_color=BORDER)
    opts.update(kw)
    return ctk.CTkFrame(parent, **opts)


def pill(parent, text: str = "", color: str = MUTED, base: str = CARD) -> ctk.CTkLabel:
    return ctk.CTkLabel(parent, text=text, font=F(11, True), text_color=color,
                        fg_color=tint(color, base), corner_radius=8, height=22, padx=9)


def set_pill(p: ctk.CTkLabel, text: str, color: str, base: str = CARD) -> None:
    setw(p, text=text, text_color=color, fg_color=tint(color, base))


def ghost_button(parent, text, command, width=110, color=TEXT, **kw) -> ctk.CTkButton:
    return ctk.CTkButton(parent, text=text, command=command, width=width, height=32, corner_radius=9,
                         fg_color="transparent", hover_color=CARD3, border_width=1, border_color=BORDER,
                         text_color=color, font=F(12, True), **kw)


def accent_button(parent, text, command, width=120, **kw) -> ctk.CTkButton:
    return ctk.CTkButton(parent, text=text, command=command, width=width, height=34, corner_radius=9,
                         fg_color=ACCENT, hover_color=ACCENT_H, text_color="white", font=F(12, True), **kw)


def switch(parent, command) -> ctk.CTkSwitch:
    return ctk.CTkSwitch(parent, text="", command=command, width=46, switch_width=42, switch_height=22,
                         fg_color=CARD3, progress_color=ACCENT, button_color="#F2F3F7",
                         button_hover_color="#FFFFFF")


def entry(parent, width=200, placeholder="") -> ctk.CTkEntry:
    return ctk.CTkEntry(parent, width=width, height=36, corner_radius=9, fg_color=CARD2,
                        border_color=BORDER, border_width=1, text_color=TEXT,
                        placeholder_text=placeholder, placeholder_text_color=FAINT, font=F(13))


def page_header(parent, title: str, subtitle: str) -> ctk.CTkFrame:
    h = ctk.CTkFrame(parent, fg_color="transparent")
    ctk.CTkLabel(h, text=title, font=F(24, True), text_color=TEXT, anchor="w").pack(anchor="w")
    ctk.CTkLabel(h, text=subtitle, font=F(13), text_color=MUTED, anchor="w").pack(anchor="w", pady=(0, 2))
    return h


def avatar(parent, name: str, size: int = 44, base: str = CARD) -> ctk.CTkLabel:
    return ctk.CTkLabel(parent, text=(name[:1] or "?").upper(), width=size, height=size,
                        corner_radius=size // 2, fg_color=tint(ACCENT, base, 0.35),
                        text_color="white", font=F(size // 2 - 2, True))


# ============================================================================= janela
class MainWindow:
    PAGES = ("painel", "canais", "contas", "config", "log")

    def __init__(self, app: "App", start_hidden: bool):
        self.app = app
        ctk.set_appearance_mode("dark")
        self.root = ctk.CTk(fg_color=BG)
        self.root.title(APP_TITLE)
        self.root.geometry("1040x700")
        self.root.minsize(940, 620)
        self.root.protocol("WM_DELETE_WINDOW", self.hide)
        self._set_icon()

        self.root.grid_columnconfigure(1, weight=1)
        self.root.grid_rowconfigure(0, weight=1)
        self._build_sidebar()
        self.content = ctk.CTkFrame(self.root, fg_color=BG, corner_radius=0)
        self.content.grid(row=0, column=1, sticky="nsew")
        self.content.grid_rowconfigure(0, weight=1)
        self.content.grid_columnconfigure(0, weight=1)

        self.pages: dict[str, ctk.CTkFrame] = {}
        self._build_painel()
        self._build_canais()
        self._build_contas()
        self._build_config()
        self._build_log()
        self.current_page = ""
        self.select("painel")

        self._toast_lbl = None
        self._login_win = None
        if start_hidden:
            self.root.withdraw()
        self.root.after(300, self._poll_commands)
        self.root.after(400, self.refresh)

    def _set_icon(self):
        try:
            from icon import make_icon, save_ico
            if sys.platform == "win32":
                ico = os.path.join(data_dir(), "icon.ico")
                if not os.path.exists(ico):
                    save_ico(ico)
                self.root.iconbitmap(ico)
            else:
                from PIL import ImageTk
                self._icon_img = ImageTk.PhotoImage(make_icon(64))
                self.root.iconphoto(True, self._icon_img)
        except Exception:
            log.debug("ícone", exc_info=True)

    # ------------------------------------------------------------------ janela
    def show(self, tab: str | None = None):
        self.root.deiconify()
        self.root.state("normal")
        self.root.lift()
        self.root.attributes("-topmost", True)
        self.root.after(200, lambda: self.root.attributes("-topmost", False))
        self.root.focus_force()
        if tab:
            self.select({"status": "painel", "canais": "canais", "contas": "contas"}.get(tab, tab))

    def hide(self):
        self.root.withdraw()

    def run(self):
        self.root.mainloop()

    def toast(self, text: str, color: str = GREEN):
        if self._toast_lbl is not None:
            self._toast_lbl.destroy()
        lbl = ctk.CTkLabel(self.root, text=text, font=F(12, True), text_color=BG, fg_color=color,
                           corner_radius=10, height=34, padx=16)
        lbl.place(relx=1.0, rely=1.0, x=-24, y=-24, anchor="se")
        self._toast_lbl = lbl
        self.root.after(2200, lambda: lbl.destroy() if lbl.winfo_exists() else None)

    def _poll_commands(self):
        while True:
            try:
                cmd, arg = self.app.cmd.get_nowait()
            except Exception:
                break
            if cmd == "show":
                self.show(arg)
            elif cmd == "pause":
                self.app.toggle_pause()
            elif cmd == "quit":
                self.app.quit()
                return
            elif cmd == "login_result":
                self._on_login_result(*arg)
            elif cmd == "toast":
                text, color = arg
                self.toast(text, {"red": RED, "muted": MUTED}.get(color, GREEN))
        self._drain_log()
        self.root.after(250, self._poll_commands)

    # ================================================================== sidebar
    def _build_sidebar(self):
        sb = ctk.CTkFrame(self.root, fg_color=SIDEBAR, corner_radius=0, width=232)
        sb.grid(row=0, column=0, sticky="nsw")
        sb.grid_propagate(False)
        sb.grid_columnconfigure(0, weight=1)
        sb.grid_rowconfigure(2, weight=1)

        brand = ctk.CTkFrame(sb, fg_color="transparent")
        brand.grid(row=0, column=0, sticky="we", padx=20, pady=(24, 26))
        try:
            from icon import make_icon
            img = ctk.CTkImage(dark_image=make_icon(80), light_image=make_icon(80), size=(38, 38))
            ctk.CTkLabel(brand, image=img, text="").pack(side="left")
        except Exception:
            pass
        names = ctk.CTkFrame(brand, fg_color="transparent")
        names.pack(side="left", padx=(10, 0))
        ctk.CTkLabel(names, text="Drops Lite", font=F(17, True), text_color=TEXT, height=20,
                     anchor="w").pack(anchor="w")
        ctk.CTkLabel(names, text="farm de Live Coins", font=F(11), text_color=MUTED, height=16,
                     anchor="w").pack(anchor="w")

        nav = ctk.CTkFrame(sb, fg_color="transparent")
        nav.grid(row=1, column=0, sticky="we", padx=12)
        nav.grid_columnconfigure(0, weight=1)
        self.nav_btns: dict[str, tuple[ctk.CTkButton, ctk.CTkFrame]] = {}
        items = (("painel", "◉   Painel"), ("canais", "☰   Canais"), ("contas", "◎   Contas"),
                 ("config", "⚙   Configurações"), ("log", "▤   Log"))
        for i, (key, label) in enumerate(items):
            row = ctk.CTkFrame(nav, fg_color="transparent")
            row.grid(row=i, column=0, sticky="we", pady=2)
            row.grid_columnconfigure(1, weight=1)
            bar = ctk.CTkFrame(row, width=4, height=24, corner_radius=2, fg_color="transparent")
            bar.grid(row=0, column=0, padx=(0, 6))
            b = ctk.CTkButton(row, text=label, anchor="w", height=40, corner_radius=10,
                              fg_color="transparent", hover_color=CARD2, text_color=MUTED,
                              font=F(13, True), command=lambda k=key: self.select(k))
            b.grid(row=0, column=1, sticky="we")
            self.nav_btns[key] = (b, bar)

        # status global + pausar
        box = ctk.CTkFrame(sb, fg_color=CARD, corner_radius=14, border_width=1, border_color=BORDER)
        box.grid(row=3, column=0, sticky="we", padx=16, pady=(0, 10))
        top = ctk.CTkFrame(box, fg_color="transparent")
        top.pack(fill="x", padx=14, pady=(12, 0))
        self.sb_dot = ctk.CTkLabel(top, text="●", font=F(14), text_color=FAINT, width=14)
        self.sb_dot.pack(side="left")
        self.sb_state = ctk.CTkLabel(top, text="Iniciando…", font=F(13, True), text_color=TEXT)
        self.sb_state.pack(side="left", padx=(6, 0))
        self.sb_sub = ctk.CTkLabel(box, text="", font=F(11), text_color=MUTED, anchor="w",
                                   justify="left", wraplength=180)
        self.sb_sub.pack(fill="x", padx=14, pady=(2, 8))
        self.pause_btn = ctk.CTkButton(box, text="Pausar", height=34, corner_radius=9, font=F(12, True),
                                       fg_color=CARD3, hover_color=BORDER, text_color=TEXT,
                                       command=self.app.toggle_pause)
        self.pause_btn.pack(fill="x", padx=14, pady=(0, 14))
        ctk.CTkLabel(sb, text=f"v{APP_VERSION}", font=F(10), text_color=FAINT).grid(row=4, column=0, pady=(0, 12))

    def select(self, key: str):
        if key == self.current_page:
            return
        self.current_page = key
        for k, (b, bar) in self.nav_btns.items():
            on = k == key
            b.configure(fg_color=CARD2 if on else "transparent", text_color=TEXT if on else MUTED)
            bar.configure(fg_color=ACCENT if on else "transparent")
        self.pages[key].tkraise()
        self.refresh(once=True)

    def _page(self, key: str, scroll: bool = True) -> ctk.CTkFrame:
        outer = ctk.CTkFrame(self.content, fg_color=BG, corner_radius=0)
        outer.grid(row=0, column=0, sticky="nsew")
        self.pages[key] = outer
        if scroll:
            inner = ctk.CTkScrollableFrame(outer, fg_color=BG, corner_radius=0,
                                           scrollbar_button_color=CARD3, scrollbar_button_hover_color=BORDER)
            inner.pack(fill="both", expand=True, padx=(28, 12), pady=(24, 12))
            inner.grid_columnconfigure(0, weight=1)
            return inner
        inner = ctk.CTkFrame(outer, fg_color=BG)
        inner.pack(fill="both", expand=True, padx=28, pady=(24, 20))
        return inner

    # ================================================================== painel
    def _build_painel(self):
        p = self._page("painel")
        page_header(p, "Painel", "O que está sendo assistido agora").grid(row=0, column=0, sticky="we", padx=(0, 16))

        # lembrete
        self.tip = card(p, fg_color=tint(AMBER, BG, 0.08), border_color=tint(AMBER, BG, 0.30))
        self.tip.grid_columnconfigure(1, weight=1)
        ctk.CTkLabel(self.tip, text="!", width=26, height=26, corner_radius=13, fg_color=AMBER,
                     text_color=BG, font=F(13, True)).grid(row=0, column=0, rowspan=2, padx=(16, 12), pady=14)
        ctk.CTkLabel(self.tip, text="Para as Live Coins contarem", font=F(13, True), text_color=TEXT,
                     anchor="w").grid(row=0, column=1, sticky="w", pady=(12, 0))
        ctk.CTkLabel(self.tip, anchor="w", justify="left", font=F(12), text_color=MUTED,
                     text="Personagem online no jogo  ·  Twitch vinculada à conta do RubinOT  ·  "
                          "\"!rubinot\" no título da live").grid(row=1, column=1, sticky="w", pady=(0, 12))
        ctk.CTkButton(self.tip, text="✕", width=30, height=30, corner_radius=8, fg_color="transparent",
                      hover_color=tint(AMBER, BG, 0.18), text_color=MUTED, font=F(13),
                      command=self._hide_tip).grid(row=0, column=2, rowspan=2, padx=10)
        if not self.app.config.settings.get("hide_tip"):
            self.tip.grid(row=1, column=0, sticky="we", pady=(16, 0), padx=(0, 16))

        # métricas
        stats = ctk.CTkFrame(p, fg_color="transparent")
        stats.grid(row=2, column=0, sticky="we", pady=(16, 0), padx=(0, 16))
        self.stats = {}
        defs = (("watch", "ASSISTINDO", ACCENT), ("time", "TEMPO ASSISTIDO", SKY),
                ("coins", "LIVE COINS (EST.)", AMBER), ("bonus", "BAÚS DE PONTOS", GREEN))
        for i, (key, label, color) in enumerate(defs):
            stats.grid_columnconfigure(i, weight=1, uniform="s")
            c = card(stats)
            c.grid(row=0, column=i, sticky="nsew", padx=(0 if i == 0 else 6, 0 if i == 3 else 6))
            ctk.CTkFrame(c, height=3, width=34, corner_radius=2, fg_color=color).pack(anchor="w", padx=16, pady=(14, 0))
            ctk.CTkLabel(c, text=label, font=F(10, True), text_color=MUTED, anchor="w").pack(anchor="w", padx=16, pady=(8, 0))
            v = ctk.CTkLabel(c, text="—", font=F(22, True), text_color=TEXT, anchor="w")
            v.pack(anchor="w", padx=16)
            sub = ctk.CTkLabel(c, text="", font=F(11), text_color=FAINT, anchor="w")
            sub.pack(anchor="w", padx=16, pady=(0, 14))
            self.stats[key] = (v, sub)

        ctk.CTkLabel(p, text="Contas", font=F(15, True), text_color=TEXT, anchor="w").grid(
            row=3, column=0, sticky="w", pady=(24, 8))
        self.acc_cards_box = ctk.CTkFrame(p, fg_color="transparent")
        self.acc_cards_box.grid(row=4, column=0, sticky="we", padx=(0, 16))
        self.acc_cards_box.grid_columnconfigure(0, weight=1)
        self.acc_cards: dict[str, dict] = {}
        self.empty_acc = card(self.acc_cards_box)
        ctk.CTkLabel(self.empty_acc, text="Nenhuma conta conectada", font=F(15, True),
                     text_color=TEXT).pack(pady=(26, 2))
        ctk.CTkLabel(self.empty_acc, text="Conecte sua conta da Twitch para começar a farmar.",
                     font=F(12), text_color=MUTED).pack()
        accent_button(self.empty_acc, "Conectar conta", self._open_login, width=160).pack(pady=(14, 26))

    def _hide_tip(self):
        self.tip.grid_remove()
        self.app.save_settings(hide_tip=True)

    def _acc_card(self, uid: str, login: str) -> dict:
        if uid in self.acc_cards:
            return self.acc_cards[uid]
        c = card(self.acc_cards_box)
        c.grid(row=len(self.acc_cards), column=0, sticky="we", pady=(0, 12))
        c.grid_columnconfigure(1, weight=1)
        w = {"card": c}
        avatar(c, login).grid(row=0, column=0, padx=(18, 12), pady=(16, 10))
        head = ctk.CTkFrame(c, fg_color="transparent")
        head.grid(row=0, column=1, sticky="w", pady=(16, 10))
        ctk.CTkLabel(head, text=login, font=F(15, True), text_color=TEXT, anchor="w", height=20).pack(anchor="w")
        w["sub"] = ctk.CTkLabel(head, text="", font=F(12), text_color=MUTED, anchor="w", height=18)
        w["sub"].pack(anchor="w")
        w["pill"] = pill(c, "…")
        w["pill"].grid(row=0, column=2, padx=18, pady=(16, 10), sticky="e")

        inner = ctk.CTkFrame(c, fg_color=CARD2, corner_radius=12)
        inner.grid(row=1, column=0, columnspan=3, sticky="we", padx=18, pady=(0, 16))
        inner.grid_columnconfigure(0, weight=1)
        w["inner"] = inner
        w["ch"] = ctk.CTkLabel(inner, text="", font=F(15, True), text_color=TEXT, anchor="w")
        w["ch"].grid(row=0, column=0, sticky="w", padx=16, pady=(12, 0))
        w["title"] = ctk.CTkLabel(inner, text="", font=F(12), text_color=MUTED, anchor="w")
        w["title"].grid(row=1, column=0, sticky="w", padx=16, pady=(0, 12))
        chips = ctk.CTkFrame(inner, fg_color="transparent")
        chips.grid(row=2, column=0, sticky="w", padx=14, pady=(0, 12))
        w["chips"] = chips
        w["chat"] = pill(chips, "", base=CARD2)
        w["mode"] = pill(chips, "", base=CARD2)
        w["pts"] = pill(chips, "", base=CARD2)
        w["boostchip"] = pill(chips, "", base=CARD2)
        for x in (w["chat"], w["mode"], w["pts"], w["boostchip"]):
            x.pack(side="left", padx=(0, 6))
        w["skip"] = ghost_button(inner, "Pular canal", lambda u=uid: self._skip(u), width=110)
        w["skip"].grid(row=0, column=1, rowspan=3, padx=16)

        prog = ctk.CTkFrame(c, fg_color="transparent")
        prog.grid(row=2, column=0, columnspan=3, sticky="we", padx=18, pady=(0, 16))
        prog.grid_columnconfigure(0, weight=1)
        w["prog"] = prog
        w["prog_lbl"] = ctk.CTkLabel(prog, text="Próximo bloco de 5 min", font=F(11), text_color=MUTED, anchor="w", height=16)
        w["prog_lbl"].grid(row=0, column=0, sticky="w")
        w["prog_val"] = ctk.CTkLabel(prog, text="", font=F(11, True), text_color=TEXT, anchor="e", height=16)
        w["prog_val"].grid(row=0, column=1, sticky="e")
        w["bar"] = ctk.CTkProgressBar(prog, height=8, corner_radius=4, fg_color=CARD3, progress_color=ACCENT)
        w["bar"].grid(row=1, column=0, columnspan=2, sticky="we", pady=(6, 0))
        w["bar"].set(0)
        self.acc_cards[uid] = w
        return w

    def _skip(self, uid: str):
        self.app.skip_current(uid)
        self.toast("Canal pulado")

    def _refresh_painel(self, snaps: list[dict]):
        ids = {s["user_id"] for s in snaps}
        for uid in list(self.acc_cards):
            if uid not in ids:
                self.acc_cards.pop(uid)["card"].destroy()
        if snaps:
            self.empty_acc.grid_forget()
        else:
            self.empty_acc.grid(row=0, column=0, sticky="we")

        watching = [s for s in snaps if s["channel"] and not s["paused"]]
        v, sub = self.stats["watch"]
        if watching:
            info = watching[0]["channel_info"]
            setw(v, text=short(info.get("display") or watching[0]["channel"], 16))
            extra = f"  +{len(watching) - 1} conta(s)" if len(watching) > 1 else ""
            setw(sub, text=short(info.get("game") or "", 26) + extra)
        else:
            setw(v, text="—")
            setw(sub, text="pausado" if self.app.paused.is_set() else "nenhum canal elegível")
        total = sum(s["total_sec"] for s in snaps)
        v, sub = self.stats["time"]
        setw(v, text=fmt_dur(total) if snaps else "—")
        setw(sub, text="desde que o app abriu")
        v, sub = self.stats["coins"]
        setw(v, text=f"{sum((s['total_sec'] // 300) * 10 for s in snaps):,}".replace(",", "."))
        setw(sub, text="10 a cada 5 min")
        v, sub = self.stats["bonus"]
        setw(v, text=str(sum(s["bonus_claimed"] for s in snaps)))
        pts = [s["points"] for s in snaps if isinstance(s["points"], int)]
        setw(sub, text=f"saldo: {pts[0]:,} pts".replace(",", ".") if pts else "automático")

        for s in snaps:
            w = self._acc_card(s["user_id"], s["login"])
            state = s["state"]
            if s["paused"]:
                set_pill(w["pill"], "PAUSADO", MUTED)
            elif state == "assistindo":
                set_pill(w["pill"], "● AO VIVO", GREEN)
            elif state in ("auth", "erro"):
                set_pill(w["pill"], "ATENÇÃO", RED)
            else:
                set_pill(w["pill"], "AGUARDANDO", AMBER)
            if s["channel"] and not s["paused"]:
                info = s["channel_info"]
                setw(w["sub"], text=f"assistindo há {fmt_dur(s['watched_sec'])}")
                game = f"   ·   {info['game']}" if info.get("game") else ""
                setw(w["ch"], text=f"▶  {info.get('display', s['channel'])}{game}")
                setw(w["title"], text=short(info.get("title", ""), 90))
                chat = {"conectado": ("CHAT ✓", GREEN), "conectando": ("CHAT …", AMBER),
                        "recusado": ("CHAT RECUSADO", RED), "desligado": ("CHAT DESLIGADO", MUTED)
                        }.get(s["chat"], ("CHAT —", MUTED))
                set_pill(w["chat"], chat[0], chat[1], CARD2)
                leve = s["mode"] != "reserva"
                set_pill(w["mode"], "MODO LEVE" if leve else "MODO RESERVA 160p", SKY if leve else AMBER, CARD2)
                pts_txt = f"{s['points']:,} PONTOS".replace(",", ".") if isinstance(s["points"], int) else "PONTOS —"
                set_pill(w["pts"], pts_txt, ACCENT, CARD2)
                tb = title_boost(info.get("title", "")) if self.app.config.settings.get("title_boost", True) else 0
                if s["channel"] in self.app.config.boosts:
                    set_pill(w["boostchip"], "⚡ BOOST MANUAL", AMBER, CARD2)
                    w["boostchip"].pack(side="left", padx=(0, 6))
                elif tb:
                    set_pill(w["boostchip"], f"POSSÍVEL {tb}X", AMBER, CARD2)
                    w["boostchip"].pack(side="left", padx=(0, 6))
                else:
                    w["boostchip"].pack_forget()
                w["chips"].grid()
                w["skip"].grid()
                w["prog"].grid()
                done = s["watched_sec"] % 300
                rem = 300 - done
                w["bar"].set(done / 300)
                setw(w["prog_val"], text=f"faltam {rem // 60}:{rem % 60:02d}")
            else:
                setw(w["sub"], text="")
                setw(w["ch"], text="Pausado" if s["paused"] else "Nada para assistir agora")
                setw(w["title"], text=s["text"] if not s["paused"] else "Clique em Retomar na barra lateral.")
                w["chips"].grid_remove()
                w["skip"].grid_remove()
                w["prog"].grid_remove()

    # ================================================================== canais
    def _build_canais(self):
        outer = ctk.CTkFrame(self.content, fg_color=BG, corner_radius=0)
        outer.grid(row=0, column=0, sticky="nsew")
        self.pages["canais"] = outer
        p = ctk.CTkFrame(outer, fg_color=BG)
        p.pack(fill="both", expand=True, padx=28, pady=(24, 20))
        p.grid_columnconfigure(0, weight=1)
        p.grid_rowconfigure(3, weight=1)
        page_header(p, "Canais", "A ordem é a prioridade: cada conta assiste o primeiro canal elegível da lista"
                    ).grid(row=0, column=0, sticky="we")

        bar = card(p)
        bar.grid(row=1, column=0, sticky="we", pady=(16, 0))
        bar.grid_columnconfigure(0, weight=1)
        self.ch_entry = entry(bar, placeholder="Canal ou link da Twitch")
        self.ch_entry.grid(row=0, column=0, sticky="we", padx=(14, 8), pady=14)
        self.ch_entry.bind("<Return>", lambda e: self._add_channel())
        accent_button(bar, "+  Adicionar", self._add_channel, width=120).grid(row=0, column=1, padx=(0, 8))
        ghost_button(bar, "Importar time RubinOT", self._import_team, width=180).grid(row=0, column=2, padx=(0, 8))
        ghost_button(bar, "Limpar pulos", self._clear_skips, width=120).grid(row=0, column=3, padx=(0, 14))

        self.filter_lbl = ctk.CTkLabel(p, text="", font=F(12), text_color=MUTED, anchor="w")
        self.filter_lbl.grid(row=2, column=0, sticky="w", pady=(12, 6))

        self.ch_list = ctk.CTkScrollableFrame(p, fg_color="transparent", corner_radius=0,
                                              scrollbar_button_color=CARD3, scrollbar_button_hover_color=BORDER)
        self.ch_list.grid(row=3, column=0, sticky="nsew")
        self.ch_list.grid_columnconfigure(0, weight=1)
        self.ch_rows: dict[str, dict] = {}
        self.ch_order: list[str] = []
        self._drag: dict = {}
        self.ch_empty = ctk.CTkLabel(self.ch_list, text="Nenhum canal ainda. Adicione o primeiro acima.",
                                     font=F(13), text_color=MUTED)
        self._sync_channel_rows()

    def _ch_row(self, ch: str) -> dict:
        r = card(self.ch_list, corner_radius=12)
        r.grid_columnconfigure(3, weight=1)
        w = {"frame": r}
        handle = ctk.CTkLabel(r, text="⋮⋮", font=F(14, True), text_color=FAINT, width=22, cursor="fleur")
        handle.grid(row=0, column=0, rowspan=2, padx=(12, 4), pady=12)
        handle.bind("<ButtonPress-1>", lambda e, c=ch: self._drag_start(c))
        handle.bind("<B1-Motion>", self._drag_motion)
        handle.bind("<ButtonRelease-1>", self._drag_end)
        w["num"] = ctk.CTkLabel(r, text="", width=28, height=28, corner_radius=14, fg_color=CARD3,
                                text_color=TEXT, font=F(12, True))
        w["num"].grid(row=0, column=1, rowspan=2, padx=(2, 10))
        w["dot"] = ctk.CTkLabel(r, text="●", font=F(14), text_color=FAINT, width=14)
        w["dot"].grid(row=0, column=2, rowspan=2, padx=(0, 10))
        ctk.CTkLabel(r, text=ch, font=F(14, True), text_color=TEXT, anchor="w", height=20).grid(
            row=0, column=3, sticky="sw", pady=(10, 0))
        w["sub"] = ctk.CTkLabel(r, text="", font=F(12), text_color=MUTED, anchor="w", height=18)
        w["sub"].grid(row=1, column=3, sticky="nw", pady=(0, 10))
        tags = ctk.CTkFrame(r, fg_color="transparent", width=1, height=1)
        tags.grid(row=0, column=4, rowspan=2, padx=8)
        w["tag2"] = pill(tags, "")
        w["tag2"].pack(side="left", padx=(0, 6))
        w["tag"] = pill(tags, "")
        w["tag"].pack(side="left")
        btns = ctk.CTkFrame(r, fg_color="transparent")
        btns.grid(row=0, column=5, rowspan=2, padx=(0, 10))
        w["boost"] = ctk.CTkButton(btns, text="⚡", width=32, height=32, corner_radius=8, fg_color="transparent",
                                   hover_color=CARD3, text_color=FAINT, font=F(15, True),
                                   command=lambda c=ch: self._toggle_boost(c))
        w["boost"].pack(side="left", padx=(1, 6))
        for txt, cmd, col in (("↑", lambda c=ch: self._move(c, -1), MUTED),
                              ("↓", lambda c=ch: self._move(c, 1), MUTED),
                              ("✕", lambda c=ch: self._remove_channel(c), RED)):
            ctk.CTkButton(btns, text=txt, width=32, height=32, corner_radius=8, fg_color="transparent",
                          hover_color=CARD3, text_color=col, font=F(14, True), command=cmd).pack(side="left", padx=1)
        return w

    def _sync_channel_rows(self):
        chans = self.app.config.channels
        for ch in list(self.ch_rows):
            if ch not in chans:
                self.ch_rows.pop(ch)["frame"].destroy()
        for ch in chans:
            if ch not in self.ch_rows:
                self.ch_rows[ch] = self._ch_row(ch)
        self.ch_order = chans
        self._regrid()

    def _regrid(self):
        for i, ch in enumerate(self.ch_order):
            w = self.ch_rows[ch]
            w["frame"].grid(row=i, column=0, sticky="we", pady=(0, 8), padx=(0, 8))
            setw(w["num"], text=str(i + 1))
        if self.ch_order:
            self.ch_empty.grid_forget()
        else:
            self.ch_empty.grid(row=0, column=0, pady=40)

    def _add_channel(self):
        name = normalize_channel(self.ch_entry.get())
        if not name:
            return
        chans = self.app.config.channels
        if name in chans:
            self.toast(f"{name} já está na lista", AMBER)
            return
        self.app.set_channels(chans + [name])
        self.ch_entry.delete(0, "end")
        self._sync_channel_rows()
        self.toast(f"{name} adicionado")

    def _remove_channel(self, ch: str):
        self.app.set_channels([c for c in self.app.config.channels if c != ch])
        self._sync_channel_rows()
        self.toast(f"{ch} removido", MUTED)

    def _move(self, ch: str, delta: int):
        order = self.app.config.channels
        i = order.index(ch)
        j = max(0, min(len(order) - 1, i + delta))
        if i == j:
            return
        order.insert(j, order.pop(i))
        self.app.set_channels(order)
        self.ch_order = order
        self._regrid()

    def _import_team(self):
        self.toast("Buscando o time RubinOT na Twitch…", MUTED)
        self.app.import_team("rubinot")

    def _toggle_boost(self, ch: str):
        on = ch not in self.app.config.boosts
        self.app.set_boost(ch, on)
        h = self.app.config.settings.get("boost_hours", 3)
        self.toast(f"⚡ {ch} priorizado por {h}h" if on else f"Boost removido de {ch}", AMBER if on else MUTED)
        self.refresh(once=True)

    def _clear_skips(self):
        self.app.clear_skips()
        self.toast("Pulos limpos")

    def _drag_start(self, ch: str):
        self._drag = {"ch": ch, "moved": False}
        setw(self.ch_rows[ch]["frame"], border_color=ACCENT)

    def _drag_motion(self, e):
        ch = self._drag.get("ch")
        if not ch:
            return
        y = e.y_root
        target = len(self.ch_order) - 1
        for i, c in enumerate(self.ch_order):
            f = self.ch_rows[c]["frame"]
            if y < f.winfo_rooty() + f.winfo_height() / 2:
                target = i
                break
        cur = self.ch_order.index(ch)
        if target != cur:
            self.ch_order.insert(target, self.ch_order.pop(cur))
            self._regrid()
            self._drag["moved"] = True

    def _drag_end(self, e):
        ch = self._drag.get("ch")
        if ch and ch in self.ch_rows:
            self.ch_rows[ch]["frame"]._last_kw.pop("border_color", None)
        if self._drag.get("moved"):
            self.app.set_channels(list(self.ch_order))
        self._drag = {}

    def _refresh_canais(self, snaps: list[dict]):
        if self._drag:
            return
        if self.app.config.channels != self.ch_order:
            self._sync_channel_rows()
        flt = (self.app.config.settings.get("title_filter") or "").strip()
        setw(self.filter_lbl, text=(f"Filtro de título: só conta live com  \"{flt}\"  no título  ·  "
                                    "⚡ = prioridade máxima  ·  arraste pelo ⋮⋮ para reordenar")
             if flt else "Sem filtro de título  ·  ⚡ = prioridade máxima  ·  arraste pelo ⋮⋮ para reordenar")
        now = time.time()
        boosts = self.app.config.boosts
        use_title = self.app.config.settings.get("title_boost", True)
        connected = any(s["state"] not in ("auth", "erro") for s in snaps)
        for ch in self.ch_order:
            w = self.ch_rows[ch]
            info, watching_by, skipped = None, [], None
            for s in snaps:
                info = info or s["channels"].get(ch)
                if s["channel"] == ch:
                    watching_by.append(s["login"])
                if ch in s["skipped"] and s["skipped"][ch] > now:
                    skipped = s["skipped"][ch]
            border = BORDER
            if info is None:
                dot, sub = FAINT, ("verificando…" if connected else "conecte uma conta para verificar")
            elif not info.get("exists", True):
                dot, sub = RED, "canal não encontrado"
            elif info.get("live"):
                title = info.get("title") or ""
                if flt and flt.lower() not in title.lower():
                    dot, sub = AMBER, f"ao vivo, mas sem \"{flt}\" no título (ignorado)"
                else:
                    dot = GREEN
                    sub = "  ·  ".join(x for x in (info.get("game"), short(title, 55)) if x)
            else:
                dot, sub = FAINT, "offline"
            setw(w["dot"], text_color=dot)
            setw(w["sub"], text=sub)
            if watching_by:
                set_pill(w["tag"], "▶ ASSISTINDO", GREEN)
                border = tint(GREEN, CARD, 0.45)
                w["tag"].pack(side="left")
            elif skipped:
                set_pill(w["tag"], f"PULADO ATÉ {time.strftime('%H:%M', time.localtime(skipped))}", MUTED)
                w["tag"].pack(side="left")
            else:
                w["tag"].pack_forget()
            tb = title_boost((info or {}).get("title", "")) if use_title else 0
            if ch in boosts:
                set_pill(w["tag2"], f"⚡ BOOST ATÉ {time.strftime('%H:%M', time.localtime(boosts[ch]))}", AMBER)
                w["tag2"].pack(side="left", padx=(0, 6), before=w["tag"]) if w["tag"].winfo_manager() else \
                    w["tag2"].pack(side="left", padx=(0, 6))
                if not watching_by:
                    border = tint(AMBER, CARD, 0.40)
            elif tb and (info or {}).get("live"):
                set_pill(w["tag2"], f"POSSÍVEL {tb}X (TÍTULO)", AMBER)
                w["tag2"].pack(side="left", padx=(0, 6), before=w["tag"]) if w["tag"].winfo_manager() else \
                    w["tag2"].pack(side="left", padx=(0, 6))
            else:
                w["tag2"].pack_forget()
            setw(w["boost"], text_color=AMBER if ch in boosts else FAINT)
            setw(w["frame"], border_color=border)

    # ================================================================== contas
    def _build_contas(self):
        p = self._page("contas")
        head = ctk.CTkFrame(p, fg_color="transparent")
        head.grid(row=0, column=0, sticky="we", padx=(0, 16))
        head.grid_columnconfigure(0, weight=1)
        page_header(head, "Contas", "Cada conta assiste por conta própria, seguindo a mesma lista de canais"
                    ).grid(row=0, column=0, sticky="w")
        accent_button(head, "+  Adicionar conta", self._open_login, width=170).grid(row=0, column=1, sticky="e")
        self.acc_box = ctk.CTkFrame(p, fg_color="transparent")
        self.acc_box.grid(row=1, column=0, sticky="we", pady=(16, 0), padx=(0, 16))
        self.acc_box.grid_columnconfigure(0, weight=1)
        self.acc_rows: dict[str, dict] = {}
        self.acc_empty = card(self.acc_box)
        ctk.CTkLabel(self.acc_empty, text="Nenhuma conta ainda", font=F(15, True), text_color=TEXT).pack(pady=(26, 2))
        ctk.CTkLabel(self.acc_empty, text="O login é feito pela própria Twitch. O app nunca vê sua senha.",
                     font=F(12), text_color=MUTED).pack()
        accent_button(self.acc_empty, "Conectar conta", self._open_login, width=160).pack(pady=(14, 26))
        ctk.CTkLabel(p, text="Sessão expirou? Clique em \"Adicionar conta\" e entre de novo com a mesma conta.",
                     font=F(12), text_color=FAINT, anchor="w").grid(row=2, column=0, sticky="w", pady=(10, 0))

    def _acc_row(self, uid: str, login: str) -> dict:
        r = card(self.acc_box)
        r.grid_columnconfigure(1, weight=1)
        w = {"frame": r}
        avatar(r, login).grid(row=0, column=0, padx=(18, 12), pady=16)
        mid = ctk.CTkFrame(r, fg_color="transparent")
        mid.grid(row=0, column=1, sticky="w")
        ctk.CTkLabel(mid, text=login, font=F(15, True), text_color=TEXT, anchor="w", height=20).pack(anchor="w")
        w["status"] = ctk.CTkLabel(mid, text="", font=F(12), text_color=MUTED, anchor="w", height=18)
        w["status"].pack(anchor="w")
        right = ctk.CTkFrame(r, fg_color="transparent")
        right.grid(row=0, column=2, padx=16)
        ctk.CTkLabel(right, text="Ativa", font=F(12), text_color=MUTED).pack(side="left", padx=(0, 6))
        w["sw"] = switch(right, lambda u=uid: self._toggle_account(u))
        w["sw"].pack(side="left", padx=(0, 12))
        ghost_button(right, "Refazer login", self._open_login, width=120).pack(side="left", padx=(0, 6))
        ghost_button(right, "Remover", lambda u=uid: self._remove_account(u), width=90, color=RED).pack(side="left")
        return w

    def _refresh_contas(self, snaps: list[dict]):
        accounts = self.app.config.accounts
        ids = [a["user_id"] for a in accounts]
        for uid in list(self.acc_rows):
            if uid not in ids:
                self.acc_rows.pop(uid)["frame"].destroy()
        if accounts:
            self.acc_empty.grid_forget()
        else:
            self.acc_empty.grid(row=0, column=0, sticky="we")
        by_id = {s["user_id"]: s for s in snaps}
        for i, a in enumerate(accounts):
            uid = a["user_id"]
            if uid not in self.acc_rows:
                self.acc_rows[uid] = self._acc_row(uid, a.get("login", "?"))
            w = self.acc_rows[uid]
            w["frame"].grid(row=i, column=0, sticky="we", pady=(0, 10))
            enabled = a.get("enabled", True)
            if bool(w["sw"].get()) != enabled:
                w["sw"].select() if enabled else w["sw"].deselect()
            s = by_id.get(uid)
            if not enabled:
                txt, col = "Desativada", FAINT
            elif s is None:
                txt, col = "Parada", FAINT
            elif s["state"] in ("auth", "erro"):
                txt, col = s["text"], RED
            else:
                txt, col = s["text"], MUTED
            setw(w["status"], text=short(txt, 90), text_color=col)

    def _toggle_account(self, uid: str):
        self.app.toggle_account(uid)

    def _remove_account(self, uid: str):
        if messagebox.askyesno(APP_TITLE, "Remover esta conta do aplicativo?", parent=self.root):
            self.app.remove_account(uid)
            self.toast("Conta removida", MUTED)

    # ---- login ----
    def _open_login(self):
        if self._login_win is not None and self._login_win.winfo_exists():
            self._login_win.lift()
            self._login_win.focus_force()
            return
        w = ctk.CTkToplevel(self.root, fg_color=BG)
        self._login_win = w
        w.title("Conectar conta da Twitch")
        w.geometry("560x470")
        w.resizable(False, False)
        w.transient(self.root)
        w.after(150, lambda: (w.lift(), w.focus_force()))

        ctk.CTkLabel(w, text="Conectar conta da Twitch", font=F(20, True), text_color=TEXT).pack(anchor="w", padx=26, pady=(22, 2))
        ctk.CTkLabel(w, text="O login acontece na página da própria Twitch. O app nunca vê sua senha.",
                     font=F(12), text_color=MUTED).pack(anchor="w", padx=26)

        c1 = card(w)
        c1.pack(fill="x", padx=26, pady=(16, 0))
        r = ctk.CTkFrame(c1, fg_color="transparent")
        r.pack(fill="x", padx=18, pady=(14, 0))
        ctk.CTkLabel(r, text="Janela de login", font=F(14, True), text_color=TEXT).pack(side="left")
        pill(r, "RECOMENDADO", GREEN).pack(side="left", padx=8)
        ctk.CTkLabel(c1, text="Abre uma janelinha da Twitch. Depois que você entrar, ela fecha sozinha.",
                     font=F(12), text_color=MUTED, anchor="w").pack(anchor="w", padx=18)
        self._login_btn = accent_button(c1, "Entrar com a Twitch", self._login_embedded, width=200)
        self._login_btn.pack(anchor="w", padx=18, pady=(10, 16))

        c2 = card(w)
        c2.pack(fill="x", padx=26, pady=(12, 0))
        ctk.CTkLabel(c2, text="Pelo seu navegador", font=F(14, True), text_color=TEXT).pack(anchor="w", padx=18, pady=(14, 0))
        ctk.CTkLabel(c2, justify="left", anchor="w", font=F(12), text_color=MUTED, text=(
            "1. Clique em \"Abrir no navegador\" e faça login.\n"
            "2. Copie o endereço da página em que você cair (começa com\n"
            "    https://www.twitch.tv/#access_token=...) e cole abaixo.")).pack(anchor="w", padx=18, pady=(2, 8))
        ghost_button(c2, "Abrir no navegador", lambda: webbrowser.open(LOGIN_URL), width=170).pack(anchor="w", padx=18)
        row = ctk.CTkFrame(c2, fg_color="transparent")
        row.pack(fill="x", padx=18, pady=(10, 16))
        row.grid_columnconfigure(0, weight=1)
        self._paste_entry = entry(row, placeholder="https://www.twitch.tv/#access_token=...")
        self._paste_entry.grid(row=0, column=0, sticky="we")
        ghost_button(row, "Colar", self._paste, width=70).grid(row=0, column=1, padx=(8, 0))
        self._confirm_btn = accent_button(row, "Confirmar", self._login_paste, width=100)
        self._confirm_btn.grid(row=0, column=2, padx=(8, 0))

        self._login_status = ctk.CTkLabel(w, text="", font=F(12), text_color=MUTED, wraplength=500, justify="left")
        self._login_status.pack(anchor="w", padx=26, pady=(12, 0))

    def _paste(self):
        try:
            text = self.root.clipboard_get()
        except tk.TclError:
            return
        self._paste_entry.delete(0, "end")
        self._paste_entry.insert(0, text.strip())

    def _set_login_busy(self, msg: str):
        self._login_status.configure(text=msg, text_color=MUTED)
        self._login_btn.configure(state="disabled")
        self._confirm_btn.configure(state="disabled")

    def _login_embedded(self):
        self._set_login_busy("Janela de login aberta. Entre com sua conta da Twitch…")
        self.app.login_embedded()

    def _login_paste(self):
        self._set_login_busy("Verificando…")
        self.app.login_with_text(self._paste_entry.get())

    def _on_login_result(self, ok: bool, msg: str):
        w = self._login_win
        alive = w is not None and w.winfo_exists()
        if ok:
            if alive:
                w.destroy()
            self.show("painel")
            self.toast(msg)
        elif alive:
            self._login_status.configure(text=msg, text_color=RED)
            self._login_btn.configure(state="normal")
            self._confirm_btn.configure(state="normal")

    # ================================================================== config
    def _build_config(self):
        p = self._page("config")
        page_header(p, "Configurações", "As mudanças são salvas na hora").grid(row=0, column=0, sticky="we", padx=(0, 16))
        st = self.app.config.settings
        self._row_i = 1

        def section(title: str, subtitle: str = "") -> ctk.CTkFrame:
            ctk.CTkLabel(p, text=title, font=F(15, True), text_color=TEXT, anchor="w").grid(
                row=self._row_i, column=0, sticky="w", pady=(20, 0))
            self._row_i += 1
            if subtitle:
                ctk.CTkLabel(p, text=subtitle, font=F(12), text_color=FAINT, anchor="w").grid(
                    row=self._row_i, column=0, sticky="w")
                self._row_i += 1
            c = card(p)
            c.grid(row=self._row_i, column=0, sticky="we", pady=(8, 0), padx=(0, 16))
            c.grid_columnconfigure(0, weight=1)
            c._n = 0
            self._row_i += 1
            return c

        def row(c, title: str, desc: str, widget_factory):
            if c._n:
                ctk.CTkFrame(c, height=1, fg_color=BORDER).grid(row=c._n * 2 - 1, column=0, columnspan=2, sticky="we", padx=18)
            txt = ctk.CTkFrame(c, fg_color="transparent")
            txt.grid(row=c._n * 2, column=0, sticky="w", padx=18, pady=14)
            ctk.CTkLabel(txt, text=title, font=F(13, True), text_color=TEXT, anchor="w", height=18).pack(anchor="w")
            ctk.CTkLabel(txt, text=desc, font=F(12), text_color=MUTED, anchor="w", justify="left",
                         wraplength=440).pack(anchor="w")
            wdg = widget_factory(c)
            wdg.grid(row=c._n * 2, column=1, padx=18, sticky="e")
            c._n += 1
            return wdg

        def sw(key):
            def make(parent):
                s = switch(parent, lambda: self._save(**{key: bool(s.get())}))
                s.select() if st.get(key) else s.deselect()
                return s
            return make

        def num(key, lo, hi, unit):
            def make(parent):
                fr = ctk.CTkFrame(parent, fg_color="transparent")
                e = entry(fr, width=70)
                e.insert(0, str(st.get(key)))
                e.pack(side="left")
                ctk.CTkLabel(fr, text=unit, font=F(12), text_color=MUTED, width=30).pack(side="left", padx=(6, 0))

                def save(*_):
                    try:
                        v = int(e.get())
                    except ValueError:
                        v = -1
                    if not lo <= v <= hi:
                        self.toast(f"Use um valor entre {lo} e {hi}", RED)
                        e.delete(0, "end")
                        e.insert(0, str(self.app.config.settings.get(key)))
                        return
                    if self.app.config.settings.get(key) != v:
                        self._save(**{key: v})
                e.bind("<Return>", save)
                e.bind("<FocusOut>", save)
                return fr
            return make
        g = section("Geral")
        row(g, "Iniciar junto com o Windows", "Abre direto na bandeja, sem mostrar a janela.", sw("autostart"))
        row(g, "Resgatar baú de pontos do canal", "Pega o bônus de pontos da Twitch quando ele aparece.",
            sw("auto_claim_points"))

        lc = section("Live Coins", "Como o app se comporta nas lives")
        row(lc, "Entrar no chat do canal", "Só leitura, nunca envia mensagens. Ajuda o RubinOT a ver que você "
            "está assistindo.", sw("join_chat"))

        def filt(parent):
            e = entry(parent, width=170, placeholder="vazio = qualquer")
            e.insert(0, st.get("title_filter", ""))
            save = lambda *_: self._save(title_filter=e.get().strip())  # noqa: E731
            e.bind("<Return>", save)
            e.bind("<FocusOut>", save)
            return e
        row(lc, "Filtro de título", "Só assiste lives que tenham este texto no título (o RubinOT exige "
            "\"!rubinot\").", filt)

        def mode(parent):
            labels = {"leve": "Leve", "reserva": "Reserva 160p"}
            seg = ctk.CTkSegmentedButton(parent, values=list(labels.values()), font=F(12, True), height=34,
                                         corner_radius=9, fg_color=CARD3, selected_color=ACCENT,
                                         selected_hover_color=ACCENT_H, unselected_color=CARD3,
                                         unselected_hover_color=BORDER, text_color=TEXT,
                                         command=lambda v: self._save(
                                             watch_mode="reserva" if v.startswith("Reserva") else "leve"))
            seg.set(labels.get(st.get("watch_mode", "leve"), "Leve"))
            return seg
        row(lc, "Priorizar lives com 2x/3x no título", "Se o título tiver 2x, x2, 3x, dobro, boost..., o canal "
            "passa na frente (não é confirmado pelo jogo).", sw("title_boost"))
        row(lc, "Duração do boost manual", "Por quanto tempo um canal marcado com ⚡ fica com prioridade máxima.",
            num("boost_hours", 1, 24, "h"))
        row(lc, "Modo de visualização", "Leve: sem vídeo, quase zero de rede. Reserva: baixa a menor qualidade "
            "(~100 MB/h), como um player de verdade.", mode)

        adv = section("Drops oficiais da Twitch", "Avançado: não afeta as Live Coins do RubinOT")
        row(adv, "Resgatar drops automaticamente", "Resgata drops oficiais da Twitch quando completarem.",
            sw("auto_claim_drops"))
        row(adv, "Pular canal sem progresso de drop", "Usa o progresso do drop oficial para mudar de modo e "
            "pular canais. Deixe desligado para o RubinOT.", sw("stall_skip"))

        row(adv, "Ativar modo reserva após", "Minutos sem progresso de drop.", num("fallback_after_min", 3, 120, "min"))
        row(adv, "Pular canal após", "Minutos sem progresso de drop.", num("skip_after_min", 5, 600, "min"))
        row(adv, "Tempo que o canal fica pulado", "Depois disso ele volta para a fila.", num("skip_hours", 1, 72, "h"))

        foot = ctk.CTkFrame(p, fg_color="transparent")
        foot.grid(row=self._row_i, column=0, sticky="w", pady=(20, 10))
        ghost_button(foot, "Abrir pasta de dados", self._open_data_dir, width=180).pack(side="left")
        ctk.CTkLabel(foot, text=data_dir(), font=F(11), text_color=FAINT).pack(side="left", padx=12)

    def _save(self, **kw):
        if all(self.app.config.settings.get(k) == v for k, v in kw.items()):
            return
        self.app.save_settings(**kw)
        self.toast("✓  Salvo")

    def _open_data_dir(self):
        path = data_dir()
        if sys.platform == "win32":
            os.startfile(path)  # noqa: S606
        else:
            webbrowser.open(f"file://{path}")

    # ================================================================== log
    def _build_log(self):
        outer = ctk.CTkFrame(self.content, fg_color=BG, corner_radius=0)
        outer.grid(row=0, column=0, sticky="nsew")
        self.pages["log"] = outer
        p = ctk.CTkFrame(outer, fg_color=BG)
        p.pack(fill="both", expand=True, padx=28, pady=(24, 20))
        head = ctk.CTkFrame(p, fg_color="transparent")
        head.pack(fill="x")
        page_header(head, "Log", "Histórico do que o app fez").pack(side="left")
        ghost_button(head, "Limpar", self._clear_log, width=90).pack(side="right")
        ghost_button(head, "Abrir arquivo", self._open_data_dir, width=120).pack(side="right", padx=8)
        self.log_box = ctk.CTkTextbox(p, font=ctk.CTkFont(family=MONO, size=12), fg_color=CARD,
                                      text_color=MUTED, corner_radius=14, border_width=1, border_color=BORDER,
                                      wrap="word", scrollbar_button_color=CARD3, scrollbar_button_hover_color=BORDER)
        self.log_box.pack(fill="both", expand=True, pady=(16, 0))
        for tag, color in (("ok", GREEN), ("warn", AMBER), ("err", RED), ("time", FAINT), ("who", SKY)):
            self.log_box.tag_config(tag, foreground=color)
        self.log_box.configure(state="disabled")

    def _clear_log(self):
        self.log_box.configure(state="normal")
        self.log_box.delete("1.0", "end")
        self.log_box.configure(state="disabled")

    def _drain_log(self):
        lines = []
        while True:
            try:
                lines.append(self.app.log_queue.get_nowait())
            except Exception:
                break
        if not lines:
            return
        box = self.log_box
        box.configure(state="normal")
        for line in lines:
            low = line.lower()
            if any(k in low for k in ("erro", "falh", "expirad", "inválid", "recus")):
                tag = "err"
            elif any(k in low for k in ("sem progresso", "não consegui", "pulad", "aviso", "offline")):
                tag = "warn"
            elif any(k in low for k in ("assistindo", "entrou no chat", "resgatad", "conectad", "adicionad",
                                        "trocando")):
                tag = "ok"
            else:
                tag = None
            # "[hh:mm:ss] [quem] mensagem"
            if line.startswith("[") and "] [" in line:
                t_end = line.index("]") + 1
                w_end = line.index("]", t_end) + 1
                box.insert("end", line[:t_end] + " ", "time")
                box.insert("end", line[t_end:w_end].strip() + " ", "who")
                box.insert("end", line[w_end:].strip() + "\n", tag)
            else:
                box.insert("end", line + "\n", tag)
        total = int(box.index("end-1c").split(".")[0])
        if total > 1500:
            box.delete("1.0", f"{total - 1500}.0")
        box.see("end")
        box.configure(state="disabled")

    # ================================================================== loop
    def _refresh_sidebar(self, snaps: list[dict]):
        paused = self.app.paused.is_set()
        watching = [s for s in snaps if s["channel"]]
        problems = [s for s in snaps if s["state"] in ("auth", "erro")]
        if not snaps:
            dot, state, sub = FAINT, "Sem contas", "Conecte uma conta para começar."
        elif paused:
            dot, state, sub = MUTED, "Pausado", "Nada está sendo assistido."
        elif problems:
            dot, state, sub = RED, "Atenção", short(problems[0]["text"], 70)
        elif watching:
            names = ", ".join(sorted({s["channel_info"].get("display", s["channel"]) for s in watching}))
            dot, state, sub = GREEN, "Farmando", f"{len(watching)} de {len(snaps)} conta(s) em {short(names, 40)}"
        else:
            dot, state, sub = AMBER, "Aguardando", "Nenhum canal elegível online."
        setw(self.sb_dot, text_color=dot)
        setw(self.sb_state, text=state)
        setw(self.sb_sub, text=sub)
        if paused:
            setw(self.pause_btn, text="▶  Retomar", fg_color=ACCENT, hover_color=ACCENT_H)
        else:
            setw(self.pause_btn, text="❚❚  Pausar", fg_color=CARD3, hover_color=BORDER)

    def refresh(self, once: bool = False):
        try:
            snaps = self.app.snapshots()
            if self.root.state() != "withdrawn":
                self._refresh_sidebar(snaps)
                page = self.current_page
                if page == "painel":
                    self._refresh_painel(snaps)
                elif page == "canais":
                    self._refresh_canais(snaps)
                elif page == "contas":
                    self._refresh_contas(snaps)
            if not once:
                self.app.update_tray(snaps)
        except Exception:
            log.debug("refresh", exc_info=True)
        if not once:
            self.root.after(1000, self.refresh)
