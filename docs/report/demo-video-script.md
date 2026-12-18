# 8-minute Demo Video — script (Track 4 leads)

Record against `docker compose up -d` (2-command README). The demo page at
`http://localhost:8080/` covers register, login, top-up and balance; everything
else is `curl` in a terminal (the page has no pay form). The API description is
at `http://localhost:8080/api-docs/openapi.json` (JSON; open it in Firefox for
the built-in viewer, there is no Swagger UI page). Keep each part to its time.

The brief asks the video to show at least: **paying a bill through a mock
biller** (2:45), **a failed payment being refunded** (4:00) and **the pipeline
deploying** (6:15).

| Time | What to show | Who talks |
|---|---|---|
| 0:00–0:45 | What PayLink is; architecture (package) diagram | T1 |
| 0:45–1:45 | Demo page: register, login, top up, see balance (ledger-based) | T1 |
| 1:45–2:45 | Admin: add biller/service, change a fee → next inquiry uses it (no restart) | T2 |
| 2:45–4:00 | Inquiry + pay a bill → Completed; the payment's timeline (`GET /payments/{reference}`) | T3 |
| 4:00–5:15 | Hard cases live: duplicate request, ElectroCo timeout → Unknown, AquaCo refusal → Failed → Refunded | T3 |
| 5:15–6:15 | SMS outage → payment still completes, retries → undelivered; reconciliation mismatch report | T4 |
| 6:15–7:15 | CI green, coverage (92.33% of domain lines on main after #39), load test result, CD deploy + rollback run, ElectroCo v2 diff | T4 |
| 7:15–8:00 | What we learned / AI usage, closing | All |

## Commands (fish shell)

Checked step by step on 2026-12-19 against the compose stack. Bash users: replace
`set X (cmd)` with `X=$(cmd)`.

### Before recording (not on camera)

```fish
docker compose up -d
set B http://localhost:8080
# There is no endpoint that creates an admin: register one, then promote it in SQL.
curl -s -XPOST $B/auth/register -H 'content-type: application/json' -d '{"full_name":"Demo Admin","phone_number":"01100000001","email":"admin@paylink.test","password":"Admin!2026"}'
docker compose exec postgres psql -U paylink -d paylink -c "update accounts set role='ADMIN' where email='admin@paylink.test'"
set ADMIN (curl -s -XPOST $B/auth/login -H 'content-type: application/json' -d '{"identifier":"admin@paylink.test","password":"Admin!2026"}' | jq -r .token)
# Service ids for the curl steps:
curl -s $B/billers | jq -r '.[] | .code + " " + .services[0].id'
set EC <ElectroCo service id>; set AQ <AquaCo service id>; set NC <NetCo service id>
```

### 0:45 Demo page

Fill in name, phone (`01012345678`), email, password → **Register** → **Login**
→ amount `1000.00` → **Top-up** → **Refresh balance**. Then copy the token for curl:

```fish
set T (curl -s -XPOST $B/auth/login -H 'content-type: application/json' -d '{"identifier":"01012345678","password":"<password>"}' | jq -r .token)
```

### 1:45 Admin

```fish
curl -s -XPUT $B/admin/fee-rules/$EC -H "authorization: Bearer $ADMIN" -H 'content-type: application/json' -d '{"fee_type":"FIXED","fixed_amount":"5.00"}'
curl -s -XPOST $B/payments/inquiry -H "authorization: Bearer $T" -H 'content-type: application/json' -d '{"biller_service_id":"'$EC'","fields":{"meter_number":"12345678"}}'   # service_fee is now 5.00
set GAS (curl -s -XPOST $B/admin/billers -H "authorization: Bearer $ADMIN" -H 'content-type: application/json' -d '{"code":"GASCO","name":"GasCo","protocol":"REST","adapter_key":"electroco"}' | jq -r .id)
curl -s -XPOST $B/admin/services -H "authorization: Bearer $ADMIN" -H 'content-type: application/json' -d '{"biller_id":"'$GAS'","name":"Gas bill","required_fields":["meter_number"],"min_amount":"5.00","max_amount":"5000.00"}'
curl -s $B/billers | jq -r '.[].name'                                       # GasCo is listed
# afterwards: fee back to 2.50, GasCo off
curl -s -XPUT $B/admin/fee-rules/$EC -H "authorization: Bearer $ADMIN" -H 'content-type: application/json' -d '{"fee_type":"FIXED","fixed_amount":"2.50"}'
curl -s -XPATCH $B/admin/billers/$GAS -H "authorization: Bearer $ADMIN" -H 'content-type: application/json' -d '{"is_active":false}'
```

### 2:45 Pay a bill

```fish
curl -s -XPOST $B/payments/inquiry -H "authorization: Bearer $T" -H 'content-type: application/json' -d '{"biller_service_id":"'$EC'","fields":{"meter_number":"12345678"}}'
curl -s -XPOST $B/payments -H "authorization: Bearer $T" -H 'content-type: application/json' -H "Idempotency-Key: "(uuidgen) -d '{"biller_service_id":"'$EC'","bill_amount":"350.00","fields":{"meter_number":"12345678"}}' | jq '{reference,status}'
curl -s $B/payments/<reference> | jq '{status: .payment.status, timeline}'   # timeline + ledger rows
curl -s $B/wallets/me -H "authorization: Bearer $T" | jq '{available_balance,held_balance}'
```

### 4:00 Hard cases

```fish
# Duplicate: same key twice → same payment, charged once; same key + other body → 409
set K (uuidgen)
curl -s -XPOST $B/payments -H "authorization: Bearer $T" -H 'content-type: application/json' -H "Idempotency-Key: $K" -d '{"biller_service_id":"'$EC'","bill_amount":"350.00","fields":{"meter_number":"12345678"}}' | jq '{reference,status}'
# (run the same line again, then once with "300.00")

# Timeout → Unknown. The app can't pass ?delay_ms to the mock, so freeze the mock instead:
docker compose pause electroco-mock
curl -s -XPOST $B/payments -H "authorization: Bearer $T" -H 'content-type: application/json' -H "Idempotency-Key: "(uuidgen) -d '{"biller_service_id":"'$EC'","bill_amount":"350.00","fields":{"meter_number":"12345678"}}' | jq '{reference,status}'   # ~10 s, then UNKNOWN, money held
docker compose unpause electroco-mock

# AquaCo refusal: any account owes 120.00, paying more gets fault AQ-102 → FAILED → REFUNDED
curl -s -XPOST $B/payments -H "authorization: Bearer $T" -H 'content-type: application/json' -H "Idempotency-Key: "(uuidgen) -d '{"biller_service_id":"'$AQ'","bill_amount":"150.00","fields":{"account_number":"W-1001"}}' | jq '{reference,status,failure_reason,biller_response_code}'
curl -s $B/wallets/me -H "authorization: Bearer $T" | jq '{available_balance,held_balance}'   # money is back
```

### 5:15 SMS outage + reconciliation

UNDELIVERED needs 3 retries one minute apart (about 3–4 minutes), so start
this before the 4:00 part and come back to it, or cut the wait.

```fish
env SMS_DOWN=true docker compose up -d sms-mock
curl -s -XPOST $B/payments -H "authorization: Bearer $T" -H 'content-type: application/json' -H "Idempotency-Key: "(uuidgen) -d '{"biller_service_id":"'$NC'","bill_amount":"100.00","fields":{"account_number":"NET-7"}}' | jq '{reference,status}'   # COMPLETED anyway
curl -s $B/notifications -H "authorization: Bearer $T" | jq '.[:2][] | {channel,status,retry_count}'   # FAILED → … → UNDELIVERED
docker compose up -d sms-mock          # provider back up

# Settlement file lists the refunded AquaCo payment as SETTLED → discrepancy
curl -s -XPOST $B/reconciliation/run -H "authorization: Bearer $ADMIN" -H 'content-type: application/json' -d '{"biller_code":"AQUACO","settlement_date":"2026-12-19","source_file":"AQUACO-2026-12-19.csv","content":"reference,amount,status,settled_at\n<AquaCo reference>,152.50,SETTLED,2026-12-19T21:00:00Z\n"}' | jq '{total_matched,total_discrepancies,discrepancies}'
```

### 6:15 Pipeline

```fish
gh run list -L 5
gh workflow run "CD (local deploy)" --ref main; and sleep 5; and gh run watch (gh run list --workflow "CD (local deploy)" -L 1 --json databaseId --jq '.[0].databaseId')
```

Then show the rollback run (`docs/report/rollback.md`), the CI coverage
summary (92.33% lines on run 50406980778), `docs/report/load-test.md`, and the v2 diff:
`git diff --stat ae89f66^1 ae89f66` (PR #12 changed only `src/biller_integration/`, the crate list in `Cargo.toml` / `Cargo.lock` and the progress file).
