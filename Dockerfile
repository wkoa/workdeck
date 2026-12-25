# syntax=docker/dockerfile:1
FROM rust:1-slim AS builder

WORKDIR /src
RUN apt-get update && apt-get install -y --no-install-recommends git ca-certificates pkg-config libssl-dev && rm -rf /var/lib/apt/lists/*

COPY Cargo.toml Cargo.lock ./
COPY crates ./crates
COPY web ./web
RUN cargo build --release -p workdeck-server

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates libssl3 && rm -rf /var/lib/apt/lists/* \
    && useradd --create-home --shell /usr/sbin/nologin workdeck \
    && mkdir -p /var/lib/workdeck-data /var/lib/workdeck-authority /data \
    && chown -R workdeck:workdeck /var/lib/workdeck-data /var/lib/workdeck-authority /data \
    && chmod 0700 /var/lib/workdeck-authority

WORKDIR /app
COPY --from=builder /src/target/release/workdeck-server /usr/local/bin/workdeck-server
COPY web ./web
RUN chown -R workdeck:workdeck /app

ENV WORKDECK_AUTHORITY_DIR=/var/lib/workdeck-authority

USER workdeck
VOLUME ["/var/lib/workdeck-data", "/var/lib/workdeck-authority"]
EXPOSE 8787
ENTRYPOINT ["workdeck-server"]
CMD ["--bind", "0.0.0.0:8787", "--web-dir", "/app/web", "--data-dir", "/var/lib/workdeck-data", "--authority-dir", "/var/lib/workdeck-authority"]
