# PayLink Project Requirements

## 1. Functional Requirements

| ID | Requirement | Priority |
| :--- | :--- | :--- |
| **FR-1** | A customer can register and has a basic verification level | Must |
| **FR-2** | A customer can be upgraded to verified, which raises limits | Should |
| **FR-3** | A customer can view wallet balance (available and held) and transaction history | Must |
| **FR-4** | A customer can top up the wallet (simulated card or agent cash) | Must |
| **FR-5** | Every balance change creates a ledger entry; balances are computed from the ledger | Must |
| **FR-6** | An admin can add, edit and disable billers and services | Must |
| **FR-7** | A customer can see the list of billers and the input fields each requires | Must |
| **FR-8** | A customer can run a bill inquiry and see the amount, fee and total before paying | Must |
| **FR-9** | A customer can pay a bill from the wallet | Must |
| **FR-10** | A repeated request with the same idempotency key returns the original result | Must |
| **FR-11** | A payment follows the life cycle in section 2.5 and no other transitions | Must |
| **FR-12** | Funds are held before the biller is called and released if the payment fails | Must |
| **FR-13** | A payment that times out becomes Unknown and is re-queried by the retry rules | Must |
| **FR-14** | The system accepts asynchronous callbacks from TopUpNet and ignores duplicates | Must |
| **FR-15** | The system supports at least 3 billers with different formats (ElectroCo, AquaCo, TopUpNet); NetCo batch is optional | Must |
| **FR-16** | Fees follow the rules in section 2.6, including the promotion period | Must |
| **FR-17** | An agent can pay on behalf of a customer and earns commission | Should |
| **FR-18** | Payments above the single-payment limit or the daily limit are rejected with a clear reason | Must |
| **FR-19** | More than 5 payments in 60 seconds blocks the account for 10 minutes | Should |
| **FR-20** | A support employee can search a payment by reference and see its full history | Must |
| **FR-21** | A support employee can block and unblock an account | Should |
| **FR-22** | A customer receives an SMS and a push message on completion and on failure | Must |
| **FR-23** | Failed notifications are retried 3 times then marked undelivered | Should |
| **FR-24** | An admin can edit fee and limit values without redeploying | Should |
| **FR-25** | Every money movement and admin action is written to an audit log | Must |
| **FR-26** | The system produces a daily reconciliation report from a settlement file | Should |
| **FR-27** | A customer can request a refund of a completed payment; support approves it | Could |
| **FR-28** | An admin can view daily totals: payments, fees earned, commissions paid, failures per biller | Could |

---

## 2. Non-Functional Requirements

| Quality | Target |
| :--- | :--- |
| **Correctness** | Zero double charges and zero negative balances in the concurrency and duplicate tests |
| **Performance** | 100 payments per second sustained for 1 minute against the mock billers |
| **Resilience** | A biller outage does not stop payments to other billers |
| **Modifiability** | Adding a biller touches only the Biller Integration module and configuration |
| **Auditability** | 100% of money movements have an audit record with who, when and why |
| **Testability** | At least 70% line coverage on domain logic, measured in CI |

---

## 3. System Modules (Minimum 6)

* **Accounts and Wallet:** Customers, agents, verification levels, wallets, ledger entries, holds, top-ups, refunds
* **Biller Catalog:** Billers, services, required input fields (meter number, phone number), min and max amounts, active or disabled
* **Payment Processing:** Payment life cycle, idempotency, orchestration of payment steps
* **Biller Integration:** One adapter per biller that hides its protocol; timeout, retry and callback handling
* **Fees and Commissions:** Fee calculation (fixed, percentage, tiered, promotion) and agent commission
* **Notifications:** SMS, email and push messages with retry; message templates
* **Fraud Checks (extra):** Daily limit, velocity and blocked-account checks as a chain of rules
* **Reconciliation (extra):** Nightly comparison with settlement files and a difference report

---

## 4. Technical Requirements

* **Language & Framework:** Choice of Java Spring Boot, .NET, Node NestJS, or Python FastAPI (declared in Phase 1 and fixed afterwards).
* **Database:** Relational database with at least 10 tables; schema migrations stored in the repository.
* **API:** At least 20 REST endpoints documented with OpenAPI, plus one asynchronous flow (in-app queue/events first, then through a broker in Phase 2).
* **Design Patterns:** At least 5 different patterns applied for a real reason (e.g., Adapter, Factory, Strategy, State, Chain of Responsibility, Observer, Command).
* **Architecture:** Layered or hexagonal modular monolith in Phase 1/2, evolving at least *Notifications* and *Reconciliation* to an event-driven or service-based style with an Architecture Decision Record (ADR).
* **Docker:** A `Dockerfile` for each runnable component and one `docker-compose` file starting the app, database, and mock billers.
* **CI/CD:** GitHub Actions workflow that builds, lints, tests, reports coverage, builds images, and deploys locally.
* **Tests:** Unit tests, API/database integration tests, and at least one automated test for each of the 8 hard cases (Section 2.7).
* **UI:** A simple web page or CLI client is sufficient (grading focuses on the backend).

---

## 5. Business Rules (Configurable)

* **Daily Payment Limit:** 5,000 EGP (basic accounts) / 30,000 EGP (verified accounts)
* **Single Payment Limits:** Min 5 EGP / Max 10,000 EGP
* **Electricity & Water Fee:** Fixed 2.50 EGP
* **Mobile Top-Up Fee:** 1.5% of the amount, minimum 1 EGP
* **Internet Fee:** Tiered — 2 EGP up to 200 EGP, 4 EGP above
* **Promotion:** 0 fee for one chosen biller during configurable start and end dates
* **Agent Commission:** 40% of the service fee, credited to the agent's wallet upon completion
* **Velocity Rule:** More than 5 payments in 60 seconds from one account blocks the account for 10 minutes
* **Biller Timeout:** 10 seconds for live billers (transitions to `Unknown` after timeout)
* **Retries:** `Unknown` payments are re-queried up to 3 times (after 1, 5, and 15 minutes) before waiting for reconciliation
* **Notification Retry:** Failed SMS/email is retried 3 times, then marked undelivered
* **Rounding:** All monetary calculations must use exact decimal types, never floating-point

---

## 6. Hard Cases (Automated Test Scenarios)

1. **Duplicate Payment Request:** Mobile app sends the same payment twice due to slow network $\rightarrow$ One payment, one charge; second request returns the first result.
2. **Biller Timeout:** ElectroCo takes 12 seconds to answer $\rightarrow$ Payment becomes `Unknown`, customer is notified it is processing, money stays held.
3. **Biller Rejection:** AquaCo refuses with an error code $\rightarrow$ Payment becomes `Failed`, hold is released, customer gets SMS with a clear reason.
4. **Concurrent Payments:** Two payments from the same wallet arrive simultaneously when balance covers only one $\rightarrow$ One succeeds, the other is `Rejected`; balance never goes negative.
5. **Notification Outage:** SMS provider is down when payment completes $\rightarrow$ Payment still completes; SMS is retried and finally marked undelivered.
6. **Duplicate Async Callback:** TopUpNet calls callback twice with `"success"` $\rightarrow$ Payment completes once; second callback is ignored and logged.
7. **Reconciliation Mismatch:** Nightly settlement file lists a payment PayLink marked as `Failed` $\rightarrow$ Difference is flagged in the reconciliation report for support review.
8. **Extensibility:** A new biller must be added $\rightarrow$ Only a new integration and configuration are added; existing modules remain unchanged.[cite: 3, 4, 5, 6, 7, 8, 9, 10, 11]
