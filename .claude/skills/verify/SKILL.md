---
name: verify
description: Check a visible change to Wickit in the real app at phone, laptop and monitor size before committing it.
---

# Verify a change

1. `bash scripts/check.sh` (or `rust` / `web` when only one side changed).
2. Build what the browser really loads: `npm --prefix web run build`.
3. Start the server with made-up prices on a spare port and its own data folder:
   `WICKIT_AUTH=open WICKIT_DEMO=1 WICKIT_BIND=127.0.0.1:8096 WICKIT_DATA=$(mktemp -d) target/debug/wickit-server &`
4. Take the pictures: `node .claude/skills/verify/shots.cjs http://127.0.0.1:8096 <folder>`.
   It opens the main screens at 390x844, 402x874, 1280x800 and 2560x1440 in dark mode and prints console errors.
   Add the screen you changed to the script when it is not there yet.
   Signing in, passkeys, invitations and signing out have their own walk: start the server with `WICKIT_AUTH=tailscale` and an empty data folder, then
   `node .claude/skills/verify/accounts.cjs http://localhost:8096 <folder> phone` (or `desktop`). Use `localhost`: passkeys do not work on a bare IP address.
5. Look at every picture. Text cut off? Icons level with their text? Equal gaps? The same thing the same everywhere?
   Measure edges with `getBoundingClientRect` instead of judging by eye.
6. Try what should fail: stop the server, type a symbol that does not exist, use a phone-sized window sideways.
   Read the message the way a normal person would.
7. For anything on the chart, run once on live prices and compare the bars with the exchange's own numbers.
8. Say what was checked and what was not. Safari's engine is not here, so anything that matters on the iPhone needs the owner.
