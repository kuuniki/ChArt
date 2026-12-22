# syntax=docker/dockerfile:1

FROM node:22-trixie-slim AS web
WORKDIR /src/web
COPY web/package.json web/package-lock.json ./
RUN npm ci
COPY web/ ./
RUN npm run build

FROM rust:1-trixie AS server
WORKDIR /src
# The target host has no AVX, so never build for the CPU of the build machine.
ENV RUSTFLAGS="-C target-cpu=x86-64"
COPY Cargo.toml Cargo.lock ./
COPY crates/ crates/
RUN cargo build --release --locked -p wickline-server

FROM debian:trixie-slim
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates \
    && rm -rf /var/lib/apt/lists/* \
    && install -d -o 1000 -g 1000 -m 0700 /data
COPY --from=server /src/target/release/wickline-server /usr/local/bin/wickline-server
COPY --from=web /src/web/dist/ /app/web/
COPY LICENSES.md /app/LICENSES.md
ENV WICKLINE_DATA=/data \
    WICKLINE_WEB=/app/web \
    WICKLINE_BIND=0.0.0.0:8480
USER 1000:1000
VOLUME ["/data"]
EXPOSE 8480
# The slim image has no curl; bash can open the socket itself.
HEALTHCHECK --interval=30s --timeout=5s --start-period=10s --retries=3 \
    CMD ["bash", "-c", "exec 3<>/dev/tcp/127.0.0.1/8480 && printf 'GET /healthz HTTP/1.0\\r\\nHost: localhost\\r\\n\\r\\n' >&3 && head -n1 <&3 | grep -q ' 200'"]
ENTRYPOINT ["/usr/local/bin/wickline-server"]
