# Mock Biller Contracts (gap 5)

Agreed by **Track 3** (adapters) and **Track 4** (mocks) in the first hour.
Once both have signed off below, changes need both of them.

Every mock supports two fault switches on any endpoint:

| Query param | Effect | Used by |
|---|---|---|
| `?delay_ms=<n>` | Wait `n` ms before answering | Hard case #2 (`delay_ms=12000`) |
| `?force_fail=true` | Answer with that biller's refusal format | Hard case #3 |

Money in requests/responses is a decimal **string** (e.g. `"350.00"`) unless a
biller says otherwise (ElectroCo v2 uses integer piasters).

---

## ElectroCo v1 — REST/JSON (electricity)
**Base URL (compose):** `http://electroco-mock:9001`
- `POST /v1/inquiry` — request: _(fill)_ · response: _(fill)_
- `POST /v1/pay` — request: _(fill)_ · success: _(fill)_ · refusal: _(fill)_
- `GET /v1/payments/{reference}` — status query used by the 1/5/15-min re-query

## ElectroCo v2 — REST/JSON, change request
Field renames: _(fill: old → new)_ · Amounts in **piasters** (integer) ·
Signing: header _(fill)_ = _(fill: algorithm + what is signed)_

## AquaCo — SOAP/XML (water)
**Base URL:** `http://aquaco-mock:9002`
- `POST /soap` with `SOAPAction: Inquiry` — envelope: _(fill)_
- `POST /soap` with `SOAPAction: Pay` — success envelope: _(fill)_ · fault with error code: _(fill)_

## TopUpNet — async REST + callback (mobile top-up)
**Base URL:** `http://topupnet-mock:9003`
- `POST /topups` → `202 Accepted` + `{ "transaction_id": ... }` _(fill)_
- Callback: `POST {PAYLINK_URL}/callbacks/topupnet` body _(fill)_
- `?duplicate_callback=true` → sends the same success callback twice (hard case #6)

## NetCo — batch CSV (optional, internet) — Track 1
File format: _(fill: columns)_ · Where it's dropped/read: _(fill)_

## Settlement files (reconciliation, hard case #7) — Track 4
Format per biller: _(fill: columns, e.g. reference, amount, status, date)_

---
**Signed off:** Track 3 ☐ · Track 4 ☐
