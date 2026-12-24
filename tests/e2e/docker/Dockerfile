FROM rust:1.99-trixie AS builder
WORKDIR /app
COPY . .

RUN --mount=type=cache,target=/usr/local/cargo/registry,id=nmoose-cargo-registry,sharing=shared \
    --mount=type=cache,target=/app/target,id=nmoose-target,sharing=locked \
    cargo build --release --locked -p nmoose-e2e-node \
    && cp target/release/nmoose-e2e-node /nmoose-e2e-node

FROM debian:trixie-slim
RUN useradd -r -u 1000 app
USER app

COPY --from=builder /nmoose-e2e-node /nmoose-e2e-node

EXPOSE 8080

CMD ["/nmoose-e2e-node"]