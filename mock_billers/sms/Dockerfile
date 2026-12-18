FROM rust:1.91-slim AS build
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY src/ src/
RUN cargo build --release --locked

FROM debian:bookworm-slim
COPY --from=build /src/target/release/sms-mock /usr/local/bin/mock
USER nobody
EXPOSE 9004
CMD ["mock"]
