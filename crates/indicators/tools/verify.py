"""Second, separately written reference for every indicator, taken from the Pine manual's definitions
(`pine_sar`, `pine_supertrend`, ...) and the source of TradingView's built-in scripts.

    cargo build --release -p wickit-indicators --examples
    python3 verify.py 900 15m.csv 14400 4h.csv 86400 1d.csv      compare on candles t,o,h,l,c,v
    python3 verify.py --edges                                     compare on awkward made-up series
    python3 verify.py --fixture 900 15m.csv ... > ../tests/reference.json

Each case runs the default settings and several others. Every bar is compared.
"""
import datetime as dt
import json
import math
import os
import pathlib
import subprocess
import sys

import numpy as np

NA = float("nan")
DUMP = pathlib.Path(__file__).resolve().parents[3] / "target/release/examples/dump"
np.seterr(all="ignore")


def isna(x): return x != x
def nz(x, y=0.0): return y if isna(x) else x
def div(a, b): return a / b if b else NA


# --- ta.* on whole columns -------------------------------------------------------------------------
def windows(x, n):
    """For each bar the last n values that are not na, or None while there are fewer."""
    kept = []
    for v in x:
        if not isna(v):
            kept.append(v)
        yield np.array(kept[-n:]) if len(kept) >= n else None


def over(x, n, f): return np.array([NA if w is None else f(w) for w in windows(x, n)])
def sma(x, n): return over(x, n, lambda w: math.fsum(w) / n)
def msum(x, n): return over(x, n, math.fsum)
def highest(x, n): return over(x, n, max)
def lowest(x, n): return over(x, n, min)
def wma(x, n): return over(x, n, lambda w: math.fsum(w * np.arange(1, n + 1)) / (n * (n + 1) / 2))
def stdev(x, n): return over(x, n, lambda w: 0.0 if max(w) == min(w) else math.sqrt(np.var(w)))


def recursive(x, n, alpha):
    seed, out = sma(x, n), []
    for i, v in enumerate(x):
        last = out[-1] if out else NA
        out.append(seed[i] if isna(last) else last if isna(v) else last + alpha * (v - last))
    return np.array(out)


def ema(x, n): return recursive(x, n, 2 / (n + 1))
def rma(x, n): return recursive(x, n, 1 / n)
def shift(x, n=1): return np.array([x[i - n] if i >= n else NA for i in range(len(x))])
def change(x, n=1): return x - shift(x, n)
def cum(x): return np.cumsum([nz(v) for v in x])
def pick(*f): return dict(zip(("SMA", "EMA", "RMA", "WMA", "VWMA"), f))


def linreg(x, n, offset=0):
    """(value `offset` bars back, slope, deviation with n - 1, r)"""
    i = np.arange(n) - (n - 1) / 2

    def fit(w):
        m = math.fsum(w) / n
        slope = math.fsum(i * (w - m)) / math.fsum(i * i) if n > 1 else 0.0
        rest = w - m - slope * i
        flat = max(w) == min(w)
        r = 0.0 if flat else math.fsum(i * (w - m)) / math.sqrt(math.fsum(i * i) * math.fsum((w - m) ** 2))
        dev = math.sqrt(math.fsum(rest * rest) / max(n - 1, 1))
        return m + slope * ((n - 1) / 2 - offset), slope, dev, r

    return np.array([(NA,) * 4 if w is None else fit(w) for w in windows(x, n)]).T


class Ref:
    def __init__(self, bars, tf):
        # Bars without prices do not exist; unknown volume counts as none.
        bars = np.array(bars, dtype=float).reshape(-1, 6)
        self.keep = np.isfinite(bars[:, 1:5]).all(axis=1)
        b = bars[self.keep]
        self.n, self.tf = len(b), tf
        self.t, self.o, self.h, self.l, self.c = (b[:, k].copy() for k in range(5))
        self.v = np.where(np.isfinite(b[:, 5]), b[:, 5], 0.0)
        o, h, l, c = self.o, self.h, self.l, self.c
        self.src = {"open": o, "high": h, "low": l, "close": c, "hl2": (h + l) / 2, "hlc3": (h + l + c) / 3,
                    "ohlc4": (o + h + l + c) / 4, "hlcc4": (h + l + c + c) / 4}

    def run(self, id, given):
        cols = getattr(self, id)(**given)
        full = np.full((len(cols), len(self.keep)), NA)
        for k, col in enumerate(cols):
            full[k, self.keep] = np.where(np.isfinite(col), col, NA)
        return full

    def ma(self, name, x, n): return self.vwma_(x, n) if name == "VWMA" else pick(sma, ema, rma, wma)[name](x, n)
    def vwma_(self, x, n):
        vol = np.where(np.isnan(x), NA, self.v)
        return sma(x * self.v, n) / sma(vol, n)

    def tr(self, handle_na):
        p = shift(self.c)
        r = [max(h - l, abs(h - q), abs(l - q)) if not isna(q) else (h - l if handle_na else NA) for h, l, q in zip(self.h, self.l, p)]
        return np.array(r)

    def atr_(self, n): return rma(self.tr(True), n)

    # averages
    def sma(self, length=9, source="close"): return [sma(self.src[source], length)]
    def ema(self, length=9, source="close"): return [ema(self.src[source], length)]
    def rma(self, length=7, source="close"): return [rma(self.src[source], length)]
    def wma(self, length=9, source="close"): return [wma(self.src[source], length)]
    def vwma(self, length=20, source="close"): return [self.vwma_(self.src[source], length)]
    def lsma(self, length=25, offset=0, source="close"): return [linreg(self.src[source], length, offset)[0]]

    def hma(self, length=9, source="close"):
        x = self.src[source]
        return [wma(2 * wma(x, length // 2) - wma(x, length), int(math.sqrt(length)))]

    def dema(self, length=9, source="close"):
        a = ema(self.src[source], length)
        return [2 * a - ema(a, length)]

    def tema(self, length=9, source="close"):
        a = ema(self.src[source], length)
        b = ema(a, length)
        return [3 * (a - b) + ema(b, length)]

    def kama(self, length=10, fast=2, slow=30, source="close"):
        x = self.src[source]
        mom, vol, k, out = abs(change(x, length)), msum(abs(change(x)), length), NA, []
        for i in range(self.n):
            if i >= length:
                er = div(mom[i], vol[i]) if vol[i] else 0.0
                a = (er * (2 / (fast + 1) - 2 / (slow + 1)) + 2 / (slow + 1)) ** 2
                k = a * x[i] + (1 - a) * nz(k, x[i])
            out.append(k)
        return [np.array(out)]

    # bands
    def bb(self, length=20, ma="SMA", mult=2.0, source="close"):
        x = self.src[source]
        m, d = self.ma(ma, x, length), mult * stdev(x, length)
        return [m, m + d, m - d]

    def kc(self, length=20, mult=2.0, ma="EMA", range="Average true range", atr=10, source="close"):
        m = self.ma(ma, self.src[source], length)
        w = {"True range": lambda: self.tr(True), "Average true range": lambda: self.atr_(atr), "Range": lambda: rma(self.h - self.l, length)}[range]()
        return [m, m + mult * w, m - mult * w]

    def mid(self, n): return (highest(self.h, n) + lowest(self.l, n)) / 2
    def donchian(self, length=20): return [self.mid(length), highest(self.h, length), lowest(self.l, length)]

    def linreg(self, length=100, upper=2.0, lower=2.0, source="close"):
        end, slope, dev, r = linreg(self.src[source], length)
        return [end, end + upper * dev, end - lower * dev, slope, r]

    # trend
    def supertrend(self, atr=10, factor=3.0):
        """pine_supertrend; the built-in script hides the first bar and the warm-up."""
        a, c, out = self.atr_(atr), self.c, []
        up0 = lo0 = st0 = NA
        for i in range(self.n):
            s = (self.h[i] + self.l[i]) / 2
            up, lo = s + factor * a[i], s - factor * a[i]
            pl, pu, pc = nz(lo0), nz(up0), c[i - 1] if i else NA
            eps = 1e-12 * abs(self.h[i])  # Pine rounds both sides of a comparison
            lo = lo if lo > pl or pc < pl - eps else pl
            up = up if up < pu or pc > pu + eps else pu
            if i == 0 or isna(a[i - 1]):
                d = 1
            elif abs(st0 - pu) <= eps:
                d = -1 if c[i] > up + eps else 1
            else:
                d = 1 if c[i] < lo - eps else -1
            st = lo if d == -1 else up
            up0, lo0, st0 = up, lo, st
            out.append((NA,) * 3 if isna(a[i]) or i == 0 else (st if d < 0 else NA, st if d > 0 else NA, d))
        return np.array(out).reshape(-1, 3).T

    def psar(self, start=0.02, step=0.02, max=0.2):
        """pine_sar. Pine compares with a tolerance, so touching the stop is not a reversal."""
        h, l, c, out = self.h, self.l, self.c, []
        big, small = np.fmax, np.fmin
        res = ext = acc = NA
        long = False
        for i in range(self.n):
            first, eps = False, 1e-12 * abs(h[i])
            if i == 1:
                long = c[1] > c[0]
                ext, res = (h[1], l[0]) if long else (l[1], h[0])
                first, acc = True, start
            res = res + acc * (ext - res)
            if long:
                if res > l[i] + eps:
                    first, long, res, ext, acc = True, False, big(h[i], ext), l[i], start
            elif res < h[i] - eps:
                first, long, res, ext, acc = True, True, small(l[i], ext), h[i], start
            if not first:
                if long and h[i] > ext:
                    ext, acc = h[i], small(acc + step, max)
                if not long and l[i] < ext:
                    ext, acc = l[i], small(acc + step, max)
            if i:
                back = [k for k in (i - 1, i - 2) if k >= 0]
                res = min([res] + [l[k] for k in back]) if long else [res, *(h[k] for k in back)][np.argmax([res, *(h[k] for k in back)])]
            out.append(res if i else NA)
            if not i:
                res = NA
        return [np.array(out)]

    def ichimoku(self, conversion=9, base=26, span=52, shift=26):
        a, b = self.mid(conversion), self.mid(base)
        return [a, b, (a + b) / 2, self.mid(span), self.c]

    def key(self, i, period, open_hour):
        day = dt.datetime.fromtimestamp(self.t[i] - (open_hour if open_hour < 12 else open_hour - 24) * 3600, dt.timezone.utc)
        midnight = day.replace(hour=0, minute=0, second=0)
        if period == "Week":
            first = midnight - dt.timedelta(days=day.weekday())
        elif period in ("Day", "Session"):
            first = midnight
        else:
            first = midnight.replace(day=1, month={"Month": day.month, "Quarter": (day.month + 2) // 3 * 3 - 2, "Year": 1}[period])
        return first, day == first

    def periods(self, period, open_hour):
        """Lists of bar numbers per calendar period; the first only if loaded from its start."""
        groups, last, whole = [], None, True
        for i in range(self.n):
            k, start = self.key(i, period, open_hour)
            if k != last:
                if last is None:
                    whole = start
                groups.append([])
            last = k
            groups[-1].append(i)
        return groups, whole

    def pivots(self, type="Traditional", period="Auto", open_hour=0):
        if period == "Auto":
            period = "Day" if self.tf <= 900 else "Week" if self.tf < 86400 else "Month"
        out = np.full((11, self.n), NA)
        groups, whole = self.periods(period, open_hour)
        for j in range(1, len(groups)):
            if j == 1 and not whole:
                continue
            g = groups[j - 1]
            O, H, L, C = self.o[g[0]], max(self.h[g]), min(self.l[g]), self.c[g[-1]]
            P, R = (H + L + C) / 3, H - L
            if type == "Traditional":
                r = [P * 2 - L, P + R, P * 2 + H - 2 * L, P * 3 + H - 3 * L, P * 4 + H - 4 * L]
                s = [P * 2 - H, P - R, P * 2 - 2 * H + L, P * 3 - 3 * H + L, P * 4 - 4 * H + L]
            elif type == "Fibonacci":
                r, s = ([P + d * k * R for k in (0.382, 0.618, 1)] for d in (1, -1))
            elif type == "Woodie":
                P = (H + L + 2 * self.o[groups[j][0]]) / 4
                r, s = [2 * P - L, P + R, H + 2 * (P - L), H + 2 * (P - L) + R], [2 * P - H, P - R, L - 2 * (H - P), L - 2 * (H - P) - R]
            elif type == "Classic":
                r, s = [2 * P - L, P + R, P + 2 * R, P + 3 * R], [2 * P - H, P - R, P - 2 * R, P - 3 * R]
            elif type == "DM":
                X = H + L + 2 * C if O == C else 2 * H + L + C if C > O else 2 * L + H + C
                P, r, s = X / 4, [X / 2 - L], [X / 2 - H]
            else:
                r, s = ([C + d * 1.1 * R / k for k in (12, 6, 4, 2)] for d in (1, -1))
                r.append(div(H, L) * C)
                s.append(C - (r[4] - C))
            for i in groups[j]:
                out[:, i] = [P] + (r + [NA] * 5)[:5] + (s + [NA] * 5)[:5]
        return out

    def adx(self, smoothing=14, length=14):
        up, down, eps = change(self.h), -change(self.l), 1e-12 * abs(self.h)
        plus = np.where(np.isnan(up), NA, np.where((up > down + eps) & (up > eps), up, 0))
        minus = np.where(np.isnan(up), NA, np.where((down > up + eps) & (down > eps), down, 0))
        tr = rma(self.tr(False), length)

        def fixnan(x):
            last, out = NA, []
            for v in x:
                last = v if math.isfinite(v) else last
                out.append(last)
            return np.array(out)

        p, m = fixnan(100 * rma(plus, length) / tr), fixnan(100 * rma(minus, length) / tr)
        s = p + m
        return [100 * rma(abs(p - m) / np.where(s == 0, 1, s), smoothing), p, m]

    def aroon(self, length=14):
        """100 * (ta.highestbars(high, length + 1) + length) / length; the newest of equal extremes counts."""
        def f(x, best): return over(x, length + 1, lambda w: 100 * max(np.flatnonzero(w == best(w))) / length)
        return [f(self.h, max), f(self.l, min)]

    # momentum
    def rsi_(self, x, n):
        d = change(x)
        u, w = rma(np.where(np.isnan(d), NA, np.maximum(d, 0)), n), rma(np.where(np.isnan(d), NA, np.maximum(-d, 0)), n)
        return np.array([NA if isna(a) else 100.0 if b == 0 else 0.0 if a == 0 else 100 - 100 / (1 + a / b) for a, b in zip(u, w)])

    def rsi(self, length=14, source="close", ma="SMA", ma_length=14):
        r = self.rsi_(self.src[source], length)
        return [r, self.ma(ma, r, ma_length)]

    def stoch_(self, x, h, l, n):
        a, b = highest(h, n), lowest(l, n)
        # A range of a few rounding errors is no range.
        return np.where(a - b <= 1e-12 * np.maximum(abs(a), abs(b)), NA, 100 * (x - b) / (a - b))

    def stoch(self, k=14, smooth=1, d=3):
        a = sma(self.stoch_(self.c, self.h, self.l, k), smooth)
        return [a, sma(a, d)]

    def stochrsi(self, k=3, d=3, rsi=14, stoch=14, source="close"):
        r = self.rsi_(self.src[source], rsi)
        a = sma(self.stoch_(r, r, r, stoch), k)
        return [a, sma(a, d)]

    def macd(self, fast=12, slow=26, signal=9, ma="EMA", signal_ma="EMA", source="close"):
        x = self.src[source]
        m = self.ma(ma, x, fast) - self.ma(ma, x, slow)
        s = self.ma(signal_ma, m, signal)
        return [m - s, m, s]

    def cci(self, length=20, source="hlc3"):
        def f(w):
            m = math.fsum(w) / length
            return NA if max(w) == min(w) else (w[-1] - m) / (0.015 * math.fsum(abs(w - m)) / length)
        return [over(self.src[source], length, f)]

    def willr(self, length=14, source="close"):
        a, b = highest(self.h, length), lowest(self.l, length)
        return [100 * (self.src[source] - a) / (a - b)]

    def roc(self, length=9, source="close"): return [100 * change(self.src[source], length) / shift(self.src[source], length)]
    def mom(self, length=10, source="close"): return [change(self.src[source], length)]
    def ao(self, fast=5, slow=34): return [sma(self.src["hl2"], fast) - sma(self.src["hl2"], slow)]
    def trix(self, length=18): return [10000 * change(ema(ema(ema(np.log(self.c), length), length), length))]

    def uo(self, fast=7, middle=14, slow=28):
        p = shift(self.c)
        hi, lo = np.where(np.isnan(p), NA, np.maximum(self.h, p)), np.where(np.isnan(p), NA, np.minimum(self.l, p))
        a, b, c = (msum(self.c - lo, n) / msum(hi - lo, n) for n in (fast, middle, slow))
        return [100 * (4 * a + 2 * b + c) / 7]

    def atr(self, length=14, ma="RMA"): return [self.ma(ma, self.tr(True), length)]

    def chop(self, length=14):
        r = msum(self.atr_(1), length) / (highest(self.h, length) - lowest(self.l, length))
        return [100 * np.log10(r) / math.log10(length)]

    def zscore(self, length=20, source="close"):
        x = self.src[source]
        return [(x - sma(x, length)) / stdev(x, length)]

    # volume
    def volume(self, length=20, ma="SMA"): return [self.v, self.ma(ma, self.v, length)]

    def vwap(self, anchor="Session", mult=1.0, source="hlc3", open_hour=0):
        out, x = np.full((3, self.n), NA), self.src[source]
        groups, whole = self.periods(anchor, open_hour)
        for g in groups if whole else groups[1:]:
            v = xv = 0.0
            for j, i in enumerate(g):
                v += self.v[i]
                xv += x[i] * self.v[i]
                if v:
                    m, w = xv / v, g[: j + 1]
                    d = mult * math.sqrt(sum(self.v[w] * (x[w] - m) ** 2) / v)
                    out[:, i] = m, m + d, m - d
        return out

    def obv(self): return [cum(np.sign(change(self.c)) * self.v)]

    def mfi(self, length=14, source="hlc3"):
        """Starts one bar later than ta.mfi, which counts the first bar as both inflow and outflow."""
        x, d = self.src[source], change(self.src[source])
        d = np.where(abs(d) <= 1e-12 * abs(x), 0, d)
        up, down = (msum(np.where(np.isnan(d), NA, np.where(s * d > 0, x * self.v, 0)), length) for s in (1, -1))
        return [np.where((down == 0) & (up != 0), 100, 100 - 100 / (1 + up / down))]

    def flow(self): return np.where(self.h == self.l, 0, (2 * self.c - self.l - self.h) / (self.h - self.l) * self.v)
    def cmf(self, length=20): return [msum(self.flow(), length) / msum(self.v, length)]
    def ad(self): return [cum(self.flow())]


# --- cases -----------------------------------------------------------------------------------------
def every(key, *values): return [{key: v} for v in values]


CASES = {
    **{id: [{}, {"length": 1}, {"length": 50, "source": "hlc3"}, {"length": 3, "source": "open"}] for id in ("sma", "ema", "rma", "wma", "vwma", "dema", "tema")},
    "hma": [{}, {"length": 2}, {"length": 55, "source": "hl2"}], "kama": [{}, {"length": 1}, {"length": 30, "fast": 5, "slow": 60, "source": "ohlc4"}],
    "lsma": [{}, {"length": 2}, {"length": 60, "offset": 7}, {"length": 14, "offset": -5}],
    "bb": [{}, {"length": 1}, *every("ma", "EMA", "RMA", "WMA", "VWMA"), {"length": 50, "mult": 0.75, "source": "hlcc4"}],
    "kc": [{}, {"ma": "SMA"}, *every("range", "True range", "Range"), {"length": 7, "atr": 30, "mult": 1.5}],
    "donchian": [{}, {"length": 1}, {"length": 55}], "linreg": [{}, {"length": 2}, {"length": 30, "upper": 1.0, "lower": 3.0, "source": "hl2"}],
    "supertrend": [{}, {"atr": 1, "factor": 1.0}, {"atr": 30, "factor": 0.5}, {"atr": 7, "factor": 20.0}],
    "psar": [{}, {"start": 0.5, "step": 0.5, "max": 0.9}, {"start": 0.25, "step": 0.25, "max": 0.13}, {"step": 0.0}],
    "ichimoku": [{}, {"conversion": 20, "base": 60, "span": 120, "shift": 30}],
    "pivots": [{}, *every("type", "Fibonacci", "Woodie", "Classic", "DM", "Camarilla"), *every("period", "Day", "Week", "Month", "Quarter", "Year"), {"period": "Week", "open_hour": 22}],
    "adx": [{}, {"smoothing": 5, "length": 30}, {"smoothing": 1, "length": 1}], "aroon": [{}, {"length": 1}, {"length": 50}],
    "rsi": [{}, {"length": 1}, *every("ma", "EMA", "RMA", "WMA", "VWMA"), {"length": 50, "ma_length": 5, "source": "high"}],
    "stoch": [{}, {"smooth": 3}, {"k": 1}, {"k": 40, "smooth": 4, "d": 9}], "stochrsi": [{}, {"k": 1, "d": 1, "rsi": 7, "stoch": 30}],
    "macd": [{}, {"ma": "SMA"}, {"signal_ma": "SMA"}, {"fast": 30, "slow": 10, "signal": 1, "source": "low"}],
    "cci": [{}, {"length": 1}, {"length": 50, "source": "close"}], "willr": [{}, {"length": 1}, {"length": 60, "source": "hl2"}],
    "roc": [{}, {"length": 1}, {"length": 60}], "mom": [{}, {"length": 1}, {"length": 60}], "ao": [{}, {"fast": 1, "slow": 2}], "trix": [{}, {"length": 1}, {"length": 5}],
    "uo": [{}, {"fast": 1, "middle": 2, "slow": 3}], "atr": [{}, {"length": 1}, *every("ma", "SMA", "EMA", "WMA")],
    "chop": [{}, {"length": 2}, {"length": 60}], "zscore": [{}, {"length": 2}, {"length": 90}],
    "volume": [{}, *every("ma", "EMA", "RMA", "WMA")],
    "vwap": [{}, *every("anchor", "Week", "Month", "Quarter", "Year"), {"open_hour": 5}, {"anchor": "Week", "open_hour": 22, "mult": 2.5}],
    "obv": [{}], "mfi": [{}, {"length": 1}, {"length": 60, "source": "close"}], "cmf": [{}, {"length": 1}, {"length": 60}], "ad": [{}],
}


def walk(n, seed, price=100.0, tick=0.01, vol=1.0, tf=3600, step=8):
    """Random candles on a price grid, coarse enough for many ties."""
    r, out, p = np.random.default_rng(seed), [], round(price / tick)
    for i in range(n):
        o, c = p, max(1, p + int(r.integers(-step, step + 1)))
        h, l = max(o, c) + int(r.integers(0, step)), max(1, min(o, c) - int(r.integers(0, step)))
        digits = max(0, round(-math.log10(tick)))
        out.append([1709103600 // tf * tf + i * tf, *(round(x * tick, digits) for x in (o, h, l, c)), float(vol * r.integers(0, 50))])
        p = c
    return out


def edges():
    base = walk(700, 1)
    flat = [b if i < 150 or i >= 600 else [b[0], *[base[150][1]] * 4, 5.0] for i, b in enumerate(base)]
    yield "flat stretch", 3600, flat
    yield "always flat", 3600, [[b[0], *[0.1] * 4, 3.0] for b in base[:300]]
    yield "no volume", 3600, [b[:5] + [0.0] for b in base]
    yield "volume stops for a while", 900, [b[:5] + [0.0 if 200 < i < 330 else b[5]] for i, b in enumerate(walk(600, 2, tf=900))]
    for n in (1, 2, 5, 15):
        yield f"{n} bars", 3600, base[:n]
    gaps = np.random.default_rng(3).random(700) < 0.1
    yield "bars without prices", 3600, [[b[0], *[NA] * 5] if gaps[i] or 300 < i < 340 or i < 3 else b for i, b in enumerate(base)]
    yield "bars without a volume", 3600, [b[:5] + [NA if gaps[i] else b[5]] for i, b in enumerate(base)]
    yield "one price missing", 3600, [b[:2] + [NA] + b[3:] if gaps[i] else b for i, b in enumerate(base)]
    yield "missing times", 14400, [b for i, b in enumerate(walk(1200, 4, tf=14400)) if not 100 < i < 160 and i % 11]
    yield "five decimal forex", 3600, walk(3000, 5, 1.1247, 1e-5)
    yield "tiny price", 3600, walk(900, 6, 1.2e-5, 1e-8, 1e9)
    yield "large price", 86400, walk(900, 7, 1e6, 0.01, 1e-4, 86400, 100000)
    yield "weekly", 604800, [[b[0] - 1709103600 // 604800 * 604800 + 1709510400, *b[1:]] for b in walk(400, 8, tf=604800)]


def rust(id, settings, tf, bars):
    text = "".join(f"{int(b[0])}," + ",".join(map(repr, map(float, b[1:]))) + "\n" for b in bars)
    out = subprocess.run([DUMP, id, json.dumps(settings), str(tf)], input=text, capture_output=True, text=True, check=True).stdout
    return [[float(x) for x in line.split(",")] for line in out.splitlines()]


def compare(name, tf, bars):
    ref, bad, count, top = Ref(bars, tf), 0, 0, 0.0
    prices = np.array(bars, dtype=float).reshape(-1, 6)[:, 1:5]
    price = np.nanmax(prices) if np.isfinite(prices).any() else 1.0
    for id, cases in CASES.items():
        for s in cases if ONLY in ("", id) else ():
            want = ref.run(id, s)
            got = np.array(rust(id, s, tf, bars)).reshape(-1, len(want)).T
            for k in range(len(want)):
                a, b = got[k], want[k]
                count += 1
                # Prices are compared relative to the price; the rest relative to the largest value of the line.
                size = np.nanmax(abs(b)) if np.isfinite(b).any() else 1.0
                unit = {"mom": price, "macd": price, "ao": price, "linreg": price, "atr": price}.get(id, 1.0 if size > 1e-3 else size)
                off = np.where(np.isnan(a) != np.isnan(b), np.inf, np.nan_to_num(abs(a - b))) / max(size, unit)
                worst = off.max(initial=0.0)
                if worst > 1e-9:
                    bad += 1
                    i = int(np.argmax(off > 1e-9))
                    print(f"  {name}: {id} {s} output {k}: {int((off > 1e-9).sum())} bars, first {i}: rust {a[i]!r}, reference {b[i]!r}")
                else:
                    top = max(top, worst)
    print(f"{name}: {len(bars)} bars, {count} lines, {bad} differ, largest accepted difference {top:.1e}")
    return bad


ONLY = os.environ.get("ONLY", "")  # one indicator, for a quick look


def number(x): return None if isna(x) else float(f"{x:.13g}")


if __name__ == "__main__":
    args = sys.argv[1:]
    mode = args.pop(0) if args and args[0].startswith("--") else ""
    data = [(pathlib.Path(f).stem, int(tf), np.loadtxt(f, delimiter=",").tolist()) for tf, f in zip(args[::2], args[1::2])]
    if mode == "--fixture":
        # The newest bars of each file and a few edge series, with every line at a handful of bars.
        chosen = [(n, tf, b[-240:]) for n, tf, b in data]
        chosen += [(n, tf, b[-240:] if n != "flat stretch" else b[100:340]) for n, tf, b in edges() if n in ("flat stretch", "bars without prices", "five decimal forex", "5 bars")]
        out = []
        for name, tf, bars in chosen:
            ref, at = Ref(bars, tf), sorted({i for i in (1, 2, 20, 77, 150, len(bars) - 1) if i < len(bars)})
            checks = [[id, s, [[number(c[i]) for c in cols] for i in at]] for id, cases in CASES.items() for s in cases for cols in [ref.run(id, s)]]
            out.append({"name": name, "tf": tf, "bars": [[int(b[0]), *map(number, b[1:])] for b in bars], "at": at, "checks": checks})
        text = ",\n".join('{"name":%s,"tf":%d,"at":%s,"bars":%s,"checks":[\n%s]}' % (
            json.dumps(x["name"]), x["tf"], x["at"], json.dumps(x["bars"], separators=(",", ":")),
            ",\n".join(json.dumps(c, separators=(",", ":")) for c in x["checks"])) for x in out)
        print(f"[{text}]")
        sys.exit()
    sys.exit(sum(compare(*d) for d in (edges() if mode == "--edges" else data)) > 0)
