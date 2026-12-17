# 8-minute Demo Video — script (Track 4 leads)

Record against `docker compose up` (2-command README). Use the Swagger/OpenAPI
page or the demo web page. Keep each part to its time.

| Time | What to show | Who talks |
|---|---|---|
| 0:00–0:45 | What PayLink is; architecture diagram | T1 |
| 0:45–1:45 | Register, login, top up, see balance (ledger-based) | T1 |
| 1:45–2:45 | Admin: add biller/service, change a fee → next inquiry uses it (no restart) | T2 |
| 2:45–4:00 | Inquiry + pay a bill → Completed; support views the payment's timeline | T3 |
| 4:00–5:15 | Hard cases live: duplicate request, ElectroCo 12 s timeout → Unknown, AquaCo refusal → Refunded | T3 |
| 5:15–6:15 | SMS outage → payment still completes, retries → undelivered; reconciliation mismatch report | T4 |
| 6:15–7:15 | CI pipeline green, coverage %, load test result, ElectroCo v2 diff | T4 |
| 7:15–8:00 | What we learned / AI usage, closing | All |
