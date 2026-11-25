# PayLink — Phase 1 Report

## Team & Roles

| Member | Role |
|--------|------|
| Mohamed Talaat Sayed | Requirements & Product Lead |
| Tameer Saeed | Requirements & Behavioral Design Co-Lead |
| [Marwan Mohammed Hassan] | Architecture Lead |
| [Name] | Quality & DevOps Lead |

## Project Summary
This project seeks to implement a back-end solution for Pay-Link, a payment system for utility bills and independent vendors (Called agents in the project description).
The back-end system should be able to:
- Login the user to access services.
- Allow user to perform payments to billers and vendors.
- Record transactions in a ledger for each user and compare ledgers against data received from billers.
- Contact with multiple different APIs and be ready to accommodate new APIs in development.

## Stakeholders

* **Customers:** End users in Egypt who hold EGP wallets (basic or verified tier), top up funds via simulated card or agent cash, run bill inquiries, pay utility bills (electricity, water, mobile top-up, internet) through the mobile app or at agent terminals, receive SMS/email/push notifications, and request refunds for completed payments.
* **Agents:** Operators of small shops equipped with a PayLink terminal who accept cash wallet top-ups, initiate bill payments on behalf of customers, and earn a 40% commission on the service fee when payments complete.
* **Billers (Utility Companies):** External service providers—specifically **ElectroCo** (electricity), **AquaCo** (water), **TopUpNet** (mobile top-up), and optionally **NetCo** (internet)—that issue bills, process payment requests across distinct protocols (REST/JSON, SOAP/XML, async callbacks, batch CSV), and provide daily settlement files for reconciliation.
* **PayLink Management & Business Operations:** Company leadership responsible for PayLink's financial accuracy, service-fee revenue model, agent commission structure, promotional campaigns, customer trust, and regulatory compliance.
* **System Administrators:** Internal staff responsible for adding, editing, and disabling billers and services in the catalog, dynamically updating fee rules, payment limits, and promotion schedules without redeployment, and monitoring daily operational totals (payments, fees earned, commissions paid, and biller failures).
* **Support Employees:** Customer service staff who search payments by reference to inspect full lifecycle histories, block or unblock customer accounts, review reconciliation mismatch reports, and approve or reject customer refund requests.
* **Engineering & DevOps Team:** The software developers and leads (Requirements/Product Lead, Quality/DevOps Lead, Architecture Lead) responsible for designing, building, testing, maintaining, and deploying the PayLink backend, CI/CD pipeline, and mock biller integrations.
* **External Service Providers (Notification Gateways):** Third-party SMS, email, and push notification providers used to deliver payment receipts, failure notices, and status updates with retry handling.
* **Financial Regulators:** External regulatory authorities overseeing digital wallet operations and consumer fund protection in Egypt, imposing strict requirements against double-charging or mismanaging held customer funds[cite: 1, 2, 3, 4, 5, 7, 8, 9, 15].


## Design
The back-end system is projected to leverage a layered with a client-server subsystem for Customers.

## DevOps

- Stack: Rust; database TBD
- `docker compose up` starts the app (port TBD, set in `.env`)
- CI: build, fmt, clippy, test, compose check
- `main` protected: PR + 1 approval + green CI

## AI Prompt Log

See `docs/prompt-log.md`.
