"""Testes da lógica do minerador com uma Twitch falsa (rode: python -m pytest tests)."""
import os
import sys
import tempfile
import threading

sys.path.insert(0, os.path.join(os.path.dirname(__file__), "..", "src"))

import config as cfgmod  # noqa: E402
import miner as minermod  # noqa: E402
import twitch_api as tw  # noqa: E402


class Clock:
    def __init__(self):
        self.t = 1_000_000.0

    def __call__(self):
        return self.t


class FakeChat:
    instances = []

    def __init__(self, login, token_getter, log=None):
        self.channel = None
        self.joined = None
        self.auth_failed = False
        FakeChat.instances.append(self)

    def start(self):
        pass

    def stop(self):
        pass

    def set_channel(self, c):
        self.channel = c
        self.joined = c


minermod.ChatPresence = FakeChat


class FakeClient:
    def __init__(self, token, device_id, user_id, hashes):
        self.token = token
        self.live = {"a": False, "b": True, "c": True}
        self.progress = {"b": 0, "c": 0}
        self.progress_moves = True
        self.watch_calls = []
        self.claimed = []
        self.points_claims = []
        self.inv = []
        self.titles = {}
        self.spade = []

    def streams(self, logins):
        return {c: {"login": c, "exists": True, "live": self.live.get(c, False), "id": f"id_{c}",
                    "display": c.upper(), "game": "Jogo", "broadcast_id": "1",
                    "title": self.titles.get(c, "live !RubinOT")} for c in logins}

    def minute_watched(self, info):
        self.spade.append(info["login"])
        return True

    def watch_tick(self, sess, full):
        self.watch_calls.append((sess["login"], full))
        if not self.live.get(sess["login"]):
            return "offline"
        if self.progress_moves:
            self.progress[sess["login"]] = self.progress.get(sess["login"], 0) + 1
        return "ok"

    def current_drop(self, cid):
        login = cid.replace("id_", "")
        return {"drop_id": "d1", "channel_id": cid, "game": "Jogo",
                "cur": self.progress.get(login, 0) // 3, "req": 60}

    def inventory(self):
        return self.inv

    def claim_drop(self, inst):
        self.claimed.append(inst)
        return True

    def points_context(self, login):
        return {"balance": 100, "claim_id": "bau1"}

    def claim_points(self, cid, claim_id):
        self.points_claims.append((cid, claim_id))
        return True


def make(channels):
    tmp = tempfile.mkdtemp()
    cfg = cfgmod.Config(os.path.join(tmp, "c.json"))
    cfg.upsert_account("conta", "42", "dev", "tok", "ref")
    cfg.set_channels(channels)
    clock = Clock()
    holder = {}

    def factory(*a):
        holder["c"] = FakeClient(*a)
        return holder["c"]

    tw.validate_token = lambda t: {"login": "conta", "user_id": "42"}
    m = minermod.Miner(cfg, "42", threading.Event(), client_factory=factory, clock=clock)
    return m, clock, holder, cfg


def run_for(m, clock, seconds):
    for _ in range(int(seconds)):
        m.step()
        clock.t += 1


def test_priority_and_switch():
    m, clock, h, cfg = make(["a", "b", "c"])
    run_for(m, clock, 5)
    assert m.current == "b"          # 'a' offline -> pega o próximo
    h["c"].live["a"] = True
    run_for(m, clock, 70)            # próxima checagem online
    assert m.current == "a"          # 'a' tem prioridade maior
    cfg.set_channels(["c", "a", "b"])  # usuário reordenou
    m.poke()
    run_for(m, clock, 2)
    assert m.current == "c"


def test_offline_moves_to_next():
    m, clock, h, _ = make(["b", "c"])
    run_for(m, clock, 5)
    assert m.current == "b"
    h["c"].live["b"] = False
    run_for(m, clock, 25)
    assert m.current == "c"


def test_fallback_then_skip():
    m, clock, h, cfg = make(["b", "c"])
    cfg.update_settings(stall_skip=True)
    run_for(m, clock, 3)
    h["c"].progress_moves = False
    run_for(m, clock, 13 * 60)
    assert m.sess["mode"] == "reserva"
    assert h["c"].watch_calls[-1] == ("b", True)
    run_for(m, clock, 18 * 60)
    assert "b" in m.skipped and m.current == "c"


def test_progress_keeps_light_mode():
    m, clock, h, _ = make(["b"])
    run_for(m, clock, 40 * 60)
    assert m.current == "b" and m.sess["mode"] == "leve"
    assert m.sess["drop"]["cur"] > 0


def test_claims():
    m, clock, h, _ = make(["b"])
    run_for(m, clock, 3)
    h["c"].inv = [{"id": "camp", "name": "C", "game": "Jogo", "drops": [
        {"id": "d1", "name": "Skin", "cur": 60, "req": 60, "claimed": False, "instance_id": None},
        {"id": "d2", "name": "Outra", "cur": 10, "req": 60, "claimed": False, "instance_id": None},
    ]}]
    run_for(m, clock, 310)
    assert h["c"].claimed == ["42#camp#d1"]
    assert m.drops_claimed == 1
    assert h["c"].points_claims and m.bonus_claimed >= 1


def test_paused_does_not_watch():
    m, clock, h, _ = make(["b"])
    m.paused.set()
    run_for(m, clock, 100)
    assert h["c"].watch_calls == []


def test_normalize():
    assert cfgmod.normalize_channel("https://www.twitch.tv/Gaules?x=1") == "gaules"
    assert cfgmod.normalize_channel("@Alanzoka") == "alanzoka"


def test_pick_lowest_variant():
    master = """#EXTM3U
#EXT-X-STREAM-INF:BANDWIDTH=6000000,RESOLUTION=1920x1080,VIDEO="chunked"
https://x/chunked.m3u8
#EXT-X-STREAM-INF:BANDWIDTH=230000,RESOLUTION=284x160,VIDEO="160p30"
https://x/160p30.m3u8
#EXT-X-STREAM-INF:BANDWIDTH=160000,CODECS="mp4a.40.2",VIDEO="audio_only"
https://x/audio_only.m3u8
"""
    assert tw.pick_lowest_variant(master, "https://x/") == "https://x/audio_only.m3u8"
    assert tw.pick_lowest_variant(master, "https://x/", video_only=True) == "https://x/160p30.m3u8"


def test_no_skip_without_stall_option():
    m, clock, h, _ = make(["b", "c"])
    run_for(m, clock, 3)
    h["c"].progress_moves = False
    run_for(m, clock, 60 * 60)
    assert m.current == "b" and m.sess["mode"] == "leve" and not m.skipped
    assert m.sess["watched"] >= 59 * 60


def test_title_filter_and_chat_and_spade():
    m, clock, h, cfg = make(["b", "c"])
    run_for(m, clock, 2)
    h["c"].titles["b"] = "live sem a palavra"
    m.poke()
    run_for(m, clock, 70)
    assert m.current == "c"
    assert m.chat.channel == "c" and m.snapshot()["chat"] == "conectado"
    assert h["c"].spade.count("c") >= 1
    m.paused.set()
    run_for(m, clock, 2)
    assert m.chat.channel is None
    cfg.update_settings(title_filter="")
    m.paused.clear()
    m.poke()
    run_for(m, clock, 2)
    assert m.current == "b"


def test_reserve_mode_setting():
    m, clock, h, cfg = make(["b"])
    run_for(m, clock, 3)
    cfg.update_settings(watch_mode="reserva")
    run_for(m, clock, 25)
    assert h["c"].watch_calls[-1] == ("b", True)


def test_title_boost_regex():
    tb = minermod.title_boost
    assert tb("LIVE COINS 2X !rubinot") == 2
    assert tb("evento x3 hoje") == 3
    assert tb("live em DOBRO") == 2
    assert tb("!6x1 !rubinot") == 0
    assert tb("MS 1500 !rubinot") == 0
    assert tb("x2 e 3x") == 3


def test_boost_priority():
    m, clock, h, cfg = make(["b", "c"])
    run_for(m, clock, 3)
    assert m.current == "b"
    h["c"].titles["c"] = "!rubinot 2x live coins"
    m.poke()
    run_for(m, clock, 2)
    assert m.current == "c"               # 2x no título passa na frente
    cfg.update_settings(title_boost=False)
    m.poke()
    run_for(m, clock, 2)
    assert m.current == "b"
    import time as _t
    cfg.set_boost("c", _t.time() + 3600)  # boost manual
    m.poke()
    run_for(m, clock, 2)
    assert m.current == "c"
    cfg.set_boost("c", None)
    m.poke()
    run_for(m, clock, 2)
    assert m.current == "b"
