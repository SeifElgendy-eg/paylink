# Mock Biller Contracts (gap 5)

Agreed by **Track 3** (adapters) and **Track 4** (mocks) in the first hour.
Once both have signed off below, changes need both of them.

Every **biller** mock supports two fault switches on any endpoint:

| Query param | Effect | Used by |
|---|---|---|
| `?delay_ms=<n>` | Wait `n` ms before answering | Hard case #2 (`delay_ms=12000`) |
| `?force_fail=true` | Answer with that biller's refusal format (below) | Hard case #3 |

Money in requests/responses is a decimal **string** (e.g. `"350.00"`) unless a
biller says otherwise (ElectroCo v2 uses integer piasters).
Every mock answers `GET /health` → `200 {"status":"ok"}`.

### Configuration (env vars)

| Variable | Read by | Compose value |
|---|---|---|
| `ELECTROCO_URL` | app | `http://electroco-mock:9001` |
| `AQUACO_URL` | app | `http://aquaco-mock:9002` |
| `TOPUPNET_URL` | app | `http://topupnet-mock:9003` |
| `SMS_URL` | app | `http://sms-mock:9004` |
| `AMQP_URL` | app | `amqp://guest:guest@rabbitmq:5672/%2f` |
| `ELECTROCO_V2_SECRET` | app + electroco mock | `dev-secret` (default) |
| `PAYLINK_URL` | topupnet mock (callback target) | `http://app:${APP_PORT}` |
| `SMS_DOWN` | sms mock | `false` (default) |

### How replies map to `BillerResult` (`src/biller_integration/mod.rs`)

| Biller reply | `outcome` | `biller_reference` | `response_code` / `message` |
|---|---|---|---|
| ElectroCo `PAID` · AquaCo `<Status>PAID` · TopUpNet callback `success` | `Success` | biller's ref | `null` |
| ElectroCo `REFUSED` · AquaCo `soap:Fault` · TopUpNet callback `failed` | `Refused` | biller's ref if any | biller's error code / text |
| TopUpNet `202 ACCEPTED` | `Pending` | `transaction_id` | `null` |
| AquaCo status `<Status>FAILED` | `Refused` | `null` | `<ErrorCode>` (e.g. `AQ-102`) |
| TopUpNet status `pending` | `Pending` | `transaction_id` | `null` |
| Status query `NOT_FOUND` (biller never got it) | `Refused` | `null` | `"NOT_FOUND"` |
| Refused **inquiry** (ElectroCo `422`, AquaCo fault on `Inquiry`) | `BillerError::BadResponse("<code> <message>")`, e.g. `"E100 Meter not found"` | | |
| No answer in 10 s | `BillerError::Timeout` → payment `Unknown` | | |
| Connection refused / 5xx that isn't a refusal format | `BillerError::Unreachable` | | |

---

## ElectroCo v1 — REST/JSON (electricity)
**Base URL (compose):** `http://electroco-mock:9001` · Any meter has `350.00` due.

`POST /v1/inquiry`
```json
→ {"meter_number": "12345678"}
← 200 {"meter_number": "12345678", "customer_name": "Ahmed Ali", "amount_due": "350.00"}
```
`POST /v1/pay`
```json
→ {"reference": "PAY-20261218-0001", "meter_number": "12345678", "amount": "350.00"}
← 200 {"status": "PAID", "reference": "PAY-20261218-0001", "electroco_ref": "EC-7f3a9c21"}
← 422 {"status": "REFUSED", "reference": "PAY-20261218-0001", "error_code": "E101", "message": "Meter is blocked"}
```
`GET /v1/payments/{reference}` — re-query at 1/5/15 min
```json
← 200 {"reference": "PAY-20261218-0001", "status": "PAID", "electroco_ref": "EC-7f3a9c21"}
← 404 {"reference": "PAY-20261218-0001", "status": "NOT_FOUND"}
```
A refused pay is remembered as `"status": "REFUSED"` with its `error_code`.
`force_fail` on inquiry → `422 {"error_code": "E100", "message": "Meter not found"}`.

## ElectroCo v2 — REST/JSON, change request
Same server (port 9001), paths under `/v2/`. Same behaviour as v1, plus:

| v1 | v2 |
|---|---|
| `meter_number` | `meterId` |
| `reference` | `paymentRef` |
| `amount` / `amount_due` (`"350.00"`) | `amountPiasters` / `amountDuePiasters` (`35000`, integer) |
| `customer_name` | `customerName` |
| `status` | `result` |
| `electroco_ref` | `transactionId` |
| `error_code` / `message` | `errorCode` / `errorMessage` |

**Signing:** header `X-ElectroCo-Signature: <lowercase hex HMAC-SHA256(secret, raw request body)>`.
The secret is env `ELECTROCO_V2_SECRET` on both app and mock (compose default
`dev-secret`). For `GET` the body is empty, so sign the empty string. Missing or
wrong signature → `401 {"errorCode": "E401", "errorMessage": "Bad signature"}`.

```json
POST /v2/pay  → {"paymentRef": "PAY-20261218-0001", "meterId": "12345678", "amountPiasters": 35000}
              ← 200 {"result": "PAID", "paymentRef": "PAY-20261218-0001", "transactionId": "EC2-7f3a9c21"}
              ← 422 {"result": "REFUSED", "paymentRef": "PAY-20261218-0001", "errorCode": "E101", "errorMessage": "Meter is blocked"}
POST /v2/inquiry → {"meterId": "12345678"}
                 ← 200 {"meterId": "12345678", "customerName": "Ahmed Ali", "amountDuePiasters": 35000}
GET /v2/payments/{paymentRef} ← 200 {"paymentRef": "...", "result": "PAID", "transactionId": "EC2-..."} · 404 {"paymentRef": "...", "result": "NOT_FOUND"}
```
Pounds → piasters: `Decimal * 100`, must be a whole number (never floats).

## AquaCo — SOAP/XML (water)
**Base URL:** `http://aquaco-mock:9002` · `POST /soap`, `Content-Type: text/xml`,
action in header `SOAPAction`. Any account has `120.00` due.
Namespaces: `soap="http://schemas.xmlsoap.org/soap/envelope/"`, `aq="http://aquaco.example/billing"`.
**Use the `aq:` XML prefix exactly** (and `soap:` for the envelope): the mock finds
elements by their literal `<aq:Name>` tags, so another prefix bound to the same namespace won't be read.

`SOAPAction: Inquiry`
```xml
<soap:Envelope xmlns:soap="http://schemas.xmlsoap.org/soap/envelope/" xmlns:aq="http://aquaco.example/billing">
  <soap:Body><aq:InquiryRequest><aq:AccountNumber>W-1001</aq:AccountNumber></aq:InquiryRequest></soap:Body>
</soap:Envelope>
<!-- 200 -->
<soap:Envelope ...><soap:Body><aq:InquiryResponse>
  <aq:AccountNumber>W-1001</aq:AccountNumber><aq:CustomerName>Mona Hassan</aq:CustomerName><aq:AmountDue>120.00</aq:AmountDue>
</aq:InquiryResponse></soap:Body></soap:Envelope>
```
`SOAPAction: Pay`
```xml
<aq:PayRequest><aq:Reference>PAY-20261218-0002</aq:Reference><aq:AccountNumber>W-1001</aq:AccountNumber><aq:Amount>120.00</aq:Amount></aq:PayRequest>
<!-- 200 success -->
<aq:PayResponse><aq:Reference>PAY-20261218-0002</aq:Reference><aq:Status>PAID</aq:Status><aq:ConfirmationNumber>AQ-5521</aq:ConfirmationNumber></aq:PayResponse>
<!-- 500 fault (amount > due → AQ-102; force_fail → AQ-101 "Account suspended") -->
<soap:Fault>
  <faultcode>soap:Client</faultcode><faultstring>Amount exceeds bill balance</faultstring>
  <detail><aq:ErrorCode>AQ-102</aq:ErrorCode></detail>
</soap:Fault>
```
`SOAPAction: Status` — re-query: `<aq:StatusRequest><aq:Reference>…</aq:Reference></aq:StatusRequest>` →
`<aq:StatusResponse><aq:Reference>…</aq:Reference><aq:Status>PAID|FAILED|NOT_FOUND</aq:Status><aq:ErrorCode>AQ-102</aq:ErrorCode></aq:StatusResponse>`
(`ErrorCode` only when `FAILED`). All the elements above sit inside the same `soap:Envelope`/`soap:Body`.

## TopUpNet — async REST + callback (mobile top-up)
**Base URL:** `http://topupnet-mock:9003` · callback target from env `PAYLINK_URL` (compose `http://app:8080`).
No inquiry: the customer enters the amount.

```json
POST /topups → {"reference": "PAY-20261218-0003", "phone_number": "01012345678", "amount": "50.00"}
             ← 202 {"transaction_id": "TN-0c41d2", "status": "ACCEPTED"}
```
Then (≈100 ms later) `POST {PAYLINK_URL}/callbacks/topupnet`:
```json
{"transaction_id": "TN-0c41d2", "reference": "PAY-20261218-0003", "status": "success", "error_code": null}
{"transaction_id": "TN-0c41d2", "reference": "PAY-20261218-0003", "status": "failed", "error_code": "TN-301"}   // force_fail=true
```
- `?duplicate_callback=true` → sends the same callback twice (hard case #6).
- `GET /topups/{reference}` → `200 {"reference": "...", "transaction_id": "...", "status": "pending|success|failed", "error_code": null}` · `404 {"status": "NOT_FOUND"}`.

## SMS / push provider (hard case #5)
**Base URL:** `http://sms-mock:9004`
```json
POST /send → {"to": "01012345678", "channel": "SMS", "message": "Payment PAY-... completed: 352.50 EGP"}   // channel: SMS | PUSH
           ← 200 {"message_id": "MSG-91be", "status": "SENT"}
           ← 503 {"error": "provider unavailable"}   // ?down=true, or env SMS_DOWN=true
```
`?delay_ms=` works here too.

## NetCo — batch CSV (optional, internet) — Track 1
Batch CSV over HTTP, mock on port 9005 (`NETCO_URL`). Every file is UTF-8 with a header row; amounts in pounds, 2 decimals. PayLink sends a batch of one line per payment, so the answer is immediate.
- `GET /accounts/{account_number}` → `account_number,amount_due,customer_name`
- `POST /batches` (`text/csv`): `reference,account_number,amount` → `reference,status,netco_ref,error_code` per line; `status` = `ACCEPTED` or `REJECTED` (e.g. `ACCOUNT_CLOSED`). A repeated reference gets its first answer again.
- `GET /batches/{reference}` → the same result line, or `404` (never received).
- Mock switches: `?force_fail=true` → 500, `?delay_ms=N`, account starting `CLOSED` → `REJECTED,,ACCOUNT_CLOSED`.
```csv
reference,account_number,amount
PAY-20261218-0003,NET-42,250.00
```

## Settlement files (reconciliation, hard case #7) — Track 4
One CSV per biller per day, named `<biller code>-<YYYY-MM-DD>.csv`, UTF-8, header row first.
"Biller code" = `billers.code` (e.g. `ELECTROCO`).
**Where it's read from:** PayLink doesn't watch a folder. Support (or the nightly job)
sends the file's text in `POST /reconciliation/run`
(`{"biller_code", "settlement_date", "source_file", "content"}`). The same
(biller, date, `source_file`) twice → `409`.
Rules: `reference` 1–100 chars, listed at most once (a repeat is flagged `DUPLICATE`),
`amount` ≥ 0 with at most 2 decimals, `source_file` ≤ 255 chars; a bad line → `400` naming the line.
Lists only payments the biller **received**. `amount` is always pounds as a decimal
string (ElectroCo v2 too); `settled_at` is UTC ISO-8601.
```csv
reference,amount,status,settled_at
PAY-20261218-0001,350.00,SETTLED,2026-12-18T21:00:00Z
PAY-20261218-0002,120.00,REVERSED,2026-12-18T21:00:00Z
```
`status`: `SETTLED` (biller kept the money) or `REVERSED` (biller gave it back).

---
**Signed off:** Track 3 ☐ · Track 4 ☑
