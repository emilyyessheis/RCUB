# syntax=docker/dockerfile:1
# RCUB for a VDS: multi-arch (linux/amd64 + linux/arm64).
# Build:  docker build -t rcub .
# Ready image: ghcr.io/emilyyessheis/rcub:latest (see compose.yaml)

FROM rust:1-bookworm AS builder
WORKDIR /build
COPY Cargo.toml Cargo.lock ./
COPY src ./src
COPY core ./core
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/build/target \
    cargo build --release --locked \
 && cp target/release/rcub /usr/local/bin/rcub

FROM debian:bookworm-slim AS runtime
ENV DEBIAN_FRONTEND=noninteractive \
    HOME=/data \
    RCUB_DOCKER=1 \
    RCUB_CONFIG=/data/config.json \
    RCUB_SESSION=/data/rcub.session \
    RCUB_MODULES_DIR=/data/modules_loaded \
    RCUB_FORMS_FILE=/data/.rcub_forms.json \
    RCUB_INLINE_OFFSET_FILE=/data/.rcub_inline_offset \
    RCUB_COMMANDS=/app/commands.json \
    MCUB_HOST=0.0.0.0 \
    MCUB_PORT=8080 \
    PYTHONUNBUFFERED=1 \
    PIP_DISABLE_PIP_VERSION_CHECK=1 \
    VIRTUAL_ENV=/data/.venv \
    PATH=/data/.venv/bin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin
RUN apt-get update \
 && apt-get install -y --no-install-recommends \
      ca-certificates curl git procps python3 python3-pip python3-venv tzdata util-linux \
 && rm -rf /var/lib/apt/lists/* \
 && groupadd --gid 10001 rcub \
 && useradd --uid 10001 --gid 10001 --home-dir /data --shell /bin/sh rcub \
 && mkdir -p /app /data \
 && chown rcub:rcub /data
WORKDIR /data
COPY --from=builder /usr/local/bin/rcub /app/rcub
COPY core /app/core
COPY commands.json config.example.json /app/
COPY docker-entrypoint.sh /usr/local/bin/docker-entrypoint.sh
RUN chmod 0755 /app/rcub /usr/local/bin/docker-entrypoint.sh
EXPOSE 8080
VOLUME ["/data"]
HEALTHCHECK --interval=30s --timeout=5s --start-period=20s --retries=3 \
  CMD curl -fsS http://127.0.0.1:8080/ >/dev/null || exit 1
ENTRYPOINT ["/usr/local/bin/docker-entrypoint.sh"]
CMD ["/app/rcub"]
