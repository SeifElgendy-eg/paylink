FROM rust:1.91-slim AS build
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY src/ src/
RUN cargo build --release

FROM debian:bookworm-slim
COPY --from=build /src/target/release/paylink /usr/local/bin/paylink
USER nobody
CMD ["paylink"]
