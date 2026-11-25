# PayLink User Stories & Acceptance Criteria (FR-1 to FR-14)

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
