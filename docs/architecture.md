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
| `crates/script` | `wickit-script`: reads and runs Pine scripts, versions 1 to 6. A script becomes an indicator like the built-in ones |
| `crates/indicators-wasm` | both crates behind plain C calls for the browser, as two files: `indicators.wasm`, and `scripts.wasm` for charts with scripts. No bindgen |
| `crates/alerts` | `wickit-alerts`: when an alert goes off, and the notification |
| `crates/server` | `wickit-server`: axum API, SQLite store, providers, live engine, auth |
| `web/` | Vite + TypeScript + Preact + @preact/signals + lightweight-charts |
| `cloudflare/`, `web/src/direct` | the preview without a server, see [preview.md](preview.md). A change to the API or `/ws` has to be made there too |
| `ios/` | the iPhone app: a web view around the server's own pages. What differs inside it goes through `web/src/lib/shell.ts`; the `ios` workflow walks through it in a simulator |
| `Dockerfile`, `compose.yaml`, `scripts/`, `.github/workflows/` | build, deploy, checks |

## Core types

`Bar { t: i64 (unix seconds, bar open, UTC), o,h,l,c,v: f64 }`.
`Timeframe`: `1m 5m 15m 30m 1h 2h 4h 1D 1W` (these exact strings on the wire).
A `Calendar` turns times into bars and back:

| Market | Intraday bars count from | `1D` runs | Closed |
|---|---|---|---|
| crypto (`always`) | 00:00 UTC | 00:00 to 24:00 UTC | never |
| US stocks (`us_stocks`) | 09:30 New York, or 04:00 with extended hours | 09:30 to 16:00, or 04:00 to 20:00 | nights, weekends, holidays (from Alpaca's calendar, rules until it is known) |
| forex, gold, oil (`forex`) | 17:00 New York | 17:00 to 17:00 New York | Friday 17:00 to Sunday 17:00 New York |

A bar's `t` is the moment it opens for intraday bars, 00:00 UTC of the trading date for `1D`, and that week's Monday for `1W`.
A US stock with extended hours is its own series: `alpaca:AAPL_EXT`. The chart saves only a switch (`ext`), so lists, drawings and alerts share one symbol.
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

* **Kraken**: REST `/0/public/AssetPairs`, `/0/public/Ticker` (24-hour volume of every pair, for the search),
  `/0/public/OHLC?pair=&interval=` (max 720 newest bars; `since` does
  NOT reach further back, so older bars exist only if our store already has them). WS v2 `wss://ws.kraken.com/v2`,
  channels `ohlc` (interval minutes) and `ticker`. `ohlc` gives authoritative bars: emit `Bar`.
  One `ohlc` interval per symbol: Kraken refuses a second one without naming the symbol. The first timeframe gets it, the others are built from `trade`.
* **Coinbase Exchange**: REST `https://api.exchange.coinbase.com/products`, `/products/stats` (24-hour volume of every
  product, for the search), `/products/{id}/candles?granularity=&start=&end=`
  (max 300 bars, response is NEWEST FIRST as `[time, low, high, open, close, volume]`; native 60,300,900,3600,21600,86400;
  empty intervals are omitted). WS `wss://ws-feed.exchange.coinbase.com`, channels `matches`, `ticker`, `heartbeat`.
  `ticker` tells of every trade; `ticker_batch` would only report every 5 seconds.
  Deep paged history. Emit `Trade`; the engine builds the forming bar, and re-fetches it from REST on
  subscribe, on reconnect and shortly after each close, so missed trades cannot leave a wrong bar.
* **Binance** (server, and preview in `web/src/direct/binance.ts`): REST `/api/v3/exchangeInfo?symbolStatus=TRADING`, `/api/v3/ticker/24hr?type=MINI`
  (24-hour volume of every market, for the search), `/api/v3/klines?symbol=&interval=&startTime=&endTime=&limit=` (max 1000 bars, oldest first,
  times in milliseconds; an interval without trades comes as a flat candle with a trade count of 0, which is dropped to match the others).
  WS raw streams, asked for with `{"method":"SUBSCRIBE","params":[…],"id":n}`: `<symbol>@aggTrade` for every trade, `<symbol>@miniTicker`
  once a second for the lists. `@kline` only speaks every two seconds, so it is not used. At most five messages a second to Binance.
  Two sets of addresses: `data-api.binance.vision` and `data-stream.binance.vision` hand out prices and nothing else and come first;
  `api.binance.com` and `stream.binance.com:9443` refuse some countries with HTTP 451 and without the CORS header, so a page only sees a
  failed request. The same goes for every refusal: an unknown symbol is HTTP 400 with code -1121, again without the CORS header, and the
  stream takes any name without a word. So the page asks `/api/v3/ticker/price`, the smallest list of every name, to tell an unknown
  symbol from a lost connection. The server reads these refusals, which a page cannot: code -1121 is an unknown symbol, and after a 429 or a
  418 (banned) it stays away for as long as `Retry-After` says.
* **Hyperliquid** (server, and preview in `web/src/direct/hyperliquid.ts`): contracts that follow stocks, indices, metals, oil and currencies,
  in its group of markets `xyz`; every name is written `xyz:TSLA`. REST is one address, `POST https://api.hyperliquid.xyz/info` with a JSON
  question: `{"type":"metaAndAssetCtxs","dex":"xyz"}` (every market with its price and 24-hour volume), `{"type":"perpConciseAnnotations"}`
  (what each market follows: stocks, indices, commodities, fx, preipo, with a few search words) and
  `{"type":"candleSnapshot","req":{"coin","interval","startTime","endTime"}}`. It keeps about the newest 5000 candles with trades per
  timeframe and answers with at most 5000, the newest of what was asked. Between its first and its last trade it has a candle for every
  interval, flat with a trade count of 0 where nothing traded: those are dropped to match the others. So an answer that begins later than
  asked, or is empty before a known bar, is the end of what it has; an empty answer up to now only means no trade since. Bars that are over
  are kept on the device, as for Kraken. Limit: a weight of 1200 a minute per IP address; a request weighs 20, plus 1 per 60 candles.
  WS `wss://api.hyperliquid.xyz/ws`, one `{"method":"subscribe","subscription":{…}}` per stream: `candle` (the whole bar with every trade,
  but nothing until the next trade, so the bars up to now are fetched when it confirms), `trades` (first the trades made before: the last
  one is the price for the lists) and `activeAssetCtx` (once a second; `prevDayPx` is the price of a day ago). Trade ids are not in order,
  so lost trades could not be noticed: bars come from `candle`, not from trades. An unknown name closes the connection on `candle` and
  `trades`, and is HTTP 500 with `null` on REST, so names are checked against the list of markets first. It closes a connection it has
  sent nothing to for a minute: `{"method":"ping"}` every five seconds in the preview, every fifteen on the server. Its prices are the contract's own, so each market is named
  a contract in the search and every chart of it carries a `notice` that says so.
  The server has it as `deep`, because otherwise the engine would ask for a whole page on every refresh; the engine then takes a short
  page for the start of the series, so `history` gives one only when there is truly nothing older, and an error when it cannot finish.
  The engine counts what is missing in intervals, and a quiet market has far fewer bars than intervals, so every refresh would walk back
  through thousands of flat candles. The server therefore keeps the newest bars of a chart in memory (1500 bars, 64 charts) and reads only
  the last two candles again; the preview keeps its chunks for the same reason.
* A base URL override per provider (env `WICKIT_KRAKEN_REST`, `_WS`, `WICKIT_COINBASE_REST`, `_WS`, `WICKIT_BINANCE_REST`, `_WS`, `WICKIT_HYPERLIQUID_REST`, `_WS`) exists for tests.
* **Alpaca** (keys): history from the full market feed older than 15 minutes, live trades from IEX, 30 symbols, one connection for the whole account.
  `Coverage` says for each bar whether its volume is the whole market's; the chart draws and labels the rest as partial. Prices are split-adjusted;
  a daily check drops the saved bars of a symbol that split.
* **OANDA** (token): mid prices, volume is a count of price changes ("Ticks" on the chart), one price stream.
* Keys: `Provider::key_form` describes the form in Settings. `FileVault` keeps them in `WICKIT_DATA/vault.json`, encrypted (XChaCha20-Poly1305) with
  `WICKIT_KEY_FILE`, which the NAS keeps in another folder. The API says whether keys exist, never what they are.
* `demo` provider, only when `WICKIT_DEMO=1`: deterministic synthetic bars with live ticks, used for UI tests.
  Its name in the UI says "Demo data".

## Engine

Clients share upstream subscriptions (ref-counted, 30 s linger). Per (symbol, base tf) it keeps the forming bar;
for aggregated timeframes it folds the closed base bars of the current bucket with the forming one.
Client updates are coalesced to at most 25 per second per series, and prices for lists to 5 per second per symbol;
a bar close is always sent at once. A lone trade goes out at the next tick, 20 ms at most.
The preview sends a bar once per frame of the screen at most, and prices for lists 5 times a second.
Slow clients are dropped to latest-value semantics and never grow an unbounded queue.
Out-of-order trades that belong to a closed bar never alter the forming bar.

## Store

SQLite (WAL) at `WICKIT_DATA/wickit.db`. `bars(series_id, t, o,h,l,c,v)` WITHOUT ROWID; closed base bars only,
upsert, written in batches. The store must know which ranges are complete: a gap is never served as if it were complete.
`state(user, key, rev, json)`, alerts, scripts and devices belong to a person; bars, symbols and keys do not. The number in `PRAGMA user_version` says which form
the tables have; `Store::set_up` brings an older file up to date in one transaction. A small page cache (≤ 8 MB). All SQLite work happens off the async threads.

`backups.rs` writes one file for each person and day to `WICKIT_DATA/backups`: documents, alerts and scripts, no bars, keys, passkeys or devices. Unchanged days
are skipped; 14 daily and 12 monthly files stay. Putting one back saves what is there first, and gives every document a new revision so that other devices follow.

## HTTP API

* `GET /api/me` → `{id, name, owner, session}`, or 401 with `{vouched, fresh}`: whom Tailscale vouches for, and whether nobody owns this Wickit yet
* `POST /api/signin/passkey/start`, `POST /api/signin/passkey`, `/signin/tailscale` and `/signin/code` `{code, name?}` start a session;
  `{invited}` instead means that a name is missing. `POST /api/signout`
* `GET|PUT|DELETE /api/account`, with `/passkeys`, `/sessions`, `/device` (a code for one more device) and `/recovery` below it.
  `/api/people` is for the owner: invite, new code, remove. The shapes are in `web/src/account/types.ts`
* `GET /api/providers` → `[{id,name,notes,status,message?,hours,volume,keys}]`; status `live|connecting|down|idle`, hours `always|us_stocks|forex`,
  volume `exchange|delayed|ticks`, keys `null` (none needed) or whether they are saved
* `GET /api/hours` → `{us_stocks,us_extended,forex}`, each `[[date,open,close],…]` from a week ago until two weeks ahead, for countdowns
* `GET /api/keys` → the forms and whether they are filled in; `PUT /api/keys/{provider}` `{fields}` tests and then saves; `POST …/test`; `DELETE`
* `GET /api/symbols?q=btc&limit=50&market=always` → `[{id,provider,base,quote,name,tick,kind,volume?,busier?}]`, best match first (exact base, then major quotes USD/USDT/EUR).
  `market` is a tab of the search and goes by `kind`: `always` crypto; `us_stocks` stock, etf, index; `forex` forex, commodity.
  `volume` is what traded in the last 24 hours, in units of the base, where the source says. The markets of one base whose volume is known
  swap places among themselves so that the most traded comes first; a market without a volume stays where its quote puts it. `busier` is the id of the market of the same base,
  priced in the same money (USD, USDT and USDC count as one), that traded at least 20 times as much. The app marks such a market
  "Few trades" and offers the busy one. A search whose best hit has a `busier` market gets that market too, right after it.
  The volumes are an extra: a list that comes without them keeps the ones known before and is asked for again after 10 minutes.
* `GET /api/candles?symbol=&tf=&before=&limit=` → `{symbol,tf,bars:[[t,o,h,l,c,v],…] ascending, more:boolean, partial_from?}`; limit ≤ 1500, default 500.
  `more=false` only when older data truly cannot be had. 424 when the source needs keys first.
* `GET /api/state/{key}` → `{rev, value}` (value null, rev 0 when unset). Keys: `workspace`, `watchlist`, `prefs`, `sets` (indicators saved under a name), and `draw:<symbol id>` for each symbol's drawings; `PUT` body `{rev, value}` → `{rev}` or 409 with the current `{rev,value}`. Max 256 KB each.
* `GET /api/alerts` → `{alerts, log}`; `PUT|DELETE /api/alerts/{id}`, `POST /api/alerts/{id}/on|off`, `DELETE /api/alerts/log`. At most 200 alerts, and the last 200 times one went off
* `GET /api/scripts` → `{fetching, scripts}`; `POST` with one of `{link}`, `{name}`, `{part,author,link}` (a search result) or `{source,id?}` (pasted; with an id it
  replaces that script) → `{script, notes}`; `GET /api/scripts/{id}` → the code with its libraries; `DELETE`, and `POST …/restore` for 30 days;
  `POST …/renew` gets the newest version from TradingView → `{script}`, null when it is here already;
  `GET /api/scripts/find?q=` searches TradingView; `PUT /api/scripts/fetching` `{on}`
* `GET /api/backups` → `{backups:[{made,size}]}`; `GET /api/backups/now` and `/api/backups/{made}` download a file, `POST /api/backups/{made}/restore`
  and `POST /api/backups/restore` (with such a file) put everything back → `{problems}`
* `GET /api/push` → `{publicKey, devices}`; `POST /api/push/devices` `{name?, subscription, old?}` signs this browser up (`old`: the address it had before),
  `DELETE /api/push/devices/{id}`, `POST …/{id}/test` sends one notification and answers with what the push service said
* Errors: `{error: "plain sentence"}` with a fitting status.
* `GET /healthz` → `ok`, no auth.

## WebSocket `/ws` (JSON text)

Client: `{op:"sub",symbol,tf}`, `{op:"unsub",symbol,tf}`, `{op:"quotes",symbols:[…]}` (replaces the set, ≤ 200), `{op:"ping"}`. ≤ 64 series per client.
Server: `{type:"bar",symbol,tf,bar:[t,o,h,l,c,v],closed:boolean,partial?}`, `{type:"quote",symbol,last,open24h}`,
`{type:"status",provider,state,message?}`, `{type:"notice",symbol,message?}` (a limit that touches one symbol), `{type:"resync",symbol,tf}` (client refetches the recent bars), `{type:"state",key,rev}` (another device saved),
`{type:"alerts"}` and `{type:"scripts"}` (the list changed, fetch it again), `{type:"fired",firing}` (one went off), `{type:"error",message}`, `{type:"pong"}`.
After reconnecting the client resubscribes and refetches recent bars.

## Access

`crates/server/src/accounts`. One owner (user 1), who invites others. Everyone has a `Space` of their own (`spaces.rs`): alerts with their own thread, and scripts.

* Three ways in: a passkey, a login that Tailscale vouches for, or a one-time code. Each ends in a session: 32 random bytes in the cookie `__Host-wickit`
  (`Secure`, `HttpOnly`, `SameSite=Strict`), of which only the SHA-256 is saved. It ends after 90 days without use. A new sign-in notifies the person's other devices.
* Passkeys are WebAuthn without a library (`webauthn.rs`, `cbor.rs`, signatures with ring): ES256, EdDSA and RS256, no attestation. User verification is asked for, not
  demanded, and a signature counter is only logged: Bitwarden and other synced keepers may skip the first and never count. The site is the host of the request.
* Codes: 8 letters for one more device (10 minutes), 20 for an invitation (7 days), recovery (until used, one at a time) and the owner (an hour, printed by
  `wickit-server code`). Only hashes are saved, each works once, and ten wrong ones close the door for ten minutes. In a link the code stands after `#`, which no server sees.
* `WICKIT_AUTH=tailscale` (default) trusts `Tailscale-User-Login`, set by Tailscale Serve, which strips spoofed copies. That is only safe because the port is
  published on 127.0.0.1. The first login becomes the owner. "Always ask for a passkey" makes the login count for nothing; it needs a passkey first, and the last way in cannot be removed.
* `accounts` ignores those headers, for any other https address. `open` is for development, makes everyone the owner, and refuses to start unless bound to loopback or `WICKIT_ALLOW_OPEN=1`.
* Sources that need keys (Alpaca, OANDA) are the owner's: `Engine::resolve` finds them for nobody else, because their free data is licensed to the holder of the key alone.
* The browser holds the work of one person at a time (`takeOver` in `web/src/state/app.ts`): another person or a sign-out empties it. Close code 4401 on `/ws` means signed out.
* Same-origin checks on `/ws` and every write (`Origin` host must match `Host` / `X-Forwarded-Host`).
* Security headers incl. a strict CSP (`wasm-unsafe-eval` for the indicators). No third-party requests from the browser.

## Indicators

One library, two builds, so a chart and an alert can never disagree. `registry()` describes each indicator (settings, outputs,
levels, fills, own pane or over the price); the menu, the settings sheet and the drawing are all made from that description,
so a new indicator needs no web code.

* An `Instance` keeps rolling state only: `compute(bars)` once, then `update(bar)` per trade. The newest bar can be revised any number of times.
* Bars with a missing price have no value and do not disturb later ones. NaN means "no value" everywhere.
* Comparisons of computed prices go through `ta::above`, because Pine rounds both sides of a comparison and plain doubles do not.
* Values are checked by `tools/check.py` (against TA-Lib and one rewrite) and `tools/verify.py` (a second rewrite from the Pine manual).
  `tests/golden.json` and `tests/reference.json` hold their answers on made-up bars; the Rust and the web tests both read them.
* VWAP and pivots start with the trading day of the market (`Market`), so they need no setting for stocks and forex.
* WASM calls: `input(n)` returns a buffer for `n` bars of 6 doubles, `text(n)`/`text_ptr()` one for JSON; `create`, `compute`, `update`,
  `extras`, `results`, `release` work on a handle. Growing the memory detaches old views, so `web/src/indicators/wasm.ts` makes a new view after each call.
* They run on the main thread. All 40 together cost a few milliseconds for 5,000 bars and about a microsecond each per trade,
  which is less than handing the bars to a worker and back.
* `web/src/indicators/layer.ts` holds one drawing primitive per indicator and paints on the canvas itself. An own pane holds an
  invisible one-point series, because the chart library needs a series to have a scale.
* A chart saves `indicators` (`{id, kind, settings, styles, off}`, only what differs from the defaults), `split` (pane heights) and `volume`.
  A kind this version does not know is kept and skipped.

## Scripts

A person pastes a TradingView link, a name or code, and gets an indicator. No step of it needs an AI or another service.

* **Getting the code** (`crates/server/src/scripts`): the page behind a link names the script, `pine-facade.tradingview.com` gives its code
  and that of the libraries it imports. Only open scripts have code there; for the others the answer says so. One switch in Settings turns all
  fetching off, which a public version needs: TradingView's terms do not allow automated access. Pasting code always works.
* **Reading it** (`crates/script`): `lex` → `parse` → `compile`, which resolves types, writes functions out in place, and makes the same
  `Meta` that a built-in indicator has. So settings, drawing, saving and alerts need nothing extra. The code is kept, never a translation,
  so a better engine improves scripts that are already there.
* **Running it**: `run` steps one bar at a time like any `Instance`. Everything a bar did can be put back, so the open bar is run again on
  each trade. When the next bar starts, the last one is run once more as final. History, live and alerts therefore agree to the last digit.
* `request.security` runs the inner expression on bars folded from the chart's own bars. Another symbol or a shorter timeframe is not
  there: the value is missing and the settings sheet says so. `strategy()` scripts trade in `broker` and show their entries and exits.
* What came of a strategy is worked out by `broker` as it goes: `score` (profit, number of trades) comes with every run, `results` (all trades and
  figures) only when the sheet is open. It covers the bars that the chart has loaded, and the sheet can load older ones.
* What a script cannot have here is listed under "Not the same as on TradingView" in its settings (`Script::notes`, `Instance::notes`).
* A script comes from strangers. It has no way to the network or to files; steps per bar and in all, memory, nesting and the length of an
  expression are limited; and a failure stops that script alone. In the browser each one has its own WebAssembly instance.
* Scripts are the data of the person who brought them in, in the database, not part of this repository. Author, link and licence stand in the settings sheet.
* `tests/scripts/*.pine` check themselves with `runtime.error`. They were written for that and contain nobody else's code.

## Drawings

`web/src/draw/` is one layer per chart (`DrawingLayer`, a chart primitive) over one store per symbol (`DrawingStore`).
Charts of the same symbol share the store, so a line drawn on one appears on the others while it is being dragged.

* A drawing is a kind, one to three points of time and price (a brush has more), a colour, a width and a line style. The times are
  real times, not bar numbers: on another timeframe a point sits on the bar that contains it. Daily forex bars are labelled with
  the trading date, so `Camera.align` maps a time to its trading day (17:00 New York) first.
* `tools.ts` turns a drawing into lines, areas and labels, `scene.ts` places those on the screen and finds what is under the
  pointer, `render.ts` paints. None of them knows about the page, which is why they can be tested without one.
* Saved under the state key `draw:<symbol id>`, merged by drawing id when two devices edit at once. A drawing of a kind this
  version does not know is kept and saved back, never dropped. At most 500 drawings and 240 KB per symbol.
* The picked tool and the magnet are shared by all charts: the next press on any chart draws there.
* On a touch screen the aiming point sits above the finger; a second finger cancels the gesture so the chart can be pinched.

## Alerts

`crates/alerts` decides when an alert goes off and builds the notification. It knows nothing of the network, the clock or the
database, so the tests feed it bars and read the answers. `crates/server/src/alerts` gives it bars, saves and sends.

* An alert is a condition on one symbol and timeframe: a line crosses, or is above or below, another line. A line is the price,
  a fixed level, an output of an indicator, or a drawing. It is checked on every trade or only at the close of a bar, and goes off once or once per bar.
* Or a signal of an indicator appears: a sign, an `alertcondition()`, any `alert()` of a script, or a trade of a strategy. Without a message
  of its own the alert says what the author of the script wrote, with `{{plot("Name")}}` filled in.
* Indicators and scripts run in the same Rust code as on the chart, with the same settings, over 1,500 bars or more of history.
* All of it runs on one thread (`worker.rs`) with a large stack, in turn. A script may take 20 seconds for its history and 3 for a price;
  one that takes longer, fails or was removed is shown at the alert. When its code changes, the alert starts over and stays with the line of the same name.
* An alert on a drawing follows it: `draw:<symbol id>` is read again on every save. If the drawing goes, the alert says so and waits.
* The server follows the series of every active alert itself, with no browser open. After a restart or a gap in the feed it loads
  the missed bars first and then checks them, so a crossing during a restart is late, not lost. Without data the alert shows why.
* An alert that could not be checked for half an hour, because its data, its indicator or its drawing is gone, says so once by notification (`worries.rs`).
* What an alert has seen is saved every minute and on shutdown, so a restart never repeats a notification.
* A message can hold TradingView's placeholders (`{{ticker}}`, `{{interval}}`, `{{close}}`, `{{volume}}`, `{{time}}`, `{{plot_0}}` …) and
  `{{price}}`, `{{value}}`, `{{level}}`, `{{condition}}`. The list is in `crates/alerts/src/template.rs`.
* Notifications are Web Push: encrypted for one device (RFC 8291), signed with a key made on the first run and kept in the vault
  (RFC 8292). Apple, Google or Mozilla carry them and can see that something was sent, not what. The body is Declarative Web Push JSON:
  iOS shows it without running our code, other browsers show it from `web/public/sw.js`.
* Only the push services of Apple, Google, Mozilla and Microsoft are accepted as an address, so nobody can make the server call something else.
  A device whose address is gone is removed; any other failure is shown at the device in Settings and tried again for up to a day.
* `WICKIT_PUSH_CONTACT` replaces the contact address that push services get. The default is a made-up one, because it is nobody's business.
* On the chart (`web/src/chart/alert-lines.ts`) a price alert is a dashed line with a bell: drag it to move it, press it to open it.

## Looking at the past, and side by side

* Every chart reads its bars through `BarSource` (`web/src/data/series.ts`). `Series` is the live one. `Cut` (`data/replay.ts`) shows only bars that
  were closed at a given moment, so indicators, drawings and prices of a replay need no code of their own. All charts on screen stop at the same
  moment; a step is one bar of the active chart. Alerts go on with live prices.
* "Go to a date" loads older bars until the day is there, at most 20,000 bars per chart. Beyond that it asks for a larger timeframe.
* The candlestick series always exists, because prices, indicators and drawings are measured on it. Another chart type (`chart/types.ts`) is drawn by a
  second series behind it while the candles are transparent. Heikin Ashi changes the picture only: indicators, alerts and the last price use real prices.
* Compared symbols (`chart/rivals.ts`, at most three) are lines on the same scale in percent, counted from the left edge of the screen.
* A picture is made in the browser from the chart's own canvas plus its names and values (`chart/picture.ts`). It is not sent anywhere.
* New prices repaint at most four charts per frame, in turn (`lib/frame.ts`), so that sixteen charts stay smooth. What a person does is never put off.

## Interface

Name: Wickit. Dark only. Tokens in `web/src/styles/tokens.css`:
smoke `#1b1820` (ground), wax-paper `#242029` (panels), seam `#383241` (lines), linen `#ece6ee` (text), ash `#a89fb1` (muted),
beeswax `#e8b84a` (accent: active and focus only), leaf `#7cc36a` (up), rose `#e5657a` (down).
Lines: honey `#e8b84a`, sky `#3790c9`, clay `#c47901`, teal `#49d6f6`, plum `#b095ff`, pink `#ffa3c1`, then linen and ash
(`SWATCHES` in `web/src/indicators/config.ts`, the same for drawings; `crates/indicators/src/palette.rs` names the ones that
indicators start in). No two of the six, and none of them and leaf, rose or linen, are closer than 14.0 in OKLab
distance × 100 (honey and leaf, the closest pair); ash is 12.6 from plum. A new line over the candles takes the first colour that
no other line there has, a symbol the chart is compared with included; leaf and rose stay with up and down. A Fibonacci tool has a
colour for each level until one colour is chosen for it: rose, clay, honey, leaf, teal, sky, plum, pink, in the order of the rainbow. A script's colour that cannot be seen on the ground (under 3:1) is lightened in its own hue, and a plot with no colour starts in sky. Lines, drawings and compared symbols saved in the palette before this
one are moved to it when they are read.
Type: Atkinson Hyperlegible Next (self-hosted; unmistakable digits), tabular numerals. Sentence case, no all-caps labels.
Icons: Fluent Emoji Flat SVGs, bundled, one shared `<Icon>` at 20 px (24 px in the phone nav).
Signature: a 2 px beeswax "wick" under every chart header that burns down over the life of the bar; countdown text beside it.
It is the only decorative element.

* **Desktop**: top bar 48 px (name, saved layout tabs, grid picker, link toggles for symbol / timeframe / crosshair, settings);
  watchlist rail left, 264 px, collapsible; chart grid fills the rest. Active chart has a beeswax outline.
  A column of drawing tools stands left of the charts and can be hidden; the buttons of the selected drawing float over its chart.
  Chart header: symbol button, last price and change, timeframe chips (collapse to one button when narrow), chart menu (type, scale, compare,
  replay, go to a date, picture), countdown, maximise. Keys do the same; `?` lists them.
* **Phone**: one chart at a time full width, swipe on the header (never on the chart) or dots to change chart.
  Header: symbol button, a timeframe button with the countdown under it (it opens all timeframes as a sheet), last price and change.
  One tool row in thumb reach (indicators, draw, alert, chart menu; while drawing or replaying it holds those buttons instead);
  bottom nav Chart / Watchlist / Alerts / Layouts / Settings; safe-area insets; targets ≥ 44 px; inputs ≥ 16 px so iOS does not zoom.
  A narrow window on a computer, a tablet and a phone on its side get the same screens. From 600 px of width the tools stand in the
  header and there is no tool row; while drawing or replaying, those buttons stand where the tools stood, so the chart keeps its
  size and the symbol and the timeframe stay in reach. The price gives way to them where the header is short.
* **Grids**: 1, 2 side by side, 2 stacked, 3, 4, 6, 8, 9, 12, 16. Shrinking a grid keeps the hidden charts' settings.
* **States**: loading, empty, error with retry, feed offline, end of history. Text says what to do.
* Lightweight Charts' TradingView attribution logo stays on (licence); in grids of 4+ show it on one chart and link in Settings.
* `lightweight-charts` instances outside the viewport or in a hidden tab do no work.
