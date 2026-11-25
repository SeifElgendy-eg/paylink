# PayLink User Stories & Acceptance Criteria (FR-1 to FR-28)

## Accounts & Wallet

### FR-1: Customer Registration (Must)
**As a** new customer,  
**I want to** register for a PayLink account,  
**So that** I can access a digital wallet and pay utility bills.

**Acceptance Criteria:**
* **Given** I am an unregistered user with valid registration details (name, phone number/email, credentials),  
  **When** I submit the registration request,  
  **Then** a customer account and an EGP wallet (with `0.00` available and `0.00` held balance) are created, and my verification level is set to `Basic`.
* **Given** I submit registration details using an already registered phone number or email,  
  **When** I submit the registration request,  
  **Then** the system rejects the registration with a clear duplicate-account error.

---

### FR-2: Account Verification Upgrade (Should)
**As a** basic-level customer,  
**I want to** upgrade my account to a verified level,  
**So that** I can increase my daily payment limit from 5,000 EGP to 30,000 EGP.

**Acceptance Criteria:**
* **Given** I have an active account at the `Basic` verification level,  
  **When** my verification is approved/upgraded to `Verified`,  
  **Then** my account verification level updates to `Verified` and my applicable daily payment limit becomes `30,000.00 EGP`.
* **Given** my account is already at the `Verified` level,  
  **When** an upgrade request is submitted again,  
  **Then** the system handles it idempotently without duplicating audit or state errors.

---

### FR-3: View Wallet Balance & Transaction History (Must)
**As a** customer,  
**I want to** view my wallet's available balance, held balance, and transaction history,  
**So that** I can track my funds and review past bill payments and top-ups.

**Acceptance Criteria:**
* **Given** I am an authenticated customer with a wallet,  
  **When** I request my wallet summary,  
  **Then** the system returns my exact `available_balance` and `held_balance` in EGP computed from my ledger entries.
* **Given** I have performed top-ups, holds, completed payments, or refunds,  
  **When** I request my transaction history,  
  **Then** the system returns a chronological list of transactions showing timestamps, types, amounts, statuses, and references.

---

### FR-4: Wallet Top-Up (Must)
**As a** customer,  
**I want to** top up my wallet using a simulated card or agent cash deposit,  
**So that** I have sufficient available funds to pay bills.

**Acceptance Criteria:**
* **Given** I am an authenticated customer with an active wallet,  
  **When** I submit a valid top-up request (e.g., `500.00 EGP` via simulated card or agent cash),  
  **Then** a credit ledger entry is recorded, my `available_balance` increases by `500.00 EGP`, and an audit log entry is created.
* **Given** I submit a top-up request with a zero or negative amount,  
  **When** the system processes the request,  
  **Then** the top-up is rejected and no ledger entry is created.

---

### FR-5: Immutable Ledger & Derived Balances (Must)
**As a** system auditor and finance operator,  
**I want** every balance change to be recorded as an immutable ledger entry from which balances are computed,  
**So that** money movements are completely traceable and balances are never overwritten directly.

**Acceptance Criteria:**
* **Given** any financial operation occurs (top-up, hold placement, hold capture/settlement, hold release/refund, fee, or agent commission),  
  **When** the operation is persisted,  
  **Then** an immutable ledger entry with exact decimal precision is appended to the ledger.
* **Given** a wallet has multiple ledger entries,  
  **When** the wallet's available or held balance is queried or validated,  
  **Then** the returned balances equal the exact sum of the corresponding ledger entries without direct balance overwrites.

---

## Biller Catalog

### FR-6: Admin Biller & Service Management (Must)
**As an** admin,  
**I want to** add, edit, and disable billers and their services,  
**So that** PayLink's supported utilities and validation rules stay up to date.

**Acceptance Criteria:**
* **Given** I am an authenticated admin,  
  **When** I add a new biller or service with required input definitions (e.g., `meter_number`) and min/max payment limits,  
  **Then** the biller/service is saved, active, and recorded in the audit log.
* **Given** an existing active biller or service,  
  **When** I edit its parameters or disable it,  
  **Then** updates take effect immediately, disabled billers/services cannot accept new payments, and the change is logged in the audit log.

---

### FR-7: Browse Billers & Required Input Fields (Must)
**As a** customer,  
**I want to** view the list of active billers and the input fields each requires,  
**So that** I know what account or meter information to enter for my bill.

**Acceptance Criteria:**
* **Given** there are active and disabled billers in the catalog,  
  **When** I request the list of available billers,  
  **Then** the system returns all active billers, their services, their allowed min/max amounts, and the exact required input fields (e.g., `meter_number` for ElectroCo, `phone_number` for TopUpNet).
* **Given** a biller has been disabled by an admin,  
  **When** I request the customer biller catalog,  
  **Then** the disabled biller is excluded (or clearly marked unavailable for payment).

---

## Payment Processing & Biller Integration

### FR-8: Bill Inquiry & Fee Preview (Must)
**As a** customer,  
**I want to** run a bill inquiry and see the bill amount, service fee, and total before paying,  
**So that** I can confirm the exact cost before authorizing the payment.

**Acceptance Criteria:**
* **Given** I select an active live biller (e.g., ElectroCo or AquaCo) and provide valid required inputs (e.g., a valid `meter_number`),  
  **When** I request a bill inquiry,  
  **Then** PayLink queries the biller and displays the `bill_amount` (e.g., `350.00 EGP`), the calculated `service_fee` (e.g., `2.50 EGP`), and the `total_amount` (`352.50 EGP`).
* **Given** I enter an invalid or non-existent customer identifier/meter number,  
  **When** I request a bill inquiry,  
  **Then** the system returns a clear error message from the biller without holding any funds.

---

### FR-9: Pay a Bill from Wallet (Must)
**As a** customer,  
**I want to** pay a utility bill using my wallet balance,  
**So that** my bill is settled quickly without visiting a physical office.

**Acceptance Criteria:**
* **Given** I am an authenticated customer with sufficient `available_balance` (e.g., $\ge 352.50\text{ EGP}$) and pass all fraud/limit checks,  
  **When** I submit a bill payment request for a valid biller and amount,  
  **Then** PayLink places a hold for the total amount, calls the biller, captures the hold upon confirmation, credits PayLink's fee income, and marks the payment `Completed`.
* **Given** my `available_balance` is less than the total payment amount (bill + fee),  
  **When** I submit the payment request,  
  **Then** the payment transitions to `Rejected` with an insufficient-funds reason, and my balance remains unchanged.

---

### FR-10: Payment Request Idempotency (Must)
**As a** mobile app client or agent terminal,  
**I want** repeated payment requests with the same idempotency key to return the original result,  
**So that** network retries never charge a customer twice.

**Acceptance Criteria:**
* **Given** a payment request with `Idempotency-Key: K1` has already been processed (or is currently in progress),  
  **When** an identical request with `Idempotency-Key: K1` is sent again,  
  **Then** PayLink does not create a second payment, hold, or biller call, and returns the original payment response/status.
* **Given** two concurrent requests arrive simultaneously with the same `Idempotency-Key: K1`,  
  **When** both hit the payment endpoint,  
  **Then** only one payment execution occurs and the duplicate request receives the exact same result.

---

### FR-11: Strict Payment State Machine Lifecycle (Must)
**As a** system architect,  
**I want** every payment to exist in exactly one state and follow only the permitted state transitions,  
**So that** payments cannot enter inconsistent or invalid states.

**Acceptance Criteria:**
* **Given** a payment is created in `Initiated`,  
  **When** events occur during processing,  
  **Then** only the valid transitions are permitted:
  * `Initiated` $\rightarrow$ `FundsHeld` (fraud checks pass & sufficient funds) or `Rejected` (fraud check fails or insufficient funds)
  * `FundsHeld` $\rightarrow$ `SentToBiller` (request dispatched to biller)
  * `SentToBiller` $\rightarrow$ `Completed` (biller confirms), `Failed` (biller refuses), or `Unknown` (timeout)
  * `Unknown` $\rightarrow$ `Completed` (late confirmation) or `Failed` (late refusal / missing in reconciliation)
  * `Failed` $\rightarrow$ `Refunded` (hold released to wallet)
* **Given** a payment is in a final state (`Completed`, `Rejected`, or `Refunded`) or in `Unknown`,  
  **When** an invalid transition is attempted (e.g., `Unknown` $\rightarrow$ `Refunded` directly, or `Completed` $\rightarrow$ `Failed`),  
  **Then** the state machine rejects the transition and raises a domain error.

---

### FR-12: Pre-Payment Fund Hold & Failure Release (Must)
**As a** customer,  
**I want** my funds to be reserved (held) before the biller is contacted and automatically released if the payment fails,  
**So that** I cannot overspend concurrently and never lose money on failed transactions.

**Acceptance Criteria:**
* **Given** a payment passes fraud checks and I have enough `available_balance`,  
  **When** the payment transitions to `FundsHeld`,  
  **Then** the exact total amount moves from `available_balance` to `held_balance` via ledger entries **before** any external request is sent to the biller.
* **Given** a payment in `SentToBiller` or `Unknown` transitions to `Failed` because the biller refused the transaction,  
  **When** the failure is processed,  
  **Then** the held funds are released back to `available_balance` via ledger entries and the payment transitions to `Refunded`.

---

### FR-13: Biller Timeout Handling & Unknown Re-Query Retries (Must)
**As a** customer and operations engineer,  
**I want** a payment that exceeds the 10-second biller timeout to enter `Unknown` and be re-queried according to the retry schedule without auto-refunding,  
**So that** ambiguous network timeouts are resolved safely without double-paying or losing money.

**Acceptance Criteria:**
* **Given** a live biller (e.g., ElectroCo) does not respond within `10 seconds`,  
  **When** the timeout threshold is reached,  
  **Then** the payment transitions to `Unknown`, the funds remain in `held_balance` (never auto-refunded), and the customer is notified that the payment is still processing.
* **Given** a payment is in the `Unknown` state,  
  **When** the retry scheduler runs,  
  **Then** PayLink re-queries the biller up to 3 times at `1 minute`, `5 minutes`, and `15 minutes`:
  * If confirmed, it transitions to `Completed` and captures the held funds.
  * If explicitly refused, it transitions to `Failed` and releases the hold (`Refunded`).
  * If still unresolved after 3 retries, it remains `Unknown` until nightly reconciliation.

---

### FR-14: Asynchronous Biller Callbacks & Duplicate Protection (Must)
**As a** payment system,  
**I want to** accept asynchronous callbacks from TopUpNet and safely ignore duplicate deliveries,  
**So that** asynchronous mobile top-ups settle accurately even when callbacks are retried.

**Acceptance Criteria:**
* **Given** TopUpNet initially accepted a top-up request (leaving it in `SentToBiller` or `Unknown`),  
  **When** TopUpNet sends a valid callback with status `"success"` for that payment reference,  
  **Then** PayLink transitions the payment to `Completed`, captures the held funds, credits fees/commissions, and triggers customer notifications.
* **Given** TopUpNet sends a valid callback with status `"failed"`,  
  **When** PayLink processes the callback,  
  **Then** the payment transitions to `Failed` and releases the held funds (`Refunded`).
* **Given** a payment has already transitioned out of `SentToBiller`/`Unknown` due to an earlier callback,  
  **When** TopUpNet sends a duplicate callback for the same reference,  
  **Then** PayLink acknowledges the HTTP request, logs the duplicate event, and performs no second charge, refund, or state change.

---

### FR-15: Multi-Biller Protocol Support (Must)
**As a** customer,  
**I want** PayLink to integrate seamlessly with multiple utility billers using their native communication protocols,  
**So that** I can inquire and pay electricity, water, and mobile bills through one consistent experience.

**Acceptance Criteria:**
- **Given** `ElectroCo` is an active biller configured with a REST/JSON adapter and I have an available `Wallet` balance of `500.00 EGP`,  
  **When** I run a meter inquiry returning `350.00 EGP` due and confirm payment with a `2.50 EGP` fee (`352.50 EGP` total), and `ElectroCo` confirms within `1 second`,  
  **Then** the `Payment` transitions `Initiated` $\rightarrow$ `FundsHeld` $\rightarrow$ `SentToBiller` $\rightarrow$ `Completed` and final `LedgerEntry` records are persisted using exact decimal arithmetic.
- **Given** `AquaCo` is an active biller configured with a SOAP-style XML over HTTP adapter and my water bill due is `120.00 EGP`,  
  **When** I submit a `Payment` for `150.00 EGP` (exceeding the bill amount) and `AquaCo` returns a SOAP XML error response after `3 seconds`,  
  **Then** the `Payment` transitions `FundsHeld` $\rightarrow$ `SentToBiller` $\rightarrow$ `Failed`, the held funds are released back to my available `Wallet` balance via a `LedgerEntry`, and the `Payment` transitions `Failed` $\rightarrow$ `Refunded`.
- **Given** `TopUpNet` is an active biller configured with an asynchronous REST/JSON adapter and has replied `"accepted"` for a `Payment` in `SentToBiller`,  
  **When** `TopUpNet` invokes PayLink's callback URL with `"success"` and later sends a duplicate `"success"` callback for the same reference,  
  **Then** the first callback transitions `SentToBiller` $\rightarrow$ `Completed` once, while the duplicate callback is ignored and logged without creating extra charges (note: `NetCo` daily batch CSV integration is supported as optional).

---

## Fees & Commissions

### FR-16: Configurable Fee Calculation & Promotions (Must)
**As a** customer,  
**I want** PayLink to calculate service fees accurately from configurable rules and active promotions before I pay,  
**So that** I see transparent, exact totals without rounding errors.

**Acceptance Criteria:**
- **Given** active `FeeRule` configurations specify `2.50 EGP` fixed for electricity/water and `1.5%` (minimum `1.00 EGP`) for mobile top-up with no active `Promotion`,  
  **When** fee calculations are requested for a `350.00 EGP` `ElectroCo` bill, a `50.00 EGP` `TopUpNet` top-up (`1.5% = 0.75 EGP`), and a `100.00 EGP` `TopUpNet` top-up (`1.5% = 1.50 EGP`),  
  **Then** PayLink returns exact decimal fees of `2.50 EGP`, `1.00 EGP` (minimum threshold enforced), and `1.50 EGP` respectively.
- **Given** an active tiered internet `FeeRule` specifies `2.00 EGP` up to and including `200.00 EGP` and `4.00 EGP` strictly above `200.00 EGP`,  
  **When** fee calculations are requested for internet bills of `200.00 EGP` and `200.01 EGP`,  
  **Then** the `200.00 EGP` payment receives a `2.00 EGP` fee (`202.00 EGP` total) and the `200.01 EGP` payment receives a `4.00 EGP` fee (`204.01 EGP` total).
- **Given** a configured `Promotion` sets the service fee to `0.00 EGP` exclusively for `ElectroCo` between `2026-12-01T00:00:00Z` and `2026-12-07T23:59:59Z`,  
  **When** I initiate an `ElectroCo` payment during the window (`2026-12-03T12:00:00Z`) and another after expiration (`2026-12-08T00:00:01Z`),  
  **Then** the first payment has a `0.00 EGP` service fee and the post-expiration payment is charged the standard `2.50 EGP` fee.

---

### FR-17: Agent-Assisted Payment & Commission (Should)
**As an** agent,  
**I want to** process bill payments on behalf of customers at my terminal and earn a 40% commission on completed service fees,  
**So that** I am compensated accurately for providing cash-in bill payment services.

**Acceptance Criteria:**
- **Given** I initiate a `350.00 EGP` `ElectroCo` `Payment` with a `2.50 EGP` service fee on behalf of a `Customer`,  
  **When** `ElectroCo` confirms payment and the `Payment` transitions `SentToBiller` $\rightarrow$ `Completed`,  
  **Then** PayLink calculates `40%` of `2.50 EGP` (`1.00 EGP` using exact decimal math), credits `1.00 EGP` to my `Agent` `Wallet` via a `LedgerEntry`, and records the movement in `AuditLog`.
- **Given** I initiate customer bill payments that end in `Rejected`, `Failed` (then `Refunded`), or `Unknown`,  
  **When** each `Payment` enters `Rejected`, `Failed`, or `Unknown`,  
  **Then** zero commission `LedgerEntry` records are created and my `Wallet` balance remains unchanged unless an `Unknown` payment later transitions to `Completed`.
- **Given** an active `Promotion` waives the service fee (`0.00 EGP`) for `ElectroCo`,  
  **When** I process an `ElectroCo` `Payment` that reaches `Completed`,  
  **Then** the computed commission is `0.00 EGP` (`40%` of `0.00 EGP`), and my `Wallet` balance increases by `0.00 EGP`.

---

## Fraud Checks

### FR-18: Single-Payment & Daily Limit Enforcement (Must)
**As a** PayLink system operator,  
**I want** every payment to be validated against configured single-payment and tier-based daily limits before funds are held,  
**So that** fraud exposure and regulatory risk are controlled.

**Acceptance Criteria:**
- **Given** a `Verified` `Customer` has `15,000.00 EGP` available in their `Wallet` and `0.00 EGP` spent today,  
  **When** the `FraudRule` chain evaluates a `10,000.00 EGP` `Payment` against the single-payment minimum (`5.00 EGP`), maximum (`10,000.00 EGP`), and `Verified` daily limit (`30,000.00 EGP`),  
  **Then** the limit checks pass and the `Payment` transitions `Initiated` $\rightarrow$ `FundsHeld`.
- **Given** active `FraudRule` limits enforce a `5.00 EGP` minimum and `10,000.00 EGP` maximum per single payment,  
  **When** a `Customer` submits a `4.99 EGP` payment or a `10,000.01 EGP` payment,  
  **Then** each `Payment` transitions `Initiated` $\rightarrow$ `Rejected` with a clear limit-violation reason, no funds are held, and no `LedgerEntry` modifies the `Wallet`.
- **Given** a `Basic` `Customer` (`5,000.00 EGP` daily limit) has already spent `4,800.00 EGP` today, and a `Verified` `Customer` (`30,000.00 EGP` daily limit) has already spent `25,000.00 EGP` today,  
  **When** the `Basic` `Customer` attempts a `200.01 EGP` payment or the `Verified` `Customer` attempts a `5,000.01 EGP` payment,  
  **Then** each `Payment` transitions `Initiated` $\rightarrow$ `Rejected` with a clear daily-limit-exceeded reason and no funds are held.

---

### FR-19: Velocity Fraud Rule & Temporary Block (Should)
**As a** PayLink system operator,  
**I want** accounts that exceed 5 payment attempts within 60 seconds to be automatically blocked for 10 minutes,  
**So that** automated abuse and rapid wallet draining are prevented.

**Acceptance Criteria:**
- **Given** an active `Customer` with sufficient `Wallet` balance and within daily limits has initiated `4` payments in the last `45 seconds`,  
  **When** the `Customer` initiates a `5th` valid `Payment` within the same `60-second` rolling window,  
  **Then** the velocity `FraudRule` passes, the account remains unblocked, and the `Payment` transitions `Initiated` $\rightarrow$ `FundsHeld`.
- **Given** a `Customer` has already submitted `5` payments within the past `60 seconds`,  
  **When** the `Customer` submits a `6th` `Payment` before the `60-second` window expires,  
  **Then** the `Payment` transitions `Initiated` $\rightarrow$ `Rejected` with a velocity-limit reason, no funds are held, the account is blocked for `10 minutes`, and an `AuditLog` entry is recorded.
- **Given** a `Customer` account is under an active `10-minute` velocity block triggered at `12:00:00Z`,  
  **When** the `Customer` attempts a `Payment` at `12:05:00Z` and another at `12:10:01Z`,  
  **Then** the `12:05:00Z` attempt transitions `Initiated` $\rightarrow$ `Rejected` with an account-blocked reason, whereas the `12:10:01Z` attempt passes the velocity `FraudRule` and proceeds normally.

---

## Support & Administration

### FR-20: Payment Search & Full History for Support (Must)
**As a** support employee,  
**I want to** search any payment by its unique payment reference and inspect its complete lifecycle history, ledger entries, biller responses, and audit records,  
**So that** I can diagnose and resolve customer disputes accurately.

**Acceptance Criteria:**
- **Given** a `Completed` `Payment` exists with unique reference `PAY-20261125-001`,  
  **When** I search for `PAY-20261125-001`,  
  **Then** the system returns its current state (`Completed`), chronological state transitions (`Initiated` $\rightarrow$ `FundsHeld` $\rightarrow$ `SentToBiller` $\rightarrow$ `Completed`) with timestamps and triggering events, all linked `LedgerEntry` records, the `Biller` confirmation payload/code, and related `AuditLog` entries.
- **Given** a `Payment` with reference `PAY-20261125-002` was refused by `AquaCo` and refunded,  
  **When** I search for `PAY-20261125-002`,  
  **Then** the response includes the `AquaCo` error code, every state transition through `Failed` $\rightarrow$ `Refunded`, both the hold and release `LedgerEntry` records, and corresponding `AuditLog` entries.
- **Given** no `Payment` exists with reference `PAY-INVALID-999`,  
  **When** I search for `PAY-INVALID-999`,  
  **Then** the system returns a clear `"Payment not found"` (`404`) response without exposing any other `Customer` or `Payment` records.

---

### FR-21: Support Manual Account Block & Unblock (Should)
**As a** support employee,  
**I want to** manually block and unblock customer accounts with a documented reason,  
**So that** I can halt suspicious activity immediately and restore access once resolved.

**Acceptance Criteria:**
- **Given** a `Customer` account is active and I submit a block request with reason `"Suspected compromised credentials"`,  
  **When** the block executes and the `Customer` subsequently initiates a new `Payment`,  
  **Then** the account status becomes blocked, an `AuditLog` entry records my identity, timestamp, and reason, and the new `Payment` fails the blocked-account `FraudRule` (`Initiated` $\rightarrow$ `Rejected`) without holding funds.
- **Given** a `Customer` account is manually blocked,  
  **When** I unblock the account with reason `"Identity verified by support"` and the `Customer` initiates a valid `Payment`,  
  **Then** the account status returns to active, an `AuditLog` entry records who unblocked it, when, and why, and the new `Payment` passes the blocked-account `FraudRule`.
- **Given** a `Customer` account is active,  
  **When** I submit a block request with an empty or whitespace-only reason,  
  **Then** the request is rejected with a validation error and the account remains active.

---

## Notifications

### FR-22: Completion & Failure Customer Notifications (Must)
**As a** customer,  
**I want to** receive both an SMS and a push notification whenever my payment completes or fails,  
**So that** I have immediate confirmation of my receipt or refund status.

**Acceptance Criteria:**
- **Given** I have a `Payment` of `350.00 EGP` with a `2.50 EGP` fee (`352.50 EGP` total) in `SentToBiller`,  
  **When** the `Payment` transitions to `Completed`,  
  **Then** PayLink dispatches both an SMS `Notification` and a push `Notification` containing the payment reference, bill amount (`350.00 EGP`), service fee (`2.50 EGP`), and total charged (`352.50 EGP`).
- **Given** a `Payment` in `SentToBiller` is refused by `AquaCo` with error `"Amount exceeds bill balance"`,  
  **When** the `Payment` transitions `SentToBiller` $\rightarrow$ `Failed` and `Failed` $\rightarrow$ `Refunded`,  
  **Then** PayLink dispatches both an SMS `Notification` and a push `Notification` stating the failure reason and confirming that the held funds were released back to my `Wallet`.
- **Given** the external SMS provider is unreachable (`503 Service Unavailable`) when `ElectroCo` confirms a `Payment`,  
  **When** the `Payment` transitions `SentToBiller` $\rightarrow$ `Completed`,  
  **Then** the `Payment` commits and remains `Completed` with finalized `LedgerEntry` records without delay or rollback, while the failed SMS `Notification` is queued asynchronously for retry.

---

### FR-23: Notification Retry & Undelivered Handling (Should)
**As a** PayLink system operator,  
**I want** failed SMS, email, and push notifications to be retried up to 3 times and marked undelivered if all retries fail,  
**So that** transient provider outages do not cause silent message loss or impact payment processing.

**Acceptance Criteria:**
- **Given** an initial SMS `Notification` delivery attempt fails due to a provider timeout,  
  **When** the retry mechanism re-attempts delivery and succeeds on retry attempt `2`,  
  **Then** the `Notification` is marked delivered with retry count `2` recorded, and no further retries are scheduled.
- **Given** an SMS, email, or push `Notification` fails its initial delivery attempt and the provider remains unavailable,  
  **When** all `3` configured retry attempts fail consecutively,  
  **Then** the `Notification` is marked `undelivered`, the terminal failure is logged, and no `4th` retry attempt is executed.
- **Given** a `Notification` linked to a `Completed` `Payment` exhausts all `3` retries and is marked `undelivered`,  
  **When** the final failure is recorded,  
  **Then** the parent `Payment` remains `Completed` and no reversal `LedgerEntry` is created.

---

## Runtime Configuration & Auditability

### FR-24: Runtime Configuration of Fees & Limits (Should)
**As an** admin,  
**I want to** edit fee rules, promotions, and payment limits dynamically at runtime without redeploying the application,  
**So that** PayLink can respond immediately to business or regulatory changes.

**Acceptance Criteria:**
- **Given** PayLink is running with an electricity `FeeRule` of `2.50 EGP` and a `Basic` daily `FraudRule` limit of `5,000.00 EGP`,  
  **When** I update the electricity fee to `3.00 EGP` and the `Basic` daily limit to `6,000.00 EGP` via the configuration endpoint with a valid reason,  
  **Then** the new values take effect immediately for all subsequent `Payment` inquiries and executions without restarting or redeploying, and an `AuditLog` entry records my identity, timestamp, old/new values, and reason.
- **Given** a `Payment` reached `Completed` under the previous `2.50 EGP` `FeeRule`,  
  **When** I update the electricity `FeeRule` to `3.00 EGP`,  
  **Then** the historical `Completed` `Payment` and its `LedgerEntry` records remain unchanged at `2.50 EGP`.
- **Given** I submit a configuration update with a negative fee (`-1.00 EGP`), a single-payment minimum greater than the maximum (`12,000.00 EGP > 10,000.00 EGP`), or a `Promotion` whose end date precedes its start date,  
  **When** PayLink validates the update payload,  
  **Then** the request is rejected with a validation error and existing active configurations remain unchanged.

---

### FR-25: Comprehensive Audit Logging (Must)
**As a** regulator / compliance auditor,  
**I want** 100% of money movements and administrative or support actions to be recorded in an immutable audit log with who, when, and why,  
**So that** every financial and operational event is fully traceable.

**Acceptance Criteria:**
- **Given** any financial operation executes (wallet top-up, payment hold, final charge, service fee income, agent commission credit, or refund release),  
  **When** the corresponding `LedgerEntry` is persisted,  
  **Then** an `AuditLog` entry is automatically written capturing **who** (actor or system identity), **when** (exact timestamp), and **why** (operation type, reason, payment/ledger reference, and exact decimal amount).
- **Given** an `Admin` modifies a `Biller`, `FeeRule`, `Promotion`, or `FraudRule`, or a `Support Employee` blocks/unblocks an account or approves/rejects a refund,  
  **When** the action succeeds,  
  **Then** an `AuditLog` entry is created recording the actor's identity, timestamp, target entity reference, and stated reason.
- **Given** an `AuditLog` record has been persisted,  
  **When** any service, admin endpoint, or user attempts to update or delete the existing `AuditLog` entry,  
  **Then** the modification or deletion is rejected, preserving an append-only audit trail.

---

## Reconciliation & Reporting

### FR-26: Daily Settlement Reconciliation Report (Should)
**As a** support employee,  
**I want** PayLink to run a nightly reconciliation comparing internal payments against each biller's daily settlement file and report every discrepancy,  
**So that** stuck `Unknown` payments are resolved safely and financial mismatches are investigated promptly.

**Acceptance Criteria:**
- **Given** two `ElectroCo` `Payment` records are in state `Unknown` after exhausting live status retries (`1`, `5`, and `15 minutes`),  
  **When** nightly reconciliation ingests `ElectroCo`'s settlement file (`SettlementRecord` entries) where `Payment A` appears as paid with a matching exact decimal amount and `Payment B` is absent,  
  **Then** `Payment A` transitions `Unknown` $\rightarrow$ `Completed` (capturing the hold via `LedgerEntry`), whereas `Payment B` transitions `Unknown` $\rightarrow$ `Failed` and then `Failed` $\rightarrow$ `Refunded` upon hold release (never `Unknown` $\rightarrow$ `Refunded` directly).
- **Given** PayLink recorded a `Payment` as `Failed` (or `Refunded`), but the biller's daily settlement file contains a `SettlementRecord` confirming the biller received that payment,  
  **When** nightly reconciliation runs,  
  **Then** the mismatch is flagged as a critical discrepancy in the reconciliation report for support review, logged in `AuditLog`, and PayLink does not automatically debit the `Customer`'s `Wallet`.
- **Given** PayLink has a `Completed` `Payment` of `350.00 EGP` whose matching `SettlementRecord` shows `300.00 EGP`, and another `Completed` `Payment` missing from the settlement file,  
  **When** nightly reconciliation runs,  
  **Then** both records are flagged in the difference report with exact decimal discrepancy amounts (`50.00 EGP` variance and missing entry) and payment references.

---

### FR-27: Customer Refund Request & Support Approval (Could)
**As a** customer,  
**I want to** submit a refund request for a completed payment so that a support employee can review and approve a wallet credit when warranted,  
**So that** post-completion disputes are resolved fairly without corrupting the payment's finalized lifecycle state.

**Acceptance Criteria:**
- **Given** I submit a refund request with a reason for a `Completed` `Payment` of `350.00 EGP`,  
  **When** a `Support Employee` reviews and approves the refund request,  
  **Then** the system executes a separate post-completion reversal/refund workflow (keeping the `Payment` in its final state `Completed`), credits the approved exact decimal amount to my `Wallet` via a compensating `LedgerEntry`, writes an `AuditLog` entry with who, when, and why, and sends me a `Notification`.
- **Given** I have a pending refund request for a `Completed` `Payment`,  
  **When** a `Support Employee` rejects the request with reason `"Utility service already consumed"`,  
  **Then** no `LedgerEntry` is created, my `Wallet` balance remains unchanged, the rejection is recorded in `AuditLog`, and I receive a `Notification` with the rejection reason.
- **Given** a `Payment` is in `FundsHeld`, `Unknown`, `Rejected`, or `Refunded`, or a `Completed` `Payment` already has an approved post-completion refund,  
  **When** I attempt to submit a refund request for that `Payment`,  
  **Then** the system rejects the request with a clear eligibility error, preventing duplicate refunds and premature `Unknown` refunds.

---

### FR-28: Admin Daily Totals & Failure Summary Report (Could)
**As an** admin,  
**I want to** view daily aggregate totals of payments, service fees earned, agent commissions paid, and payment failures per biller,  
**So that** I can monitor revenue performance and biller reliability.

**Acceptance Criteria:**
- **Given** on `2026-11-25`, PayLink processed `2` `Completed` `ElectroCo` payments totaling `700.00 EGP` (`5.00 EGP` fees, `1.00 EGP` `Agent` commission), `1` `Failed` `ElectroCo` payment, and `3` `Failed` `AquaCo` payments,  
  **When** I request the daily totals report for `2026-11-25`,  
  **Then** the report returns exact decimal totals of `2` completed payments, `700.00 EGP` payment volume, `5.00 EGP` service fees earned, `1.00 EGP` agent commissions paid, and failure counts per `Biller` (`ElectroCo: 1`, `AquaCo: 3`).
- **Given** zero `Payment` records exist for `2026-11-20`,  
  **When** I request the daily totals report for `2026-11-20`,  
  **Then** the system returns a valid report showing `0` payment count, `0.00 EGP` payment volume, `0.00 EGP` fees earned, `0.00 EGP` commissions paid, and `0` failures per active `Biller` without errors.
- **Given** a selected date contains `Rejected`, `Failed`, `Refunded`, and `Unknown` payments alongside `Completed` payments,  
  **When** I generate the daily totals report for that date,  
  **Then** only `Completed` payments contribute to payment volume, service fees earned, and agent commissions paid, while `Failed` (including `Failed` $\rightarrow$ `Refunded`) payments are counted exclusively under per-biller failure totals.