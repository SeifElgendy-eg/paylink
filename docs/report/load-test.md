# Load test (NFR-2: 100 payments a second for 60 seconds)

**Result: passed.** 6,000 bill payments in 60 seconds at a steady 100 a second.
Every one came back `201 COMPLETED`, nothing crashed, the database pool never
ran out, and every balance adds up afterwards.

Run on 2026-12-19 (Cairo time) by Seif Eldin Elgendy, against `main` at `802ecf1`.

## Machine

| | |
|---|---|
| CPU | Intel Core i5-1240P (12 cores, 16 threads), laptop |
| RAM | 16 GB |
| OS | Arch Linux, kernel 7.3.6, Docker 29.10.1, Compose 5.8.1 |
| Stack | `docker compose up -d --build`: app, Postgres 17, RabbitMQ, the 5 mocks and the SMS mock, all on the same laptop as the load generator |
| App settings | compose defaults: DB pool `DB_MAX_CONNECTIONS` = 20, release build |

## How we ran it

```
python3 scripts/load_test.py
```

The script (`scripts/load_test.py`, Python asyncio + aiohttp):

1. **Setup, not timed:** registers 1,300 customers, logs each in and tops each
   up with 500 EGP (12.7 s).
2. **Timed part:** sends 6,000 `POST /payments` at 100 a second for 60 s.
   Each payment is a 10 EGP ElectroCo bill (12.50 with the fee) with its own
   `Idempotency-Key`. Payments go round-robin over the customers, so nobody
   gets more than 5 in a minute. That keeps us under the fraud rules
   (5 payments per 60 s, 5,000 EGP a day): we're testing throughput, not the
   fraud chain.

The ElectroCo mock answers straight away (no `delay_ms`), so the numbers show
what PayLink itself costs per payment: fraud checks, wallet lock, ledger
entries, audit row, biller call and event publishing.

## Numbers

| | |
|---|---|
| Payments sent | 6,000 in 60.0 s (100.0 a second) |
| Answered | 6,000 within 60.0 s (100.0 a second achieved) |
| HTTP status | `201`: 6,000 · anything else: 0 |
| Payment status | `COMPLETED`: 6,000 |
| Client errors / timeouts | 0 |
| Latency | p50 13 ms · p95 16 ms · p99 17 ms · max 48 ms |
| App container restarts | 0 (before and after) |
| `pool` / `timed out` in app logs | 0 lines (also 0 `error` / `panic` lines) |

## Checks afterwards (SQL)

Run with `docker compose exec postgres psql -U paylink -d paylink`. Balances
are summed from `ledger_entries` by type (AGENTS.md §4b): available = TOP_UP +
REFUND + COMMISSION + FEE_INCOME + RELEASE_HOLD − HOLD, and
held = HOLD − RELEASE_HOLD − FINAL_CHARGE.

| Check | Result |
|---|---|
| Wallets with a negative available balance | 0 of 1,312 |
| Wallets with a negative held balance | 0 |
| Payments with two `FINAL_CHARGE` rows | 0 |
| COMPLETED / FAILED / REFUNDED payments with money still held | 0 |
| Payments left in a non-final state | 0 |
| Load-test payments | 6,020 COMPLETED, 75,250.00 EGP in total (= 6,020 × 12.50; the extra 20 are from a 20-payment trial run just before) |
| Notifications | 12,048 rows, all `SENT` (SMS + push for each payment, including 4 from the smoke test) |

## What we'd keep in mind

- **Same machine.** The load generator, the app, Postgres and the mocks all
  shared one laptop, and the mocks answer instantly. A real biller that takes
  a second or two would keep each request open longer, so the number of
  in-flight requests (and DB connections held during the biller call) would
  go up. We didn't test that.
- **We didn't look for the ceiling.** We only checked the 100 a second the NFR
  asks for. With p99 at 17 ms there's clearly headroom, but we didn't measure
  how much.
- **Memory.** After the run the app container sat at about 1.7 GB. We didn't
  measure it before the run, so we can't say whether that's growth or just
  the allocator holding on to memory. Worth a look before a real deployment.
