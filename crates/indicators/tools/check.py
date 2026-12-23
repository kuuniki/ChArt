"""Checks the Rust indicators against two independent sources on real candles.

1. Plain list-at-a-time rewrites of the documented Pine formulas (no shared code, no streaming).
2. TA-Lib, compared on the last 500 bars because its recursive averages are seeded differently.

Usage: pip install numpy TA-Lib; cargo build --release -p wickit-indicators --examples
       python3 check.py bars.csv TF_SECS     (lines t,o,h,l,c,v, 1000+ bars)
       python3 check.py ../tests/bars.csv 3600 --golden > ../tests/golden.json
"""
import datetime as dt
import json
import math
import pathlib
import subprocess
import sys

import numpy as np
import talib

CSV, TF = sys.argv[1], int(sys.argv[2])
DUMP = pathlib.Path(__file__).parents[3] / "target/release/examples/dump"
T, O, H, L, C, V = np.loadtxt(CSV, delimiter=",").T
N, NA = len(C), float("nan")
PIVOT = "Day" if TF < 3600 else "Week"


def rust(id, **settings):
    text = subprocess.run([DUMP, id, json.dumps(settings), str(TF)], stdin=open(CSV), capture_output=True, text=True, check=True).stdout
    return np.array([[float(x) for x in row.split(",")] for row in text.split()]).T


def roll(f, *cols, n):
    """f over the last n values of each column; NaN until n real values exist."""
    out = np.full(N, NA)
    for i in range(n - 1, N):
        w = [c[i - n + 1 : i + 1] for c in cols]
        if not any(np.isnan(x).any() for x in w):
            out[i] = f(*w)
    return out


def sma(x, n): return roll(np.mean, x, n=n)
def wma(x, n): return roll(lambda w: np.average(w, weights=np.arange(1, n + 1)), x, n=n)
def total(x, n): return roll(np.sum, x, n=n)
def top(x, n): return roll(np.max, x, n=n)
def low(x, n): return roll(np.min, x, n=n)
def lag(x, n=1): return np.concatenate([np.full(n, NA), x[:-n]])


def smooth(x, n, a):
    out, seed = np.full(N, NA), sma(x, n)
    for i in range(N):
        before = out[i - 1] if i else NA
        out[i] = seed[i] if math.isnan(before) else a * x[i] + (1 - a) * before
    return out


def ema(x, n): return smooth(x, n, 2 / (n + 1))
def rma(x, n): return smooth(x, n, 1 / n)


def rsi(x, n):
    d = x - lag(x)
    up, down = rma(np.where(np.isnan(d), NA, np.maximum(d, 0)), n), rma(np.where(np.isnan(d), NA, np.maximum(-d, 0)), n)
    return 100 - 100 / (1 + up / down)


def stoch(x, h, l, n): return 100 * (x - low(l, n)) / (top(h, n) - low(l, n))


def true_range(first):
    c = lag(C)
    tr = np.maximum(H - L, np.maximum(abs(H - c), abs(L - c)))
    tr[0] = H[0] - L[0] if first else NA
    return tr


def supertrend(n, k):
    a = rma(true_range(True), n)
    up, dn, d, st = np.full(N, NA), np.full(N, NA), np.full(N, NA), np.full(N, NA)
    for i in range(N):
        u, l = (H[i] + L[i]) / 2 + k * a[i], (H[i] + L[i]) / 2 - k * a[i]
        pu, pl = (np.nan_to_num(up[i - 1]), np.nan_to_num(dn[i - 1])) if i else (0, 0)
        pc = C[i - 1] if i else NA
        dn[i] = l if l > pl or pc < pl else pl
        up[i] = u if u < pu or pc > pu else pu
        if i == 0 or math.isnan(a[i - 1]):
            d[i] = 1
        elif st[i - 1] == pu:
            d[i] = -1 if C[i] > up[i] else 1
        else:
            d[i] = 1 if C[i] < dn[i] else -1
        st[i] = dn[i] if d[i] == -1 else up[i]
        if math.isnan(a[i]):
            d[i] = NA
    return [np.where(d == -1, st, NA), np.where(d == 1, st, NA), d]


def sar(start, inc, top_):
    out, below, ext, acc = np.full(N, NA), False, NA, NA
    for i in range(1, N):
        first, r = False, out[i - 1]
        if i == 1:
            below = C[1] > C[0]
            ext, r = (H[1], L[0]) if below else (L[1], H[0])
            first, acc = True, start
        r += acc * (ext - r)
        if below and r > L[i]:
            first, below, r, ext, acc = True, False, max(H[i], ext), L[i], start
        elif not below and r < H[i]:
            first, below, r, ext, acc = True, True, min(L[i], ext), H[i], start
        if not first:
            if below and H[i] > ext:
                ext, acc = H[i], min(acc + inc, top_)
            if not below and L[i] < ext:
                ext, acc = L[i], min(acc + inc, top_)
        near = range(max(0, i - 2), i)
        r = min([r] + [L[j] for j in near]) if below else max([r] + [H[j] for j in near])
        out[i] = r
    return out


def kama(x, n, f, s):
    er = abs(x - lag(x, n)) / total(abs(x - lag(x)), n)
    a = (er * (2 / (f + 1) - 2 / (s + 1)) + 2 / (s + 1)) ** 2
    out = np.full(N, NA)
    for i in range(n, N):
        before = x[i] if math.isnan(out[i - 1]) else out[i - 1]
        out[i] = a[i] * x[i] + (1 - a[i]) * before
    return out


def dmi(n, s):
    up, dn = H - lag(H), lag(L) - L
    up, dn = (np.round(x, 9) for x in (up, dn))  # as Pine does before it compares
    na = np.isnan(up)
    tr = rma(true_range(False), n)
    p = 100 * rma(np.where(na, NA, np.where((up > dn) & (up > 0), up, 0)), n) / tr
    m = 100 * rma(np.where(na, NA, np.where((dn > up) & (dn > 0), dn, 0)), n) / tr
    return [100 * rma(abs(p - m) / (p + m), s), p, m]


def aroon(n):
    since = lambda x, best: roll(lambda w: 100 * max(j for j in range(n + 1) if w[j] == best(w)) / n, x, n=n + 1)
    return [since(H, np.max), since(L, np.min)]


def periods(kind):
    def key(t):
        d = dt.datetime.fromtimestamp(t, dt.timezone.utc)
        return {"Day": d.date(), "Week": d.isocalendar()[:2], "Month": (d.year, d.month)}[kind]
    keys, groups = [key(t) for t in T], []
    for i, k in enumerate(keys):
        if i == 0 or k != keys[i - 1]:
            groups.append([])
        groups[-1].append(i)
    # Drop the first period when its beginning is not in the data.
    d = dt.datetime.fromtimestamp(T[0], dt.timezone.utc)
    at_start = T[0] % 86400 == 0 and {"Day": True, "Week": d.weekday() == 0, "Month": d.day == 1}[kind]
    return groups if at_start else groups[1:]


def vwap(kind, mult):
    out, x = np.full((3, N), NA), (H + L + C) / 3
    for g in periods(kind):
        for j in range(1, len(g) + 1):
            i = g[:j]
            if V[i].sum():
                m = np.average(x[i], weights=V[i])
                dev = mult * math.sqrt(np.average((x[i] - m) ** 2, weights=V[i]))
                out[:, i[-1]] = m, m + dev, m - dev
    return out


def pivots(kind):
    out, groups = np.full((11, N), NA), periods(kind)
    for a, b in zip(groups, groups[1:]):
        h, l, c = H[a].max(), L[a].min(), C[a[-1]]
        p = (h + l + c) / 3
        out[:, b] = np.array([p, p * 2 - l, p + h - l, p * 2 + h - 2 * l, p * 3 + h - 3 * l, p * 4 + h - 4 * l,
                              p * 2 - h, p - h + l, p * 2 - 2 * h + l, p * 3 - 3 * h + l, p * 4 - 4 * h + l])[:, None]
    return out


def channel(n):
    def fit(w):
        s, b = np.polyfit(np.arange(n) - (n - 1) / 2, w, 1)
        line = b + s * (np.arange(n) - (n - 1) / 2)
        return line[-1], math.sqrt(((w - line) ** 2).sum() / (n - 1)), s, np.corrcoef(np.arange(n), w)[0, 1]
    e, d, s, r = np.array([fit(C[i - n + 1 : i + 1]) if i >= n - 1 else (NA,) * 4 for i in range(N)]).T
    return [e, e + 2 * d, e - 2 * d, s, r]


def uo(a, b, c):
    p = lag(C)
    bp, tr = C - np.minimum(L, p), np.maximum(H, p) - np.minimum(L, p)
    f = lambda n: total(bp, n) / total(tr, n)
    return 100 * (4 * f(a) + 2 * f(b) + f(c)) / 7


def bands(mid, w): return [mid, mid + w, mid - w]


e, hl2, tp = ema, (H + L) / 2, (H + L + C) / 3
flow = (2 * C - L - H) / np.where(H == L, 1, H - L) * V
d = np.nan_to_num(C - lag(C))
tpd = tp - lag(tp)
atr10 = rma(true_range(True), 10)
macd = e(C, 12) - e(C, 26)
k = sma(stoch(rsi(C, 14), rsi(C, 14), rsi(C, 14), 14), 3)
mid = lambda n: (top(H, n) + low(L, n)) / 2
mf = lambda s: total(np.where(np.isnan(tpd), NA, np.where(tpd * s > 0, tp * V, 0)), 14)



def fair_value_gaps(size, n):
    """A gap ends when a bar trades through it."""
    atr, out = rma(true_range(True), n), np.full((6, N), NA)
    open_gaps = []
    for i in range(2, N):
        for g in open_gaps:
            up, top_, bottom, seen = g
            if (L[i] < top_ if up else H[i] > bottom) and not seen:
                out[4 if up else 5][i], g[3] = 1, True
        open_gaps = [g for g in open_gaps if not (L[i] < g[2] if g[0] else H[i] > g[1])]
        for up, top_, bottom in ((True, L[i], H[i - 2]), (False, L[i - 2], H[i])):
            if top_ > bottom and top_ - bottom >= size * atr[i]:
                out[2 if up else 3][i] = 1
                open_gaps.append([up, top_, bottom, False])
    return list(out)


def structure(side):
    """A level breaks when a bar closes past it."""
    out, trend, level = np.full((6, N), NA), 0, {1: None, -1: None}
    for i in range(N):
        for way in (1, -1):
            if level[way] is not None and (C[i] - level[way]) * way > 0:
                out[3 if way > 0 else 4][i], level[way], trend = 1, None, way
        m = i - side
        for way, x in ((1, H), (-1, -L)):
            if m >= side and x[m] >= x[m - side:m].max() and x[m] > x[m + 1:i + 1].max():
                level[way] = x[m] * way
        out[5][i] = trend
    return list(out)


PINE = {
    "fvg": fair_value_gaps(0.25, 14), "structure": structure(5),
    "sma": [sma(C, 9)], "ema": [e(C, 9)], "rma": [rma(C, 7)], "wma": [wma(C, 9)],
    "hma": [wma(2 * wma(C, 4) - wma(C, 9), 3)], "vwma": [sma(C * V, 20) / sma(V, 20)],
    "dema": [2 * e(C, 9) - e(e(C, 9), 9)], "tema": [3 * e(C, 9) - 3 * e(e(C, 9), 9) + e(e(e(C, 9), 9), 9)],
    "kama": [kama(C, 10, 2, 30)], "lsma": [channel(25)[0]],
    "bb": bands(sma(C, 20), 2 * roll(np.std, C, n=20)), "kc": bands(e(C, 20), 2 * atr10),
    "donchian": [mid(20), top(H, 20), low(L, 20)], "linreg": channel(100),
    "supertrend": supertrend(10, 3), "psar": [sar(0.02, 0.02, 0.2)],
    "ichimoku": [mid(9), mid(26), (mid(9) + mid(26)) / 2, mid(52), C],
    "pivots": pivots(PIVOT), "adx": dmi(14, 14), "aroon": aroon(14),
    "rsi": [rsi(C, 14), sma(rsi(C, 14), 14)],
    "stoch": [stoch(C, H, L, 14), sma(stoch(C, H, L, 14), 3)], "stochrsi": [k, sma(k, 3)],
    "macd": [macd - e(macd, 9), macd, e(macd, 9)],
    "cci": [(tp - sma(tp, 20)) / (0.015 * roll(lambda w: abs(w - w.mean()).mean(), tp, n=20))],
    "willr": [100 * (C - top(H, 14)) / (top(H, 14) - low(L, 14))],
    "roc": [100 * (C - lag(C, 9)) / lag(C, 9)], "mom": [C - lag(C, 10)],
    "ao": [sma(hl2, 5) - sma(hl2, 34)],
    "trix": [1e4 * (e(e(e(np.log(C), 18), 18), 18) - lag(e(e(e(np.log(C), 18), 18), 18)))],
    "uo": [uo(7, 14, 28)], "atr": [rma(true_range(True), 14)],
    "chop": [100 * np.log10(total(true_range(True), 14) / (top(H, 14) - low(L, 14))) / math.log10(14)],
    "zscore": [(C - sma(C, 20)) / roll(np.std, C, n=20)], "volume": [V, sma(V, 20)],
    "vwap": vwap("Day", 1), "obv": [np.cumsum(np.sign(d) * V)],
    "mfi": [100 - 100 / (1 + mf(1) / mf(-1))], "cmf": [total(flow, 20) / total(V, 20)], "ad": [np.cumsum(flow)],
}

ta = talib
bb = ta.BBANDS(C, 20, 2, 2)
fastk = ta.STOCHF(H, L, C, 14, 3)
arn = ta.AROON(H, L, 14)
mac = ta.MACD(C, 12, 26, 9)
# No SAR here: TA-Lib limits it to the last two bars before testing for a reversal, Pine afterwards.
TALIB = {
    "sma": [ta.SMA(C, 9)], "ema": [ta.EMA(C, 9)], "wma": [ta.WMA(C, 9)], "dema": [ta.DEMA(C, 9)], "tema": [ta.TEMA(C, 9)],
    "kama": [ta.KAMA(C, 10)], "lsma": [ta.LINEARREG(C, 25)], "bb": [bb[1], bb[0], bb[2]],
    "adx": [ta.ADX(H, L, C, 14), ta.PLUS_DI(H, L, C, 14), ta.MINUS_DI(H, L, C, 14)], "aroon": [arn[1], arn[0]],
    "rsi": [ta.RSI(C, 14)], "stoch": list(fastk), "macd": [mac[2], mac[0], mac[1]], "cci": [ta.CCI(H, L, C, 20)],
    "willr": [ta.WILLR(H, L, C, 14)], "roc": [ta.ROC(C, 9)], "mom": [ta.MOM(C, 10)], "uo": [ta.ULTOSC(H, L, C)],
    "atr": [ta.ATR(H, L, C, 14)], "mfi": [ta.MFI(H, L, C, V, 14)], "obv": [ta.OBV(C, V) - V[0]], "ad": [ta.AD(H, L, C, V)],
}


def worst(a, b, scale):
    if np.isnan(a).all() and np.isnan(b).all():
        return 0.0  # Shapes have no column of values.
    if (np.isnan(a) != np.isnan(b)).any():
        i = int(np.argmax(np.isnan(a) != np.isnan(b)))
        return f"value/no value differs at bar {i}"
    return float(np.nanmax(abs(a - b)) / scale)


if "--golden" in sys.argv:
    # Expected values for tests/golden.rs, from the plain formulas only.
    rows = [300, N - 1]
    print(json.dumps({id: [[None if math.isnan(c[i]) else float(c[i]) for c in cols] for i in rows] for id, cols in PINE.items()}))
    sys.exit()

bad = 0
for id in PINE:
    settings = {"period": PIVOT} if id == "pivots" else {}
    got, line = rust(id, **settings), f"{id:<11}"
    for name, ref, tail, limit in (("pine", PINE, 0, 1e-9), ("ta-lib", TALIB, N - 500, 1e-6)):
        if id not in ref:
            continue
        errs = [worst(g[tail:], r[tail:], max(1.0, np.nanmax(abs(r)) if (~np.isnan(r)).any() else 1)) for g, r in zip(got, ref[id])]
        ok = all(isinstance(x, float) and x < limit for x in errs)
        bad += not ok
        shown = f"{max(errs):.1e}" if ok else str(errs)
        line += f"  {name} {'ok ' if ok else 'DIFFERS '}{shown}"
    print(line)
print(f"{N} bars, {bad} differences")
sys.exit(bad > 0)
