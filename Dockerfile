# syntax=docker/dockerfile:1

FROM rust:1.96-bookworm AS builder

# aws-lc-rs (pulled in by rustls) needs cmake at build time.
RUN apt-get update \
    && apt-get install -y --no-install-recommends cmake \
    && rm -rf /var/lib/apt/lists/*

WORKDIR /app

# Cache dependencies separately from application sources.
COPY Cargo.toml Cargo.lock ./
RUN mkdir src \
    && printf 'fn main() {}\n' > src/main.rs \
    && cargo build --release --locked \
    && rm -rf src

COPY src ./src
# COPY may preserve source mtimes older than the dummy build, which would make
# Cargo skip recompiling. Bump mtimes so the real sources are always rebuilt.
RUN touch src/*.rs && cargo build --release --locked

FROM debian:bookworm-slim AS runtime

RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --create-home --uid 10001 bot

COPY --from=builder /app/target/release/tg-llm-bot /usr/local/bin/tg-llm-bot

USER bot
ENTRYPOINT ["tg-llm-bot"]
