# Wickit

Private, self-hosted charting. One small Rust server serves the web app and the live feeds. It is reachable only over your tailnet. The design is in [docs/architecture.md](docs/architecture.md), the preview without a NAS in [docs/preview.md](docs/preview.md).

## Install or update

Run this on the VM. It builds Wickit there, copies it to the NAS and starts it. The first run asks for the NAS login and remembers it on the VM; the NAS asks for its password once, for `sudo`.

```sh
git clone https://github.com/kuuniki/ChArt.git ~/wickit   # first time only
cd ~/wickit && git pull && bash scripts/deploy.sh
```

It ends with the address to open: `https://<nas>.<tailnet>.ts.net:8446`. The first Tailscale login to open it becomes the owner.

### Without the NAS password

Run this once on the VM. It asks for the NAS password one last time (to log in and for `sudo`):

```sh
cd ~/wickit && git pull && bash scripts/deploy.sh --no-password
```

From then on `bash scripts/deploy.sh` asks nothing. The key it makes can only update Wickit: the NAS runs its own copy of the installer for it,
accepts no other command, and refuses an image file that carries another app's name. Its `sudo` rule covers that one script and nothing else.
The NAS asks for the password once more when an update changes `compose.yaml` or the NAS scripts, or when a DSM update has removed the rule.
`--remove` takes the key and the rule away.

| | |
|---|---|
| Show what would happen | `bash scripts/deploy.sh --dry-run` |
| Take it off the NAS, keep the data | `bash scripts/deploy.sh --remove` |

* If the new version does not answer, the script starts the old one again and says so.
* It stops before changing anything when port 8095 or address 8446 belongs to another app.
* Everything worth keeping is in `/volume1/docker/wickit/data` on the NAS. Include that folder in your NAS backup.
* Wickit saves everyone's layouts, drawings, alerts and indicators there once a day. Settings, Backups, puts a day back or downloads it as a file.
* Keys for stock and forex data are stored encrypted in there. What opens them is in `/volume1/docker/wickit/keys`: leave that folder out of the backup.
  After a restore without it, enter the keys again in Settings.
* Building needs about 600 MB of free memory on the VM. If GitHub has already built the same version and the VM may read it, the script downloads that instead.

### Signing in

Your Tailscale login lets you in. Settings, then your name, has the rest:

* **Passkeys.** Bitwarden, iCloud Keychain, Windows Hello and security keys all work. On an iPhone, Bitwarden needs iOS 17 and its switch in Settings, General, AutoFill & Passwords.
  With one saved, "Always ask for a passkey" stops Tailscale alone from letting anyone in.
* **Another device.** "Sign in another device" shows a QR code and a short code to type. An app on the iPhone's Home Screen needs the typed one.
* **People.** Invite someone by link. They have their own layouts, drawings, alerts and indicators, and see only the sources that need no keys: crypto, and Hyperliquid's contracts. Their device has to reach your address, so share the NAS with them in Tailscale.
* **Recovery code.** Lets you in once without a passkey. Keep it in your password manager.

Locked out? Run this on the NAS, then choose "Use a code":

```sh
sudo docker exec wickit wickit-server code
```

### On the iPhone

Open the address, then Share, then Add to Home Screen. Start it from the new icon: iOS only allows notifications for apps opened that way. Then open Settings there and switch on "Notifications on this device".

### iPhone app

`ios/` is a small app around your own Wickit. No address is built in: it asks once. It needs a Mac with Xcode from the App Store, and Tailscale on the phone.

1. On the Mac, open `ios/Wickit.xcodeproj`. In Xcode, Settings, Accounts, add your Apple Account.
2. Plug in the iPhone and tap Trust. On the phone, turn on Settings, Privacy & Security, Developer Mode (it appears once Xcode has seen the phone).
3. In Xcode, click Wickit at the top left, then Signing & Capabilities, and choose your name as Team.
4. Pick your iPhone at the top of the window and press the play button.
5. With a free account only: on the phone, Settings, General, VPN & Device Management, trust your own certificate. Such an install stops after 7 days; press play again.

The app cannot get notifications yet: keep the Home Screen icon for those. Passkeys work in Safari, not in the app; it signs in through Tailscale or with a code.

### Indicators from TradingView

Indicators, then "Add one by its link or name", then paste: one link or many at once, names of TradingView's own indicators, or the code of a script.
Scripts whose code is closed cannot be brought in. Each signal of a script can set off an alert: open its settings and press the bell.

If the author changes a script, its settings have a button that gets the newest version. A strategy shows its profit next to its name: press that for all its trades.

### More on a chart

The candle button above a chart (below it on a phone held upright) has the chart type, the scale, comparing with other symbols, replay, going to a date and a picture to share.
Indicators, "Save these indicators as a set", keeps them for any other chart. On a PC, press `?` for all keys.

## Development

Needs Rust (stable) and Node 22.

```sh
bash scripts/check.sh
```

Run it with synthetic data and no login, then open http://127.0.0.1:8095:

```sh
cd web && npm run build && cd ..
WICKIT_AUTH=open WICKIT_DEMO=1 cargo run -p wickit-server
```

For live reload, keep that server running and start `WICKIT_BACKEND=http://127.0.0.1:8095 npm run dev` in `web/`.

Stocks and forex with made-up prices, at a fixed moment of the trading week (keys `PKDEMO` / `demo-secret` and `demo-token`):

```sh
WICKIT_NOW=2026-03-11T14:30:05Z WICKIT_AUTH=open cargo run -p wickit-server --example markets
```

Other settings: `WICKIT_AUTH` (`tailscale`, `accounts` for an https address of any other kind, `open`), `WICKIT_BIND`, `WICKIT_DATA`, `WICKIT_KEY_FILE`, `WICKIT_WEB`, `WICKIT_LOG`, `WICKIT_PUSH_CONTACT`.

Licences of bundled work: [LICENSES.md](LICENSES.md).
