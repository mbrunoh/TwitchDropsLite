"""Comunicação com a Twitch: login (device code), GQL, stream HLS, drops e pontos.

Usa o client do app Android da Twitch: é o que permite progresso de drops
sem precisar de "integrity token" (a API pública/Helix não dá drops).
"""
from __future__ import annotations

import base64
import json
import logging
import random
import re
import secrets
import time
from datetime import datetime, timezone
from typing import Any
from urllib.parse import urljoin

import requests

log = logging.getLogger("twitch")

CLIENT_ID = "kd1unb4b3q4t58fwlpcbzcbnm76a8fp"
CLIENT_URL = "https://www.twitch.tv"
USER_AGENT = (
    "Dalvik/2.1.0 (Linux; U; Android 16; SM-S911B Build/TP1A.220624.014) "
    "tv.twitch.android.app/31.8.0/3108006"
)
GQL_URL = "https://gql.twitch.tv/gql"
TIMEOUT = 15

# nome lógico -> (operationName, sha256). Pode ser sobrescrito em config.json ("gql_hashes").
DEFAULT_OPS: dict[str, tuple[str, str]] = {
    "StreamInfo": ("VideoPlayerStreamInfoOverlayChannel",
                   "198492e0857f6aedead9665c81c5a06d67b25b58034649687124083ff288597d"),
    "PlaybackAccessToken": ("PlaybackAccessToken",
                            "ed230aa1e33e07eebb8928504583da78a5173989fadfb1ac94be06a04f3cdbe9"),
    "CurrentDrop": ("DropCurrentSessionContext",
                    "4d06b702d25d652afb9ef835d2a550031f1cf762b193523a92166f40ea3d142b"),
    "Inventory": ("Inventory",
                  "8337eb8541b314040b0edde0c09c5c7a2783ba1960aa9edfbf3bac16d0fec404"),
    "ClaimDrop": ("DropsPage_ClaimDropRewards",
                  "a455deea71bdc9015b78eb49f4acfbce8baa7ccbedd28e549bb025bd0f751930"),
    "ChannelPointsContext": ("ChannelPointsContext",
                             "374314de591e69925fce3ddc2bcf085796f56ebb8cad67a0daa3165c03adc345"),
    "ClaimCommunityPoints": ("ClaimCommunityPoints",
                             "46aaeebe02c99afdf4fc97c7c0cba964124bf6b0af229395f1f6d1feed05b3d0"),
}

RAW_STREAM_QUERY = (
    "query($channel:String!){user(login:$channel){id login displayName "
    "stream{id viewersCount} broadcastSettings{title game{id name displayName}}}}"
)


class TwitchError(Exception):
    pass


class AuthError(TwitchError):
    """Token inválido/expirado."""


class GQLError(TwitchError):
    pass


def _base_headers() -> dict:
    return {
        "Accept": "*/*",
        "Accept-Language": "en-US",
        "Client-Id": CLIENT_ID,
        "User-Agent": USER_AGENT,
        "Cache-Control": "no-cache",
        "Pragma": "no-cache",
    }


def new_device_id() -> str:
    """Pega o 'unique_id' que a Twitch atribui ao navegador; senão gera um aleatório."""
    try:
        s = requests.Session()
        s.get(CLIENT_URL, headers={"User-Agent": USER_AGENT}, timeout=TIMEOUT)
        dev = s.cookies.get("unique_id")
        if dev:
            return dev
    except requests.RequestException:
        pass
    return secrets.token_hex(16)


# --------------------------------------------------------------------------- #
# Login pelo navegador: você loga na Twitch e cola o endereço final no app.
# (o client Android só aceita o redirecionamento para https://www.twitch.tv/)
# --------------------------------------------------------------------------- #
LOGIN_URL = (
    f"https://www.twitch.tv/login?client_id={CLIENT_ID}&redirect_params=client_id%3D{CLIENT_ID}"
    "%26redirect_uri%3Dhttps%253A%252F%252Fwww.twitch.tv%252F%26response_type%3Dtoken"
)


def extract_token(text: str) -> str | None:
    """Aceita o endereço completo (https://www.twitch.tv/#access_token=...) ou só o token."""
    text = (text or "").strip()
    m = re.search(r"access_token=([A-Za-z0-9]+)", text)
    if m:
        return m.group(1)
    if re.fullmatch(r"[A-Za-z0-9]{20,}", text):
        return text
    return None


def validate_token(token: str) -> dict | None:
    """{login, user_id, client_id, expires_in} ou None se o token for inválido."""
    r = requests.get("https://id.twitch.tv/oauth2/validate",
                     headers={"Authorization": f"OAuth {token}"}, timeout=TIMEOUT)
    if r.status_code == 401:
        return None
    r.raise_for_status()
    return r.json()


def refresh_token(refresh: str) -> dict | None:
    try:
        r = requests.post("https://id.twitch.tv/oauth2/token", headers=_base_headers(), data={
            "client_id": CLIENT_ID, "grant_type": "refresh_token", "refresh_token": refresh,
        }, timeout=TIMEOUT)
    except requests.RequestException:
        return None
    if r.status_code == 200:
        return r.json()
    return None


# --------------------------------------------------------------------------- #
# Cliente autenticado
# --------------------------------------------------------------------------- #
def find_key(obj: Any, key: str) -> Any:
    """Procura uma chave em JSON aninhado (robusto a pequenas mudanças de formato)."""
    if isinstance(obj, dict):
        if key in obj:
            return obj[key]
        for v in obj.values():
            found = find_key(v, key)
            if found is not None:
                return found
    elif isinstance(obj, list):
        for v in obj:
            found = find_key(v, key)
            if found is not None:
                return found
    return None


class TwitchClient:
    def __init__(self, token: str, device_id: str, user_id: str,
                 hash_overrides: dict | None = None):
        self.token = token
        self.device_id = device_id
        self.user_id = user_id
        self.session_id = secrets.token_hex(8)
        self.http = requests.Session()
        self.ops = dict(DEFAULT_OPS)
        for name, value in (hash_overrides or {}).items():
            if name in self.ops and isinstance(value, str) and len(value) == 64:
                self.ops[name] = (self.ops[name][0], value)
        self._raw_stream_fallback = False

    # ---------------- GQL ----------------
    def _headers(self) -> dict:
        h = _base_headers()
        h.update({
            "Authorization": f"OAuth {self.token}",
            "Client-Session-Id": self.session_id,
            "X-Device-Id": self.device_id,
            "Origin": CLIENT_URL,
            "Referer": CLIENT_URL,
        })
        return h

    def op(self, name: str, variables: dict) -> dict:
        op_name, sha = self.ops[name]
        return {
            "operationName": op_name,
            "variables": variables,
            "extensions": {"persistedQuery": {"version": 1, "sha256Hash": sha}},
        }

    def gql(self, payload: dict | list) -> Any:
        last_err: Exception | None = None
        for attempt in range(3):
            try:
                r = self.http.post(GQL_URL, json=payload, headers=self._headers(), timeout=TIMEOUT)
            except requests.RequestException as exc:
                last_err = exc
                time.sleep(2 + attempt * 3)
                continue
            if r.status_code == 401:
                raise AuthError("Token rejeitado pela Twitch (401)")
            if r.status_code >= 500 or r.status_code == 429:
                last_err = TwitchError(f"HTTP {r.status_code}")
                time.sleep(3 + attempt * 5)
                continue
            try:
                data = r.json()
            except ValueError:
                raise GQLError(f"Resposta inválida da GQL: {r.text[:200]}")
            items = data if isinstance(data, list) else [data]
            retry = False
            for item in items:
                if isinstance(item, dict) and item.get("error"):
                    if item.get("status") == 401 or "OAuth" in str(item.get("message", "")):
                        raise AuthError(item.get("message", "não autorizado"))
                    raise GQLError(f"{item.get('error')}: {item.get('message')}")
                for err in (item.get("errors") or []) if isinstance(item, dict) else []:
                    msg = str(err.get("message", err))
                    if msg in ("service error", "service timeout", "service unavailable",
                               "context deadline exceeded", "request cancelled"):
                        retry = True
                    elif msg == "PersistedQueryNotFound":
                        name = (item.get("extensions") or {}).get("operationName", "?")
                        raise GQLError(f"PersistedQueryNotFound ({name}) — hash desatualizado")
                    elif msg == "server error":
                        continue  # dado parcial, segue
                    elif "integrity" in msg.lower():
                        raise GQLError(f"A Twitch exigiu verificação de integridade: {msg}")
                    else:
                        raise GQLError(msg)
            if retry:
                last_err = GQLError("erro temporário da GQL")
                time.sleep(3 + attempt * 5)
                continue
            return data
        raise TwitchError(f"Falha de rede/GQL: {last_err}")

    # ---------------- Canais ----------------
    @staticmethod
    def _parse_stream(login: str, user: dict | None) -> dict:
        info = {"login": login, "exists": bool(user), "live": False, "id": None,
                "display": login, "broadcast_id": None, "game": "", "title": ""}
        if not user:
            return info
        info["id"] = str(user.get("id") or "")
        info["display"] = user.get("displayName") or login
        settings = user.get("broadcastSettings") or {}
        game = settings.get("game") or {}
        info["game"] = game.get("displayName") or game.get("name") or ""
        info["game_id"] = str(game.get("id") or "")
        info["title"] = settings.get("title") or ""
        stream = user.get("stream")
        if stream:
            info["live"] = True
            info["broadcast_id"] = str(stream.get("id") or "")
        return info

    def streams(self, logins: list[str]) -> dict[str, dict]:
        """Status online de vários canais (em lotes)."""
        result: dict[str, dict] = {}
        for i in range(0, len(logins), 20):
            chunk = logins[i:i + 20]
            if not self._raw_stream_fallback:
                try:
                    resp = self.gql([self.op("StreamInfo", {"channel": c}) for c in chunk])
                except GQLError as exc:
                    if "PersistedQueryNotFound" in str(exc):
                        log.warning("Hash de StreamInfo desatualizado; usando consulta alternativa.")
                        self._raw_stream_fallback = True
                    else:
                        raise
                else:
                    for login, item in zip(chunk, resp):
                        result[login] = self._parse_stream(login, ((item or {}).get("data") or {}).get("user"))
                    continue
            resp = self.gql([{"query": RAW_STREAM_QUERY, "variables": {"channel": c}} for c in chunk])
            for login, item in zip(chunk, resp):
                result[login] = self._parse_stream(login, ((item or {}).get("data") or {}).get("user"))
        return result

    def team_members(self, team: str) -> list[str]:
        """Logins dos membros de um time da Twitch (ex.: o time oficial do RubinOT)."""
        q = ('query($name:String!,$after:Cursor){team(name:$name){members(first:100,after:$after)'
             '{edges{cursor node{login}} pageInfo{hasNextPage}}}}')
        out: list[str] = []
        after = None
        for _ in range(10):
            resp = self.gql({"query": q, "variables": {"name": team, "after": after}})
            team_data = ((resp.get("data") or {}).get("team")) or {}
            members = team_data.get("members") or {}
            edges = members.get("edges") or []
            out += [e["node"]["login"].lower() for e in edges if e.get("node")]
            if not (members.get("pageInfo") or {}).get("hasNextPage") or not edges:
                break
            after = edges[-1].get("cursor")
        return out

    # ---------------- "Assistir" ----------------
    def lowest_playlist(self, login: str, video_only: bool = False) -> str | None:
        """URL da playlist HLS de menor qualidade (ou None se offline)."""
        resp = self.gql(self.op("PlaybackAccessToken", {
            "isLive": True, "isVod": False, "login": login,
            "platform": "web", "playerType": "site", "vodID": "",
        }))
        tok = ((resp.get("data") or {}).get("streamPlaybackAccessToken")) or {}
        if not tok.get("value"):
            return None
        r = self.http.get(f"https://usher.ttvnw.net/api/channel/hls/{login}.m3u8", params={
            "sig": tok["signature"], "token": tok["value"], "allow_source": "true",
            "p": random.randint(100000, 9999999), "player_backend": "mediaplayer",
        }, headers={"User-Agent": USER_AGENT}, timeout=TIMEOUT)
        if r.status_code != 200 or "#EXTM3U" not in r.text:
            return None
        return pick_lowest_variant(r.text, r.url, video_only=video_only)

    def watch_tick(self, sess: dict, full: bool) -> str:
        """
        Uma "batida" de visualização (chamar a cada ~20s).
        full=False (modo leve): só HEAD nos segmentos, nada de vídeo é baixado.
        full=True  (modo reserva): baixa e descarta os segmentos novos na menor qualidade.
        Retorna "ok", "offline" ou "erro".
        """
        login = sess["login"]
        for attempt in range(2):
            if not sess.get("playlist") or sess.get("playlist_full") != full:
                sess["playlist"] = self.lowest_playlist(login, video_only=full)
                sess["playlist_full"] = full
                if not sess["playlist"]:
                    return "offline"
            try:
                r = self.http.get(sess["playlist"], headers={"Connection": "close",
                                                             "User-Agent": USER_AGENT},
                                  timeout=TIMEOUT)
            except requests.RequestException:
                return "erro"
            if r.status_code >= 400 or "#EXTM3U" not in r.text:
                sess["playlist"] = None  # token expirou ou live caiu: tenta renovar uma vez
                continue
            segments = [urljoin(r.url, ln.strip()) for ln in r.text.splitlines()
                        if ln.strip() and not ln.startswith("#")]
            if not segments:
                return "erro"
            ok = True
            if not full:
                for seg in segments[-6:]:
                    try:
                        h = self.http.head(seg, timeout=TIMEOUT, headers={"User-Agent": USER_AGENT})
                        ok = ok and h.status_code == 200
                    except requests.RequestException:
                        ok = False
            else:
                seen: list = sess.setdefault("seen", [])
                new = [s for s in segments if s not in seen] or segments[-1:]
                for seg in new:
                    try:
                        with self.http.get(seg, stream=True, timeout=TIMEOUT,
                                           headers={"User-Agent": USER_AGENT}) as g:
                            for _ in g.iter_content(65536):
                                pass  # descarta os bytes
                            ok = ok and g.status_code == 200
                    except requests.RequestException:
                        ok = False
                    seen.append(seg)
                del seen[:-60]
            return "ok" if ok else "erro"
        return "offline"

    # ---------------- Evento "minuto assistido" (usado pela Twitch p/ pontos e tempo assistido) ----
    _spade_url: str | None = None

    def spade_url(self) -> str:
        if TwitchClient._spade_url:
            return TwitchClient._spade_url
        url = "https://spade.twitch.tv/track"
        try:
            ua = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0 Safari/537.36"
            html = self.http.get(CLIENT_URL, headers={"User-Agent": ua}, timeout=TIMEOUT).text
            pat = r'"spade_?url": ?"(https://[.\w\-/]+)"'
            m = re.search(pat, html, re.I)
            if not m:
                sm = re.search(r'src="(https://[\w.]+/config/settings\.[0-9a-f]{32}\.js)"', html, re.I)
                if sm:
                    m = re.search(pat, self.http.get(sm.group(1), timeout=TIMEOUT).text, re.I)
            if m:
                url = m.group(1)
        except requests.RequestException:
            pass
        TwitchClient._spade_url = url
        return url

    def minute_watched(self, info: dict) -> bool:
        if not info.get("broadcast_id") or not info.get("id"):
            return False
        event = [{
            "event": "minute-watched",
            "properties": {
                "broadcast_id": str(info["broadcast_id"]),
                "channel_id": str(info["id"]),
                "channel": info["login"],
                "client_time": datetime.now(timezone.utc).isoformat(),
                "game": info.get("game", ""),
                "game_id": info.get("game_id", ""),
                "hidden": False,
                "is_live": True,
                "live": True,
                "logged_in": True,
                "minutes_logged": 1,
                "muted": False,
                "player": "site",
                "user_id": int(self.user_id) if str(self.user_id).isdigit() else self.user_id,
            },
        }]
        data = base64.b64encode(json.dumps(event, separators=(",", ":")).encode()).decode()
        try:
            r = self.http.post(self.spade_url(), data={"data": data},
                               headers={"User-Agent": USER_AGENT}, timeout=TIMEOUT)
            return r.status_code in (200, 204)
        except requests.RequestException:
            return False

    # ---------------- Drops ----------------
    def current_drop(self, channel_id: str) -> dict | None:
        resp = self.gql(self.op("CurrentDrop", {"channelID": str(channel_id), "channelLogin": ""}))
        cur = (((resp.get("data") or {}).get("currentUser") or {}).get("dropCurrentSession"))
        if not cur:
            return None
        return {
            "drop_id": cur.get("dropID"),
            "channel_id": str((cur.get("channel") or {}).get("id") or ""),
            "game": ((cur.get("game") or {}).get("displayName") or (cur.get("game") or {}).get("name") or ""),
            "cur": int(cur.get("currentMinutesWatched") or 0),
            "req": int(cur.get("requiredMinutesWatched") or 0),
        }

    def inventory(self) -> list[dict]:
        resp = self.gql(self.op("Inventory", {"fetchRewardCampaigns": False}))
        inv = (((resp.get("data") or {}).get("currentUser") or {}).get("inventory")) or {}
        campaigns = []
        for c in inv.get("dropCampaignsInProgress") or []:
            game = c.get("game") or {}
            drops = []
            for d in c.get("timeBasedDrops") or []:
                me = d.get("self") or {}
                rewards = ", ".join(
                    ((e.get("benefit") or {}).get("name") or "") for e in (d.get("benefitEdges") or [])
                ).strip(", ")
                req = int(d.get("requiredMinutesWatched") or 0)
                claimed = bool(me.get("isClaimed"))
                drops.append({
                    "id": d.get("id"),
                    "name": rewards or d.get("name") or "Drop",
                    "cur": req if claimed else int(me.get("currentMinutesWatched") or 0),
                    "req": req,
                    "claimed": claimed,
                    "instance_id": me.get("dropInstanceID"),
                })
            campaigns.append({
                "id": c.get("id"),
                "name": c.get("name") or "",
                "game": game.get("displayName") or game.get("name") or "",
                "drops": drops,
            })
        return campaigns

    def claim_drop(self, instance_id: str) -> bool:
        resp = self.gql(self.op("ClaimDrop", {"input": {"dropInstanceID": instance_id}}))
        res = (resp.get("data") or {}).get("claimDropRewards")
        if not res:
            return False
        return res.get("status") in ("ELIGIBLE_FOR_ALL", "DROP_INSTANCE_ALREADY_CLAIMED", None)

    # ---------------- Pontos do canal ----------------
    def points_context(self, login: str) -> dict:
        resp = self.gql(self.op("ChannelPointsContext", {"channelLogin": login}))
        cp = find_key(resp.get("data"), "communityPoints") or {}
        claim = cp.get("availableClaim") or {}
        return {"balance": cp.get("balance"), "claim_id": claim.get("id")}

    def claim_points(self, channel_id: str, claim_id: str) -> bool:
        resp = self.gql(self.op("ClaimCommunityPoints",
                                {"input": {"channelID": str(channel_id), "claimID": claim_id}}))
        res = (resp.get("data") or {}).get("claimCommunityPoints") or {}
        return not res.get("error")


def pick_lowest_variant(master: str, base_url: str, video_only: bool = False) -> str | None:
    """Escolhe a variante de menor BANDWIDTH de uma master playlist HLS."""
    best: tuple[int, str] | None = None
    lines = master.splitlines()
    for i, line in enumerate(lines):
        if not line.startswith("#EXT-X-STREAM-INF"):
            continue
        url = next((l.strip() for l in lines[i + 1:] if l.strip() and not l.startswith("#")), None)
        if not url:
            continue
        if video_only and ("audio_only" in line.lower() or "audio_only" in url.lower()):
            continue
        m = re.search(r"BANDWIDTH=(\d+)", line)
        bw = int(m.group(1)) if m else 10 ** 12
        if best is None or bw < best[0]:
            best = (bw, urljoin(base_url, url))
    return best[1] if best else None
