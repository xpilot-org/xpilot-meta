# syntax=docker/dockerfile:1
# Build a small static (musl) xpilot-meta binary and ship it on scratch.
FROM rust:1-alpine AS build
RUN apk add --no-cache musl-dev
WORKDIR /src
COPY Cargo.toml Cargo.lock* ./
COPY src ./src
RUN cargo build --release --locked 2>/dev/null || cargo build --release
RUN strip target/release/xpilot-meta

FROM scratch
COPY --from=build /src/target/release/xpilot-meta /xpilot-meta
# UDP 5500 registration, UDP 4401 report, TCP 4400-4403 query ports.
EXPOSE 5500/udp 4401/udp 4400 4401 4402 4403
ENTRYPOINT ["/xpilot-meta"]
