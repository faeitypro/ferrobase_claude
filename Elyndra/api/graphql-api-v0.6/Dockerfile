# syntax=docker/dockerfile:1
# Image multi-architecture (amd64, arm64, arm/v7, arm/v6) : binaire statique musl.
FROM rust:1-alpine AS build
RUN apk add --no-cache musl-dev build-base
WORKDIR /src
COPY Cargo.toml Cargo.lock* ./
COPY src ./src
COPY panel ./panel
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/target \
    cargo build --release && cp target/release/graphql-api /graphql-api

FROM alpine:3.20
RUN apk add --no-cache ca-certificates tzdata \
 && addgroup -S api && adduser -S -G api api \
 && mkdir -p /app/data /app/logs /app/certs && chown -R api:api /app
WORKDIR /app
COPY --from=build /graphql-api /usr/local/bin/graphql-api
USER api
ENV HOST=0.0.0.0 PORT=8443
VOLUME ["/app/data", "/app/logs", "/app/certs"]
EXPOSE 8443
HEALTHCHECK --interval=30s --timeout=5s --start-period=15s --retries=3 \
  CMD ["graphql-api", "--healthcheck"]
ENTRYPOINT ["graphql-api"]
