# syntax=docker/dockerfile:1

FROM rust:1.100-trixie AS source
RUN rustup target add wasm32-unknown-unknown
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY crates/ crates/

# The indicators for the browser, and the engine for scripts. The server gets the same ones for alerts.
FROM source AS wasm
# Downloads of its own: this stage and the server build at the same time, and two cargos that unpack into one
# folder stop with "File exists".
RUN --mount=type=cache,target=/usr/local/cargo/registry,id=wickit-wasm-registry \
    --mount=type=cache,target=/src/target,id=wickit-wasm \
    cargo build --release --locked --target wasm32-unknown-unknown -p wickit-indicators-wasm --no-default-features \
    && install -D -m 0644 target/wasm32-unknown-unknown/release/wickit_indicators_wasm.wasm /out/indicators.wasm \
    && cargo build --release --locked --target wasm32-unknown-unknown -p wickit-indicators-wasm \
    && install -D -m 0644 target/wasm32-unknown-unknown/release/wickit_indicators_wasm.wasm /out/scripts.wasm

FROM node:22-trixie-slim AS web
WORKDIR /src/web
COPY web/package.json web/package-lock.json ./
RUN --mount=type=cache,target=/root/.npm npm ci
COPY web/ ./
COPY --from=wasm /out/ src/indicators/
RUN npm run build

FROM source AS server
# The NAS has no AVX, so never build for the CPU of the build machine.
ENV RUSTFLAGS="-C target-cpu=x86-64"
# Fewer jobs need less memory. scripts/deploy.sh picks the number.
ARG JOBS=2
# The caches keep finished libraries between builds, so an update only compiles what changed.
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/target \
    cargo build --release --locked -j "$JOBS" -p wickit-server \
    && install -D target/release/wickit-server /out/wickit-server

FROM debian:trixie-slim
RUN install -d -o 1000 -g 1000 -m 0700 /data /keys
COPY --from=server /etc/ssl/certs/ca-certificates.crt /etc/ssl/certs/ca-certificates.crt
COPY --from=server /out/wickit-server /usr/local/bin/wickit-server
COPY --from=web /src/web/dist/ /app/web/
COPY LICENSES.md /app/LICENSES.md
ENV WICKIT_DATA=/data \
    WICKIT_KEY_FILE=/keys/vault.key \
    WICKIT_WEB=/app/web \
    WICKIT_BIND=0.0.0.0:8095
USER 1000:1000
LABEL app=wickit
VOLUME ["/data", "/keys"]
EXPOSE 8095
# The slim image has no curl; bash can open the socket itself.
HEALTHCHECK --interval=30s --timeout=5s --start-period=10s --retries=3 \
    CMD ["bash", "-c", "exec 3<>/dev/tcp/127.0.0.1/8095 && printf 'GET /healthz HTTP/1.0\\r\\nHost: localhost\\r\\n\\r\\n' >&3 && head -n1 <&3 | grep -q ' 200'"]
ENTRYPOINT ["/usr/local/bin/wickit-server"]
