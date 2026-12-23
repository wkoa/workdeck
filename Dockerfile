# syntax=docker/dockerfile:1
FROM rust:1-slim AS builder

WORKDIR /src
RUN apt-get update && apt-get install -y --no-install-recommends git ca-certificates pkg-config libssl-dev && rm -rf /var/lib/apt/lists/*

COPY Cargo.toml Cargo.lock ./
COPY crates ./crates
RUN cargo build --release -p workdeck-server

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates libssl3 && rm -rf /var/lib/apt/lists/* \
    && useradd --create-home --shell /usr/sbin/nologin workdeck \
    && mkdir -p /data && chown -R workdeck:workdeck /data

WORKDIR /app
COPY --from=builder /src/target/release/workdeck-server /usr/local/bin/workdeck-server
COPY web ./web
RUN chown -R workdeck:workdeck /app

USER workdeck
VOLUME ["/data"]
EXPOSE 8787
ENTRYPOINT ["workdeck-server"]
CMD ["--bind", "0.0.0.0:8787", "--web-dir", "/app/web", "--data-dir", "/data"]
