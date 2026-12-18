FROM rust:1.91-slim AS build
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY src/ src/
RUN cargo build --release --locked

FROM debian:bookworm-slim
COPY --from=build /src/target/release/electroco-mock /usr/local/bin/mock
USER nobody
EXPOSE 9001
CMD ["mock"]
