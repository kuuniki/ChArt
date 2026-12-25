# Backlog

## Settled (do not ask again)

| What | Choice |
|---|---|
| Name | Wickit |
| Where it runs | NAS, folder `/volume1/docker/wickit`, port 8095 on the NAS itself only, tailnet HTTPS 8446. Built on the VM |
| Look | Dark only, "Leaf and rose" candles by default, Fluent Emoji Flat icons, Atkinson Hyperlegible Next |
| Crypto | Coinbase first (full history), Kraken second (newest 720 bars per timeframe). Binance since the owner asked for it: the busiest by far, full history. It refuses some countries, so the app asks its price-only addresses first and works without it |
| Stocks | Alpaca free plan: 30 live symbols from the IEX exchange only, whole-market prices and volume after 15 minutes. Regular hours by default, "Ext" adds the hours before and after |
| Forex, gold, oil | OANDA practice account, for UK/US. In the US it has no gold or oil: Kraken PAXG and Alpaca USO stand in. Capital.com is not used: it would add nothing |
| Stocks, indices, gold, oil without keys | Hyperliquid, since the owner chose it: contracts that follow them, traded day and night, no account. Each is named a contract, because its price is its own and not the exchange's. In the preview and on the server |
| Keys | Entered in Settings, tested before they are saved, encrypted on the NAS, never sent back to a browser |
| Chart library | Lightweight Charts, with the TradingView logo and link that its licence needs |
| Indicators | One Rust library for browser and alerts. Run on the page's main thread; a worker would cost more than it saves |
| Own indicators | Wickit reads and runs the Pine code itself. It fetches the code from a pasted TradingView link; a switch in Settings turns that off |
| Drawings | Belong to the symbol, not to the chart or layout, and sync between devices. "Ext" and regular hours share them |
| Accounts | One owner who invites others. Passkey, Tailscale login or one-time code; no passwords and no e-mail. Invited people see crypto only |
| Alerts | Checked on the NAS with every trade, so they work with all devices off. Sent as encrypted Web Push, no app or account of a third party |
| Public GitHub Pages version | Left out: crypto only, no alerts or sync, and the page would be public |
| Preview on Cloudflare | A private link to try Wickit without the NAS. Has the same limits: see [preview.md](preview.md) |
| Order of work | Crypto charts, indicators, stocks and forex, drawing tools, alerts, own indicators |
| Flip chart | Per chart. Indicator panes turn with it, except those that say only how much (volume, ATR, ADX, Aroon, Choppiness). Up and down colours swap while flipped, with a switch to leave them |

## Data and licence limits

* Coinbase, Kraken, Alpaca and OANDA data is for the owner's own use. A public version needs paid display licences or each user's own keys.
* Binance gives its market data free for personal, non-commercial use (API Market Data Terms 1.0 of 4 December 2026, CC BY-NC-SA 4.0), with
  Binance named as the source. Passing the feed on, hosting it for others or selling it is not covered. Wickit names the exchange on every symbol.
* Hyperliquid's public API needs no account or key, and no licence for its data was found. The terms of the site that runs these markets
  (trade.xyz) keep people in the US, Canada and the UK from trading there; Hyperliquid's own site terms name the US and Ontario. Wickit only
  reads prices. The owner chose it knowing this.
* TradingView's Advanced Charts library is not licensed for private apps, so it is not used.
* Open Pine scripts are MPL 2.0 unless their code says otherwise, and some forbid commercial use. They are the owner's data, never part of this
  repository, and show their author, link and licence.
* TradingView's terms do not allow automated access. For a public version switch "Get scripts by link or name" off; pasted code still works.

## Open

* Invited people could bring their own Alpaca and OANDA keys. The keys would have to belong to a person, and so would the series made with them.
* Stocks and forex need the owner's Alpaca paper key and OANDA practice key, entered in Settings.
* Scripts: other symbols and shorter timeframes in `request.security`.
* Drawings and alert lines work on the price only, not on the panes of indicators.

## Not checked yet

* The first install ran on the real VM and NAS. `deploy.sh --no-password` has only run against a stand-in NAS (Docker 24, OpenSSH, sudo), not DSM:
  setup, updates, a lost `sudo` rule, removal, and hostile image files. Broken update, taken port and taken address were tested on a stand-in too.
* Passkeys with the real Bitwarden, on the PC and on an iPhone. The checks use the made-up passkeys of Chromium. Firefox for iOS may not offer passkeys at all: use a code there.
* Alpaca and OANDA with real keys. Both were built from their documentation and tested against stand-ins that answer the same way.
* The owner's 14 favourite scripts side by side with TradingView. Their lines and signals were compared with separate calculations in Python instead.
* A notification on a real iPhone. Sending was tested against a stand-in and the examples in the standards. If Apple answers
  `BadJwtToken`, it does not like the made-up contact address: set `WICKIT_PUSH_CONTACT` to `mailto:` and a real one.
* Safari and the installed iPhone app. Only Chromium is available where this was built.
* Binance from a UK connection. It was run from the United States, where only its price-only addresses answer: bars equal Binance's own
  at 1m, 4h, 1D and 1W, for a busy and a quiet market, live and from history. The move to its main addresses was tested against a stand-in.
* Hyperliquid from a UK connection, on the NAS itself, and on a busy trading day. The preview and the server were run from the United
  States on a public holiday, with few trades: bars equal Hyperliquid's own at 1m, 15m, 2h, 4h and 1D, for a busy and a quiet market, live
  and from history.
* Side by side with TradingView's own chart. Its data hosts are blocked there; bars were compared with the exchanges' own numbers instead,
  and indicator values with TA-Lib and two rewrites of the documented formulas on 3,000 live bars at 15m, 1h, 4h and 1D.
* "Alert here" and "Line here", offered after holding a finger on the chart, on a real iPhone. Checked with Chromium's touch events.
