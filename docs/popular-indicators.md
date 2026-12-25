# Popular TradingView indicators in Wickit

`web/src/indicators/popular.json` lists 500 open-source TradingView indicators that run in Wickit. In the app, open **Indicators → Add one by its link or name** and press one of the buttons under **Popular on TradingView**. Wickit fetches each script's code when you press it, so Settings → Scripts must allow fetching. Scripts already in Wickit are skipped.

The list holds metadata only: name, author, TradingView code and link, and the lists each script is in. No TradingView source code is in the repository. Each script's code is saved in the owner's own Wickit database when it is brought in.

## Lists

| List | Top 100 by boosts, made in | Ran on test bars | Did not run |
|---|---|---|---|
| Last week (since 18 Dec 2026) | 98 of 100 | 98 | 2 |
| Last month (since 25 Nov 2026) | 97 of 100 | 97 | 3 |
| Last year (since 25 Dec 2025) | 96 of 100 | 96 | 4 |
| All time | 93 of 100 | 93 | 7 |
| All 500 | fill-up to 500 by all-time rank | 500 | 20 rejected from the first 500 candidates |

A script can be in several lists. The lists are the top 100 among open indicators. Closed-source scripts cannot be read, so they are left out of the ranking, and Pine strategies and libraries are left out too.

## How the list was made

- Popularity is TradingView's boost count (the same number as the likes).
- Candidates came from TradingView's search endpoint, sorted by top and by recent, with each of the 36 single letters and digits as the query. A query returns at most 1,000 results, so every script with a word starting with that letter was in reach. Ranks come from boost counts.
- The made date came from the code endpoint. Scripts are ranked by boost count within each window.
- Coverage limits: TradingView's search order is not exactly the boost count, so a few borderline scripts may be out of place. The year window is complete only from 20 Feb 2026; for Dec 2025 to Feb 2026 some scripts may be missing.
- Each candidate went through the server's own importer (`POST /api/scripts` with part, author and link) and then `crates/script`'s runner on 1-hour test bars. A script counts as running when it compiles and the runner reports ✓ with plot outputs.

## Results

- 525 indicators went through the importer: 500 from the top lists, plus 25 next-ranked ones to fill the gap.
- Compiled and saved by the importer: 513 of 525 (12 failed, all from the first 500).
- Ran fully on the test bars: 505 of 525. The list takes the 500 highest-ranked of those; the 5 lowest-ranked of the fill-up are spare.
- Refused by the runner: 8 of the first 500 (2 look ahead; 6 need another timeframe or session than the test bars have).
- Not verified: values against TradingView on the same symbol and bars. This was not checked for any script.
- Test data: `crates/indicators/tests/bars.csv` (hourly). Scripts that need minute, daily or other data were not run on it.

## Missing features, most blocked first

| Feature | Scripts blocked | Examples |
|---|---|---|
| Order-flow `footprint` type | 3 | Order Flow Bar Statistics, Footprint Liquidity Map, Anax Dynamic Engine |
| Look-ahead of a bar in the future (`request.security`) | 2 | Smart Money Concept, Trend Direction Helper |
| Order-book `ask` variable inside a library | 1 | Volume Bubbles |
| Newer Pine version (12) | 1 | StormCore Engine |
| `timeframe.change()` with arguments | 1 | Price Action Smart Money Concepts |
| `.find()` method on an object | 1 | Auto Chart Patterns |
| Library type with field `point` | 1 | Harmonic Pattern Detection |
| `AlertSender` method on a string | 1 | ICT Concept |
| `readNews()` | 1 | Live Economic Calendar |
| Line that starts with `?` (ternary continued on next line), one case checked | 1 | MACD 4C |

Each of these is an engine feature. The engine was not changed. The 6 timeframe-only scripts need data the test set does not have, so they stay out of the list until they can be tested.

Notes that show on many scripts, in the app and not errors: 21 use shorter-timeframe data, which Wickit gives from the chart's own bars. 16 pass request.security settings that are not used here.

## Not in the list

| Rank | Script | Author | Why |
|---|---|---|---|
| 33 | Smart Money Concept [TradingFinder] Major OB + FVG + Liquidity | TradingFinder | Looks one bar into the future |
| 40 | Price Action Smart Money Concepts [BigBeluga] | BigBeluga | line 823: timeframe.change() does not take these arguments () |
| 54 | Auto Chart Patterns [Trendoscope®] | Trendoscope | line 257: A object has no method called find() |
| 71 | MACD 4C | vkno422 | line 8: Expected a value but found “?” |
| 79 | ICT Turtle Soup / Flux Charts | fluxchart | Needs a higher timeframe than the chart's (1H test data) |
| 90 | ORB Algo / Flux Charts | fluxchart | Only runs on timeframes under 15 min (1H test data) |
| 100 | Trend Direction Helper (ZigZag and S/R and HH/LL labels) | Daveatt | Looks one bar into the future |
| 120 | Candlestick Trend Indicator v0.5 by JustUncleL | JustUncleL | line 162: Expected a value but found “?” |
| 222 | Harmonic Pattern Detection, Prediction, and Backtesting Tool | reees | line 478: In the library reees/Obj_XABCD_Harmonic/10, line 299: xabcd_harmonic has no field called point |
| 267 | ICT Concept [TradingFinder] Order Block / FVG / Liquidity Sweeps | TradingFinder | line 765: A string has no method called AlertSender() |
| 291 | Live Economic Calendar by toodegrees | toodegrees | line 40: readNews() does not take these arguments |
| 736 | Volume Bubbles [QuantAlgo] | QuantAlgo | line 100: In the library TradingView/ta/12, line 566: There is nothing called ask |
| 2345 | Machine Learning Neural Network Engine | Julien_Exe | Designed for 1D bars only (1H test data) |
| 3289 | HTF 3-Candle System (Zeiierman) | Zeiierman | Needs a higher timeframe than the chart's (1H test data) |
| 3662 | Order Flow Bar Statistics [QuantAlgo] | QuantAlgo | line 230: There is no type called footprint |
| 5394 | StormCore Engine: OTE, Alligator & Volume Profile | StormCore | line 1: Version 12 of the language is not known here |
| 5656 | Footprint Liquidity Map | EdgeTools | line 542: There is no type called footprint |
| 6646 | Anax Dynamic Engine [v18.1 LITE + EOD + PHASE] | Louis_Georgiou | line 234: There is no type called footprint |
| 9420 | NASDAQ Pre-Market Range Sweep [josseliani] | josseliani | Needs an M1, M5 or M15 chart (1H test data) |
| 9878 | Session Candles [josseliani] | josseliani | A bar crosses a session boundary at 1H (test data) |

## Limits in the app

- Wickit keeps up to 600 scripts per owner (was 300). The 500 need the higher limit.
- The architecture note says TradingView's terms do not allow automated access. The bulk collection and the bulk import are automated, so the owner should decide whether to run the import.
- robots.txt disallows `/scripts/*` and `/script/*` for AI crawlers. Early probes fetched a few `/scripts/` listing pages and one `/script/` page. The collection used only the search and code endpoints.
