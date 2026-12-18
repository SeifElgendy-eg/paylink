# Design Pattern Note: Adapter + Factory

**Authors:** Marwan Mohammed Hassan (Track 3: trait, v1, AquaCo, TopUpNet, factory) ·
Seif Eldin Elgendy (Track 4: ElectroCo v2; NetCo for Track 1)
**Module:** `src/biller_integration/` · **AI tools:** Gemini (Track 3), Claude (v2, NetCo)

## 1. Problem

PayLink pays bills to billers that all speak differently:

| Biller | How it talks |
|---|---|
| ElectroCo v1 | REST/JSON, `meter_number`, amounts in pounds |
| ElectroCo v2 (change request) | REST/JSON with renamed fields (`meterId`, `paymentRef`), amounts in integer piasters, HMAC-SHA256 signature on every request |
| AquaCo | SOAP/XML, errors come back as `soap:Fault` |
| TopUpNet | answers `202 Accepted`, sends the real result later to a callback (FR-14) |
| NetCo | CSV batches over HTTP |

NFR-4 and hard case #8 say adding or changing a biller may only touch
`src/biller_integration/` and configuration. The payment engine must not know
whether it's talking JSON, XML or CSV. And every biller call has to give up
after 10 seconds so a slow biller turns the payment Unknown instead of hanging
it (hard case #2).

So there are really two problems: translating each biller into one shape
(Adapter), and picking the right translator for a payment without the payment
code naming any biller (Factory).

## 2. Before (without the patterns)

In the skeleton both pieces were stubs: the `BillerAdapter` trait existed as a
contract and `BillerFactory::for_key` was `todo!("Track 3: match adapter_key =>
adapter")`. The naive version we were trying to avoid is the payment service
branching on the biller itself:

```rust
// inside execute_payment, the version we didn't want
let outcome = match biller.code.as_str() {
    "ELECTROCO" => {
        let body = json!({"meter_number": m, "amount": amount.to_string()});
        let resp = http.post(format!("{ELECTROCO_URL}/v1/pay")).json(&body).send().await?;
        resp.json::<Value>().await?["status"] == "PAID"
    }
    "AQUACO" => { /* build a SOAP envelope, parse XML, look for soap:Fault */ }
    "TOPUPNET" => { /* 202 means "wait for the callback" */ }
    _ => return Err(AppError::Internal("unknown biller".into())),
};
```

Every new biller or API version edits the payment engine, which three other
people were also editing. The v2 change alone (renamed fields, piasters,
signing) would have landed in the middle of the money code, and testing the
payment logic would need real HTTP and XML.

## 3. AI prompts and answers

From the Track 3 prompt log (Gemini), one prompt per adapter, all test-first:

> Shared `docs/contracts/mock-billers.md` and the `src/biller_integration/`
> files to implement the ElectroCo v1 REST/JSON adapter and 10 s timeout
> test-first.

Answer: `electroco_v1.rs` with 6 unit tests (inquiry, pay, quote and result
parsing, timeout) and a `BillerAdapter` implementation.

> Implement the AquaCo SOAP/XML adapter with `quick-xml` test-first according
> to the mock biller contract.

Answer: `aquaco.rs` with 4 tests for the `soap:`/`aq:` envelopes, inquiry, pay,
`soap:Fault` and status.

> Implement the TopUpNet async REST + callback adapter test-first.

Answer: `topupnet.rs`, `202 Accepted` → `BillerOutcome::Pending`, plus
`parse_callback` for success and failed callbacks.

> Implement `BillerFactory::for_key` test-first in `src/biller_integration/mod.rs`.

Answer: two tests (a known key gives an adapter, an unknown key gives `None`)
and a `match` from `adapter_key` to `Arc<dyn BillerAdapter>`.

For ElectroCo v2 (Track 4 log, Claude): "`electroco_v2.rs` implementing
`BillerAdapter`; unit-test mapping, piaster conversion (Decimal) and signature
first. NFR-4 says only `src/biller_integration/` + config may change."

As with State, these were "build it with the pattern" prompts. There was no
working "before" to refactor, only the stubs.

## 4. Critique of the AI's answers

**Fixed: v1 didn't compile.** Gemini used `reqwest::RequestBuilder::json()`,
but our `reqwest` is built without the `json` feature. We set the
`Content-Type` header and sent the serialized bytes by hand, the same way
`electroco_v2.rs` already did.

**Fixed: AquaCo didn't compile either.** It compared `quick-xml` tag names as
`&[u8]` against string literals, which is the API of an older `quick-xml`.
We changed `xml_tag` and `has_tag` to compare `&str` for the version we
actually have. Both of these are the same lesson: the AI writes for whatever
crate version it remembers, not the one in our `Cargo.lock`.

**Rejected (v2): three suggestions that would have been risky with money.**
Claude wanted reqwest's default features (native TLS needs OpenSSL headers our
`rust:slim` image doesn't have, and the billers are plain HTTP inside compose).
It rounded fractions of a piaster; we made `to_piasters` refuse them so the
amount sent is exactly what the customer approved. And it fell back to a
`dev-secret` when `ELECTROCO_V2_SECRET` was missing; `from_env()` now returns
`None`, so a misconfigured deploy can't sign with a known key.

**Fixed (v2): error text didn't match the contract.** A refused inquiry came
back as `"ElectroCo HTTP 422: {body}"`. The contract says
`BadResponse("<code> <message>")`. We added a red/green pair for it.

**Risky, accepted for now: the trait is a lowest common denominator.**
`pay()` is supposed to return a final answer, and TopUpNet can't give one. The
AI's fix was `BillerOutcome::Pending` plus a separate `parse_callback`. It works,
but now every adapter has to think about a pending case even if its biller
never sends one.

**Gaps in the factory answer.** The factory test only checks `electroco_v1`,
`aquaco` and `topupnet`. It doesn't cover `electroco_v2`, because that arm
returns `None` without a secret, and nobody wrote the test that sets one. Also
`for_key` builds a new adapter (and a new HTTP client) on every call. That's
fine for a demo, but it would be the first thing to cache before a load test.
And a typo in a biller's `adapter_key` only shows up at payment time, as
`AppError::Internal("no adapter for ...")`.

**Not literally "zero edits".** A new biller still needs one new line in
`for_key` and one `pub mod` line. That's zero edits *outside*
`biller_integration/`, which is what NFR-4 asks for. A self-registering
registry would remove the line, but for five billers that felt like more code
than it saves.

## 5. Final code

The adapter contract and the one result shape (`src/biller_integration/mod.rs`):

```rust
#[async_trait]
pub trait BillerAdapter: Send + Sync {
    async fn inquire(&self, fields: &Value) -> Result<BillQuote, BillerError>;
    async fn pay(&self, request: &PaymentRequest) -> Result<BillerResult, BillerError>;
    async fn query_status(&self, payment_reference: &str) -> Result<BillerResult, BillerError>;
}

pub enum BillerOutcome { Success, Refused, Pending }
pub enum BillerError { Timeout, Unreachable(String), BadResponse(String) }
```

One adapter, ElectroCo v1, turning its JSON into `BillerResult`:

```rust
match (http_status, body["status"].as_str()) {
    (200, Some("PAID")) => Ok(result(BillerOutcome::Success, None, None)),
    (200 | 422, Some("REFUSED")) => Ok(result(
        BillerOutcome::Refused,
        text(body, "error_code"),
        text(body, "message"),
    )),
    _ => Err(unexpected(http_status, body)),
}
```

The factory:

```rust
pub fn for_key(adapter_key: &str) -> Option<Arc<dyn BillerAdapter>> {
    match adapter_key {
        "electroco_v1" => Some(Arc::new(electroco_v1::ElectroCoV1::from_env())),
        "electroco_v2" => electroco_v2::ElectroCoV2::from_env()
            .map(|adapter| Arc::new(adapter) as Arc<dyn BillerAdapter>),
        "aquaco" => Some(Arc::new(aquaco::AquaCo::from_env())),
        "topupnet" => Some(Arc::new(topupnet::TopUpNet::from_env())),
        "netco" => Some(Arc::new(netco::NetCo::from_env())), // on track-1/netco, being merged
        _ => None,
    }
}
```

and the only place the payment side touches it (`src/payment_processing/routes.rs`):

```rust
BillerFactory::for_key(&service.adapter_key)
    .ok_or_else(|| AppError::Internal(format!("no adapter for {}", service.adapter_key)))
```

**The two late billers, as proof the pattern works:**

- **ElectroCo v2** is one adapter (`electroco_v2.rs`: field mapping, piasters,
  HMAC signing, 10 s timeout) and one factory line. Switching ElectroCo from v1
  to v2 is changing its `adapter_key` in the database.
- **NetCo** is one adapter (`netco.rs`: `GET /accounts/{n}` for inquiry, a
  one-line CSV batch `reference,account_number,amount` for pay,
  `GET /batches/{ref}` for status) and one factory line, `"netco"`. It's on
  branch `track-1/netco` and being merged; its mock lives in
  `mock_billers/netco/`.

The payment engine's tests never see any of this. They use `FakeBiller` from
`src/testing/`, which implements the same trait.

## 6. Where it lives

| Piece | File |
|---|---|
| Trait / interface | `src/biller_integration/mod.rs` (`BillerAdapter`, `BillerResult`, `BillerOutcome`, `BillerError`) |
| Adapters | `electroco_v1.rs`, `electroco_v2.rs`, `aquaco.rs`, `topupnet.rs`, `netco.rs` (being merged) in `src/biller_integration/` |
| Factory | `BillerFactory::for_key` in `src/biller_integration/mod.rs` |
| Caller | `service_and_adapter` in `src/payment_processing/routes.rs` |
| Test double | `FakeBiller` in `src/testing/` |
| Tests | unit tests at the bottom of each adapter file and of `mod.rs`; `tests/hard_case_2_biller_timeout.rs`, `tests/hard_case_3_biller_refusal.rs`, `tests/hard_case_6_duplicate_callback.rs` |
| Mock billers | `mock_billers/` (one crate per biller) |
