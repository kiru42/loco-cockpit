"""Write latency of the four ports: tick a todo (one git commit) then « Annuler » (a revert commit), the way each page
does it. Each worker owns todos of a different Roadmap.md (no conflict between concurrent writers) and its own
session/connection (flash and undo state are per session / per LiveView).

- go, rust (Inertia): POST /completions {id,hash} (JSON, XSRF header, X-Inertia) -> 303, then the GET that the browser
  follows (it carries the flash with the undo sha); POST /undo {sha} -> 303, then GET.
- loco (plain HTML forms, PRG): POST /completions (form) -> 303 + flash cookie with the undo sha, then GET; same for /undo.
- phoenix (LiveView): one websocket per worker joined to the todos LiveView; event "tick" -> phx_reply carrying the
  re-rendered diff (the undo sha is in it); event "undo" -> phx_reply. Every commit is also broadcast to every open
  LiveView (live reload of other tabs), so with 4 workers each write re-renders 4 pages.

Timed: post_ms = the write request alone (POST round trip, redirect not followed) for go/rust/loco; cycle_ms = write +
the page refresh the browser does next (POST + GET for go/rust/loco, event -> reply with the re-rendered diff for
phoenix: LiveView does both in one round trip). Compare cycle_ms across the four; post_ms only exists for the three
request/response ports.
"""
import asyncio, base64, html as H, http.client, json, re, statistics as st, threading, time, urllib.parse

ORIGIN = lambda port: f"http://127.0.0.1:{port}"

def _http(port, method, path, cookies, body=None, headers=None, form=False):
    c = http.client.HTTPConnection("127.0.0.1", port, timeout=30)
    h = {"Cookie": "; ".join(f"{k}={v}" for k, v in cookies.items()), "Origin": ORIGIN(port),
         "Referer": ORIGIN(port) + "/", "Sec-Fetch-Site": "same-origin", **(headers or {})}
    data = None
    if body is not None:
        if form:
            data = urllib.parse.urlencode(body).encode(); h["Content-Type"] = "application/x-www-form-urlencoded"
        else:
            data = json.dumps(body).encode(); h["Content-Type"] = "application/json"
    t0 = time.perf_counter()
    c.request(method, path, body=data, headers=h)
    r = c.getresponse(); b = r.read()
    ms = (time.perf_counter() - t0) * 1000
    for k, v in r.getheaders():
        if k.lower() == "set-cookie":
            n, val = v.split(";", 1)[0].split("=", 1)
            if "max-age=0" in v.lower(): cookies.pop(n, None)
            else: cookies[n] = val
    c.close()
    return r.status, b, ms

def _walk(o):
    if isinstance(o, dict):
        yield o
        for v in o.values(): yield from _walk(v)
    elif isinstance(o, list):
        for v in o: yield from _walk(v)

def _q(xs, p): return sorted(xs)[min(len(xs) - 1, int(round(p / 100 * (len(xs) - 1))))] if xs else None

def _stats(xs):
    return {"n": len(xs), "p50": _q(xs, 50), "p95": _q(xs, 95), "p99": _q(xs, 99), "max": max(xs) if xs else None,
            "mean": st.mean(xs) if xs else None}

def _first_cookies(port):
    cookies = {}
    _http(port, "GET", "/", cookies)
    return cookies

# ---------- picking todos (one per Roadmap file) ----------
def _pick(todos, conc, app):
    by_file = {}
    for t in todos:
        by_file.setdefault(t["id"].split(":")[0].split("#")[0], t)
    picks = list(by_file.values())[:conc]
    assert len(picks) == conc, f"{app}: only {len(picks)} todo files on the page"
    return picks

def _todos_inertia(port, version):
    cookies = _first_cookies(port)
    s, b, _ = _http(port, "GET", "/", cookies, headers=_inertia_headers(cookies, version))
    page = json.loads(b)
    return [o for o in _walk(page["props"]) if isinstance(o.get("id"), str) and isinstance(o.get("hash"), str)
            and ".md" in o["id"] and not o.get("every") and not o.get("done")]

def _todos_html(html, pattern):
    return [{"id": H.unescape(i), "hash": h} for i, h in re.findall(pattern, html, re.S)]

LOCO_RE = r'action="/completions"[^>]*>\s*<input type="hidden" name="id" value="([^"]+)">\s*<input type="hidden" name="hash" value="([^"]+)">'
PHX_RE = r'phx-click="tick"\s+phx-value-id="([^"]+)"\s+phx-value-hash="([^"]+)"'

def _inertia_headers(cookies, version):
    h = {"Accept": "text/html, application/xhtml+xml", "X-Requested-With": "XMLHttpRequest", "X-Inertia": "true",
         "X-Inertia-Version": version}
    if "XSRF-TOKEN" in cookies: h["X-XSRF-TOKEN"] = urllib.parse.unquote(cookies["XSRF-TOKEN"])
    return h

# ---------- one worker per flavour ----------
def _worker_inertia(port, todo, iterations, res, lock, version):
    cookies = _first_cookies(port)
    page = lambda: json.loads(_http(port, "GET", "/", cookies, headers=_inertia_headers(cookies, version))[1])
    page()
    for _ in range(iterations):
        s, _, ms = _http(port, "POST", "/completions", cookies, {"id": todo["id"], "hash": todo["hash"]}, _inertia_headers(cookies, version))
        t0 = time.perf_counter(); after = page(); get_ms = (time.perf_counter() - t0) * 1000
        undo = next((o.get("undo") for o in _walk(after) if o.get("undo")), None)
        with lock:
            if s in (302, 303) and undo: res["tick_post"].append(ms); res["tick_cycle"].append(ms + get_ms)
            else: res["fail"].append({"step": "tick", "status": s}); continue
        s, _, ms = _http(port, "POST", "/undo", cookies, {"sha": undo}, _inertia_headers(cookies, version))
        t0 = time.perf_counter(); after = page(); get_ms = (time.perf_counter() - t0) * 1000
        with lock:
            if s in (302, 303) and not any(o.get("error") for o in _walk(after)):
                res["undo_post"].append(ms); res["undo_cycle"].append(ms + get_ms)
            else: res["fail"].append({"step": "undo", "status": s})

def _worker_loco(port, todo, iterations, res, lock):
    cookies = _first_cookies(port)
    def flash():
        v = cookies.get("cockpit_flash")
        if not v: return {}
        return json.loads(base64.urlsafe_b64decode(v + "=" * (-len(v) % 4)))
    for _ in range(iterations):
        s, _, ms = _http(port, "POST", "/completions", cookies, {"id": todo["id"], "hash": todo["hash"], "back": "/"}, form=True)
        toast = flash()
        t0 = time.perf_counter(); gs, _, _ = _http(port, "GET", "/", cookies); get_ms = (time.perf_counter() - t0) * 1000
        undo = toast.get("undo")
        with lock:
            if s == 303 and undo and gs == 200: res["tick_post"].append(ms); res["tick_cycle"].append(ms + get_ms)
            else: res["fail"].append({"step": "tick", "status": s, "toast": toast}); continue
        s, _, ms = _http(port, "POST", "/undo", cookies, {"sha": undo, "back": "/"}, form=True)
        toast = flash()
        t0 = time.perf_counter(); gs, _, _ = _http(port, "GET", "/", cookies); get_ms = (time.perf_counter() - t0) * 1000
        with lock:
            if s == 303 and not toast.get("error") and gs == 200: res["undo_post"].append(ms); res["undo_cycle"].append(ms + get_ms)
            else: res["fail"].append({"step": "undo", "status": s, "toast": toast})

async def _worker_phoenix(port, todo, iterations, res, lock):
    import websockets
    cookies = {}
    s, b, _ = _http(port, "GET", "/", cookies)
    page = b.decode()
    csrf = re.search(r'<meta name="csrf-token" content="([^"]+)"', page).group(1)
    m = re.search(r'<div[^>]*id="(phx-[^"]+)"[^>]*data-phx-main[^>]*>', page) or re.search(r'<div[^>]*data-phx-main[^>]*id="(phx-[^"]+)"', page)
    tag = m.group(0)
    lv_id = m.group(1)
    sess = H.unescape(re.search(r'data-phx-session="([^"]+)"', tag).group(1))
    static = H.unescape(re.search(r'data-phx-static="([^"]+)"', tag).group(1))
    url = f"ws://127.0.0.1:{port}/live/websocket?" + urllib.parse.urlencode({"_csrf_token": csrf, "vsn": "2.0.0"})
    cookie_hdr = "; ".join(f"{k}={v}" for k, v in cookies.items())
    topic = f"lv:{lv_id}"; ref = [1]; join_ref = ["1"]

    class Crashed(Exception):
        pass

    async with websockets.connect(url, additional_headers={"Cookie": cookie_hdr, "Origin": "https://127.0.0.1"},
                                  max_size=None, ping_interval=None) as ws:
        async def call(event, payload):
            ref[0] += 1; r = str(ref[0])
            await ws.send(json.dumps([join_ref[0], r, topic, event, payload]))
            while True:
                msg = json.loads(await asyncio.wait_for(ws.recv(), 30))
                if msg[2] == topic and msg[3] in ("phx_error", "phx_close") and msg[0] == join_ref[0]:
                    raise Crashed(msg[3])  # the LiveView process died: the browser would rejoin
                if msg[1] == r and msg[3] == "phx_reply": return msg[4]

        async def join():
            join_ref[0] = str(ref[0] + 1)
            t0 = time.perf_counter()
            rep = await call("phx_join", {"url": f"http://127.0.0.1:{port}/", "params": {"_csrf_token": csrf, "_mounts": 0},
                                          "session": sess, "static": static})
            assert rep.get("status") == "ok", rep
            with lock: res.setdefault("join", []).append((time.perf_counter() - t0) * 1000)

        await join()
        for _ in range(iterations):
            try:
                t0 = time.perf_counter()
                rep = await call("event", {"type": "click", "event": "tick", "value": {"id": todo["id"], "hash": todo["hash"]}})
                ms = (time.perf_counter() - t0) * 1000
            except Crashed as e:
                with lock: res["fail"].append({"step": "tick", "liveview": str(e)})
                await join(); continue
            blob = json.dumps(rep)
            mm = re.search(r'phx-value-sha=\\"([0-9a-f]{7,40})\\"', blob) or re.search(r'"([0-9a-f]{40})"', blob)
            undo = mm.group(1) if mm else None
            with lock:
                if rep.get("status") == "ok" and undo: res["tick_cycle"].append(ms)
                else: res["fail"].append({"step": "tick", "reply": blob[:300]}); continue
            try:
                t0 = time.perf_counter()
                rep = await call("event", {"type": "click", "event": "undo", "value": {"sha": undo}})
                ms = (time.perf_counter() - t0) * 1000
            except Crashed as e:
                with lock: res["fail"].append({"step": "undo", "liveview": str(e)})
                await join(); continue
            with lock:
                if rep.get("status") == "ok" and "Annul" in json.dumps(rep, ensure_ascii=False): res["undo_cycle"].append(ms)
                else: res["fail"].append({"step": "undo", "reply": json.dumps(rep)[:300]})


def _guard(target):
    """Run a worker; an unexpected exception is a failure, not a silent thread death."""
    def run(port, todo, iterations, res, lock, *extra):
        try:
            target(port, todo, iterations, res, lock, *extra)
        except Exception as e:  # noqa: BLE001
            with lock: res["fail"].append({"step": "worker", "exception": repr(e)[:300]})
    return run

def run(app, port, brain, conc, iterations=60):
    res = {"tick_post": [], "undo_post": [], "tick_cycle": [], "undo_cycle": [], "fail": []}
    lock = threading.Lock()
    if app in ("go", "rust"):
        c = http.client.HTTPConnection("127.0.0.1", port, timeout=10); c.request("GET", "/"); body = c.getresponse().read().decode()
        version = json.loads(H.unescape(re.search(r"<script[^>]*data-page[^>]*>(.*?)</script>", body, re.S).group(1)))["version"] or ""
        picks = _pick(_todos_inertia(port, version), conc, app)
        target, extra = _worker_inertia, (version,)
    elif app == "loco":
        _, b, _ = _http(port, "GET", "/", {})
        picks = _pick(_todos_html(b.decode(), LOCO_RE), conc, app)
        target, extra = _worker_loco, ()
    else:
        _, b, _ = _http(port, "GET", "/", {})
        picks = _pick(_todos_html(b.decode(), PHX_RE), conc, app)
        target = lambda *a: asyncio.run(_worker_phoenix(*a)); extra = ()
    t0 = time.perf_counter()
    ths = [threading.Thread(target=_guard(target), args=(port, p, iterations, res, lock, *extra)) for p in picks]
    for t in ths: t.start()
    for t in ths: t.join()
    wall = time.perf_counter() - t0
    ok = len(res["tick_cycle"]) + len(res["undo_cycle"])
    out = {"app": app, "concurrency": conc, "iterations_per_worker": iterations, "wall_s": wall, "writes_ok": ok,
           "failures": len(res["fail"]), "fail_samples": res["fail"][:5], "writes_per_s": ok / wall,
           "sample_ids": [p["id"] for p in picks]}
    for k in ("tick_post", "undo_post", "tick_cycle", "undo_cycle"):
        out[k + "_ms"] = _stats(res[k])
    if res.get("join"): out["ws_join_ms"] = _stats(res["join"])
    return out
