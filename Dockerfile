FROM rust:1-bookworm AS builder
WORKDIR /src
COPY . .
RUN cargo build --locked --release -p plandelta-backend

FROM debian:bookworm-slim AS runtime
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates curl \
    && rm -rf /var/lib/apt/lists/* \
    && groupadd --gid 10001 plandelta \
    && useradd --uid 10001 --gid 10001 --no-create-home --shell /usr/sbin/nologin plandelta \
    && mkdir -p /var/lib/plandelta/uploads \
    && chown -R plandelta:plandelta /var/lib/plandelta
COPY --from=builder /src/target/release/plandelta-backend /usr/local/bin/plandelta-backend
ENV PLANDELTA_BIND=0.0.0.0:3000
ENV PLANDELTA_UPLOAD_DIR=/var/lib/plandelta/uploads
EXPOSE 3000
USER 10001:10001
HEALTHCHECK --interval=30s --timeout=5s --start-period=20s --retries=3 CMD curl --fail --silent http://127.0.0.1:3000/ready || exit 1
ENTRYPOINT ["/usr/local/bin/plandelta-backend"]
