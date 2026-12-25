# The preview on Cloudflare

Wickit in a browser without the NAS, to look at and try. A free Cloudflare plan cannot run the server, so the page answers its own
calls: `web/src/direct` speaks the HTTP API and the `/ws` protocol of the server, and gets prices straight from Coinbase Exchange, Kraken, Binance and Hyperliquid.

| | Preview | On the NAS |
|---|---|---|
| Crypto, indicators, drawings, layouts, replay, results of strategies | yes | yes |
| TradingView scripts by link, name or pasted code | yes | yes |
| Contracts that follow stocks, indices, gold, oil and currencies (Hyperliquid) | yes | not yet |
| Stocks and forex at the prices of their own exchanges | no: the keys belong on a server | yes |
| Alerts and notifications | no: nothing runs while the page is closed | yes |
| Accounts, other devices | no: everything stays in that browser | yes |

Settings, Your data, Download my data gives a file in the form of the server's backups. Restore from a file on the NAS takes it over.

## How it works

- `cloudflare/worker.ts` hands out the files, and only to whoever has the private link: `/?key=…` sets a cookie for a year and takes the
  key out of the address. The key is the secret `KEY` of the Worker. It is not in this repository. A new key locks everyone out until they open the new link.
- An app on the Home Screen of an iPhone has its own cookies, so the manifest starts it with the private link.
- The Worker also passes five kinds of questions on to TradingView, each checked, because a browser may not ask that site itself.
  It stores nothing, and its log does not hold addresses, because they could hold the key.
- `VITE_MODE_DIRECT=1` makes this build. Without it, Vite leaves all of `web/src/direct` out, so the NAS never gets it.
- Safari forgets what a site saved after seven days without a visit, unless the site is on the Home Screen.

## Publishing

Cloudflare builds it with `cloudflare/build.sh` when its branch changes, then runs `npx wrangler deploy -c cloudflare/wrangler.jsonc`.
Both are in the settings of the Worker, under Builds. Nothing has to run on your own machines.
