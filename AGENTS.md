# Wickit: rules for agents

Private, self-hosted charting for one owner and the people they invite: crypto, US stocks, forex. Rust server, Rust indicators (WASM in the browser,
native for alerts), an engine for Pine scripts, TypeScript app on Lightweight Charts. It runs on a Synology NAS behind Tailscale.

Read [docs/architecture.md](docs/architecture.md) before changing how parts talk to each other, and [docs/BACKLOG.md](docs/BACKLOG.md)
for what is open, settled and not checked yet.

## Build, run, check

```sh
bash scripts/check.sh            # all checks; add `rust` or `web` for one side
cd web && npm run build && cd .. # what the browser really loads
WICKIT_AUTH=open WICKIT_DEMO=1 cargo run -p wickit-server   # made-up prices, http://127.0.0.1:8095
WICKIT_AUTH=open cargo run -p wickit-server                 # live prices
```

Every visible change goes through the `verify` skill in `.claude/skills/verify` before the commit.

A new indicator goes into `crates/indicators` with a case in `tools/check.py` or `tools/verify.py`; the menu and settings follow from its description.
Pine scripts run in `crates/script`. A new function or rule of the language gets a self-checking script in `crates/script/tests/scripts`.

## Never

- Force-push, rewrite history, or merge to the default branch without the owner's yes.
- Sign in to the owner's machines or look for keys. Give one command instead, and say which machine it is for.
- Commit a script that someone else wrote, not even as a test.
- Put real names, home addresses, host names, keys or logins in code, tests, pictures or documents.
- Skip or loosen a test to get a pass.
- Send data to a third party, or let the browser load anything from another site.
- Build for a newer CPU than plain x86-64. The NAS has no AVX.
- Take out the TradingView logo and link: the Lightweight Charts licence needs them.
- Mix prices from two sources in one series, or draw partial volume without saying so on the chart.

## How it should feel

- Dark. Colours and sizes come from `web/src/styles/tokens.css`. Icons are Fluent Emoji Flat, one size per place.
- Everything works by pressing a button. Commands are a fallback.
- Alignment first: shared edges, equal gaps, text and icons level. Measure it in the page.
- Plain words, the same word for the same thing everywhere. Buttons say what happens.
- Deleting asks first or can be undone.
- A chart that is hidden or off screen does no work.
