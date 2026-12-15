FROM rust:1-slim-bookworm AS build
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY src src
RUN cargo build --release --locked

FROM gcr.io/distroless/cc-debian12:nonroot
COPY --from=build /src/target/release/sprig-mcp /usr/local/bin/sprig-mcp
ENV SPRIG_HTTP=0.0.0.0:3000
EXPOSE 3000
ENTRYPOINT ["sprig-mcp"]
