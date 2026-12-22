# Wickline

Private, self-hosted charting. One small Rust server serves the web app and the live feeds. It is reachable only over your tailnet. The design is in [docs/architecture.md](docs/architecture.md).

## First install (on the VM)

The VM needs Docker with the Compose plugin, git and Tailscale. It only pulls the image and never compiles. Add `sudo` to the `docker` commands if your user needs it.

The image is built by GitHub Actions when `main` is pushed, so wait for the `image` run to pass. If the repository is private, the image is too: create a GitHub token (classic) with only `read:packages` and use it as the password for the login below.

```sh
docker login ghcr.io -u kuuniki
git clone https://github.com/kuuniki/ChArt.git
cd ChArt
docker compose up -d
sudo tailscale serve --bg --https=8480 http://127.0.0.1:8480
```

Open `https://<vm-name>.<tailnet>.ts.net:8480` (`tailscale serve status` prints the address). Port 8480 leaves whatever you serve on 443 alone.

The first Tailscale login to open the app becomes its owner. Everyone else is refused.

## Updating

```sh
cd ChArt
git pull
docker compose pull
docker compose up -d
```

## Backup

Everything is in the `wickline-data` volume. Stop the app so the database is copied whole.

```sh
cd ChArt
docker compose stop
docker run --rm -v wickline-data:/data -v "$PWD":/backup debian:trixie-slim tar czf /backup/wickline-data.tar.gz -C /data .
docker compose start
```

To restore, this replaces what is in the volume:

```sh
docker compose stop
docker run --rm -v wickline-data:/data -v "$PWD":/backup debian:trixie-slim sh -c 'test -f /backup/wickline-data.tar.gz && find /data -mindepth 1 -delete && tar xzf /backup/wickline-data.tar.gz -C /data'
docker compose start
```

## Development

Needs Rust (stable) and Node 22.

```sh
cargo test --workspace
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo check -p wickline-core --target wasm32-unknown-unknown

cd web
npm ci
npm run typecheck
npm test
npm run build
```

Run it with synthetic data and no login, then open http://127.0.0.1:8480:

```sh
cd web && npm run build && cd ..
WICKLINE_AUTH=open WICKLINE_DEMO=1 cargo run -p wickline-server
```

For live reload, keep that server running and start `WICKLINE_BACKEND=http://127.0.0.1:8480 npm run dev` in `web/`.

Other settings: `WICKLINE_BIND`, `WICKLINE_DATA`, `WICKLINE_WEB`, `WICKLINE_LOG`.

Licences of bundled work: [LICENSES.md](LICENSES.md).
