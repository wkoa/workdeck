# syntax=docker/dockerfile:1
FROM rust:1.85-slim AS builder

WORKDIR /src
RUN apt-get update && apt-get install -y --no-install-recommends git ca-certificates && rm -rf /var/lib/apt/lists/*

COPY Cargo.toml ./
COPY crates ./crates
RUN cargo build --release -p workdeck-server

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates && rm -rf /var/lib/apt/lists/* \
    && useradd --create-home --shell /usr/sbin/nologin workdeck

WORKDIR /app
COPY --from=builder /src/target/release/workdeck-server /usr/local/bin/workdeck-server
COPY web ./web
RUN chown -R workdeck:workdeck /app

USER workdeck
EXPOSE 8787
ENTRYPOINT ["workdeck-server"]
CMD ["--bind", "0.0.0.0:8787", "--web-dir", "/app/web", "--demo"]
