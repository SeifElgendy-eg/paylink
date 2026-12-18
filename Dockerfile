FROM rust:1.91-slim AS build
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY src/ src/
# Migrations are embedded into the binary at compile time (sqlx::migrate!).
COPY migrations/ migrations/
COPY seed/ seed/
# The demo page is embedded at compile time (include_str!).
COPY static/ static/
RUN cargo build --release --locked

FROM debian:bookworm-slim
COPY --from=build /src/target/release/paylink /usr/local/bin/paylink
USER nobody
EXPOSE 8080
CMD ["paylink"]
