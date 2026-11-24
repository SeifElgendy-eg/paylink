# PayLink

Rust. Database: TBD. Port: TBD (set in `.env`).

```bash
docker compose up --build
curl http://localhost:8080/health
```

Checks (same as CI): `cargo build && cargo fmt --check && cargo clippy -- -D warnings && cargo test`
