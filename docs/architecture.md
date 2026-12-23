# Wickit architecture

Private, self-hosted charting. One Rust binary serves the web app, API and live feeds.
Target host: Synology NAS with a Celeron J4125 and little free memory. Budget: under 150 MB resident, container cap 256 MB.
Build for baseline x86-64 (no AVX/AVX2 flags). `scripts/deploy.sh` builds on the VM next to it and `scripts/nas.sh` installs on the NAS.

## Layout and ownership

| Path | What |
|---|---|
| `Cargo.toml` | workspace |
| `crates/core` | `wickit-core`: pure types, timeframe maths, bar aggregation. No I/O. Must compile to wasm32 |
| `crates/indicators` | `wickit-indicators`: every indicator, its settings, plots and colours. Pure maths, one bar at a time. Used natively for alerts |
| `crates/indicators-wasm` | the same crate behind plain C calls for the browser. No bindgen |
| `crates/server` | `wickit-server`: axum API, SQLite store, providers, live engine, auth |
| `web/` | Vite + TypeScript + Preact + @preact/signals + lightweight-charts |
| `Dockerfile`, `compose.yaml`, `scripts/`, `.github/workflows/` | build, deploy, checks |

## Core types

`Bar { t: i64 (unix seconds, bar open, UTC), o,h,l,c,v: f64 }`.
`Timeframe`: `1m 5m 15m 30m 1h 2h 4h 1D 1W` (these exact strings on the wire).
Bucket start = floor(t / size) * size, except `1W`, which starts Monday 00:00 UTC.
A timeframe that a provider lacks is aggregated from a base timeframe that divides it.
Weekly is ALWAYS aggregated from 1D, because exchange weekly bars can start on Thursday.

Symbol id on the wire: `provider:NATIVE`, e.g. `coinbase:BTC-USD`, `kraken:BTC/USD`.
Prices from different providers are never mixed in one series.

## Providers (swappable)

```rust
trait Provider: Send + Sync {            // async via async-trait or boxed futures
  fn info(&self) -> ProviderInfo;        // id, name, native timeframes, notes shown in the UI
  async fn symbols(&self) -> Result<Vec<SymbolInfo>>;
  // bars with open time < `before` (or newest when None), ascending; may include the forming bar when None.
  async fn history(&self, native: &str, tf: Timeframe, before: Option<i64>, limit: usize) -> Result<Vec<Bar>>;
  // One shared upstream connection. `wanted` is the desired set of (native, native tf); the
  // provider diffs it, (un)subscribes, reconnects with jittered backoff, and emits events.
  async fn run(&self, wanted: watch::Receiver<BTreeSet<Sub>>, out: mpsc::Sender<LiveEvent>);
}
enum LiveEvent { Bar{native,tf,bar}, Trade{native,time,price,size,id}, Quote{native,last,open24h}, Status{state} }
```

* **Kraken**: REST `/0/public/AssetPairs`, `/0/public/OHLC?pair=&interval=` (max 720 newest bars; `since` does
  NOT reach further back, so older bars exist only if our store already has them). WS v2 `wss://ws.kraken.com/v2`,
  channels `ohlc` (interval minutes) and `ticker`. `ohlc` gives authoritative bars: emit `Bar`.
* **Coinbase Exchange**: REST `https://api.exchange.coinbase.com/products`, `/products/{id}/candles?granularity=&start=&end=`
  (max 300 bars, response is NEWEST FIRST as `[time, low, high, open, close, volume]`; native 60,300,900,3600,21600,86400;
  empty intervals are omitted). WS `wss://ws-feed.exchange.coinbase.com`, channels `matches`, `ticker_batch`, `heartbeat`.
  Deep paged history. Emit `Trade`; the engine builds the forming bar, and re-fetches it from REST on
  subscribe, on reconnect and shortly after each close, so missed trades cannot leave a wrong bar.
* A base URL override per provider (env `WICKIT_KRAKEN_REST`, `_WS`, `WICKIT_COINBASE_REST`, `_WS`) exists for tests.
* `demo` provider, only when `WICKIT_DEMO=1`: deterministic synthetic bars with live ticks, used for UI tests.
  Its name in the UI says "Demo data".

## Engine

Clients share upstream subscriptions (ref-counted, 30 s linger). Per (symbol, base tf) it keeps the forming bar;
for aggregated timeframes it folds the closed base bars of the current bucket with the forming one.
Client updates are coalesced to at most 5 per second per series; a bar close is always sent at once.
Slow clients are dropped to latest-value semantics and never grow an unbounded queue.
Out-of-order trades that belong to a closed bar never alter the forming bar.

## Store

SQLite (WAL) at `WICKIT_DATA/wickit.db`. `bars(series_id, t, o,h,l,c,v)` WITHOUT ROWID; closed base bars only,
upsert, written in batches. The store must know which ranges are complete: a gap is never served as if it were complete.
`state(key, rev, json)` holds user state. A small page cache (≤ 8 MB). All SQLite work happens off the async threads.

## HTTP API

* `GET /api/me` → `{login, name}`
* `GET /api/providers` → `[{id,name,notes,status}]`; status `live|connecting|down|idle`
* `GET /api/symbols?q=btc&limit=50` → `[{id,provider,base,quote,name,tick,kind}]`, best match first (exact base, then major quotes USD/USDT/EUR)
* `GET /api/candles?symbol=&tf=&before=&limit=` → `{symbol,tf,bars:[[t,o,h,l,c,v],…] ascending, more:boolean}`; limit ≤ 1500, default 500.
  `more=false` only when older data truly cannot be had.
* `GET /api/state/{key}` → `{rev, value}` (value null, rev 0 when unset); `PUT` body `{rev, value}` → `{rev}` or 409 with the current `{rev,value}`.
  Keys: `workspace`, `watchlist`, `prefs`. Max 256 KB each.
* Errors: `{error: "plain sentence"}` with a fitting status.
* `GET /healthz` → `ok`, no auth.

## WebSocket `/ws` (JSON text)

Client: `{op:"sub",symbol,tf}`, `{op:"unsub",symbol,tf}`, `{op:"quotes",symbols:[…]}` (replaces the set, ≤ 200), `{op:"ping"}`. ≤ 64 series per client.
Server: `{type:"bar",symbol,tf,bar:[t,o,h,l,c,v],closed:boolean}`, `{type:"quote",symbol,last,open24h}`,
`{type:"status",provider,state}`, `{type:"resync",symbol,tf}` (client refetches the recent bars), `{type:"state",key,rev}` (another device saved), `{type:"error",message}`, `{type:"pong"}`.
After reconnecting the client resubscribes and refetches recent bars.

## Access

Auth is a trait. `tailscale` mode (default) trusts `Tailscale-User-Login`, set by Tailscale Serve, which strips spoofed copies.
That is only safe because the port is published on 127.0.0.1. The first login claims ownership; others get 403.
`open` mode is for development and refuses to start unless bound to loopback or `WICKIT_ALLOW_OPEN=1`.
Same-origin checks on `/ws` and every write (`Origin` host must match `Host` / `X-Forwarded-Host`).
Security headers incl. a strict CSP (`wasm-unsafe-eval` for the indicators). No third-party requests from the browser.

## Indicators

One library, two builds, so a chart and an alert can never disagree. `registry()` describes each indicator (settings, outputs,
levels, fills, own pane or over the price); the menu, the settings sheet and the drawing are all made from that description,
so a new indicator needs no web code.

* An `Instance` keeps rolling state only: `compute(bars)` once, then `update(bar)` per trade. The newest bar can be revised any number of times.
* Bars with a missing price have no value and do not disturb later ones. NaN means "no value" everywhere.
* Comparisons of computed prices go through `ta::above`, because Pine rounds both sides of a comparison and plain doubles do not.
* Values are checked by `tools/check.py` (against TA-Lib and one rewrite) and `tools/verify.py` (a second rewrite from the Pine manual).
  `tests/golden.json` and `tests/reference.json` hold their answers on made-up bars; the Rust and the web tests both read them.
* WASM calls: `input(n)` returns a buffer for `n` bars of 6 doubles, `text(n)`/`text_ptr()` one for JSON; `create`, `compute`, `update`,
  `extras`, `release` work on a handle. Growing the memory detaches old views, so `web/src/indicators/wasm.ts` makes a new view after each call.
* They run on the main thread. All 40 together cost a few milliseconds for 5,000 bars and about a microsecond each per trade,
  which is less than handing the bars to a worker and back.
* `web/src/indicators/layer.ts` holds one drawing primitive per indicator and paints on the canvas itself. An own pane holds an
  invisible one-point series, because the chart library needs a series to have a scale.
* A chart saves `indicators` (`{id, kind, settings, styles, off}`, only what differs from the defaults), `split` (pane heights) and `volume`.
  A kind this version does not know is kept and skipped.

## Interface

Name: Wickit. Dark only. Tokens in `web/src/styles/tokens.css`:
smoke `#1b1820` (ground), wax-paper `#242029` (panels), seam `#383241` (lines), linen `#ece6ee` (text), ash `#a89fb1` (muted),
beeswax `#e8b84a` (accent: active and focus only), leaf `#7cc36a` (up), rose `#e5657a` (down).
Type: Atkinson Hyperlegible Next (self-hosted; unmistakable digits), tabular numerals. Sentence case, no all-caps labels.
Icons: Fluent Emoji Flat SVGs, bundled, one shared `<Icon>` at 20 px (24 px in the phone nav).
Signature: a 2 px beeswax "wick" under every chart header that burns down over the life of the bar; countdown text beside it.
It is the only decorative element.

* **Desktop**: top bar 48 px (name, saved layout tabs, grid picker, link toggles for symbol / timeframe / crosshair, settings);
  watchlist rail left, 264 px, collapsible; chart grid fills the rest. Active chart has a beeswax outline.
  Chart header: symbol button, last price and change, timeframe chips (collapse to one button when narrow), countdown, maximise.
* **Phone**: one chart at a time full width, swipe on the header (never on the chart) or dots to change chart;
  a tool row (indicators, log scale, auto scale) and timeframe chips in a scrollable row in thumb reach; bottom nav Chart / Watchlist / Layouts / Settings; safe-area insets; targets ≥ 44 px; inputs ≥ 16 px so iOS does not zoom.
* **Grids**: 1, 2 side by side, 2 stacked, 3, 4, 6, 8, 9, 12, 16. Shrinking a grid keeps the hidden charts' settings.
* **States**: loading, empty, error with retry, feed offline, end of history. Text says what to do.
* Lightweight Charts' TradingView attribution logo stays on (licence); in grids of 4+ show it on one chart and link in Settings.
* `lightweight-charts` instances outside the viewport or in a hidden tab do no work.
