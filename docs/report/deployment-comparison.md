# Deployment Comparison: local vs. 2 cloud options

**Author:** Seif Eldin Elgendy (Track 4) · Prices checked 18 Dec 2026, USD, before tax.

## What has to run

| Part | Needed in production? |
|---|---|
| PayLink app (Rust/Axum container) | Yes |
| PostgreSQL 17 | Yes |
| RabbitMQ (payment events → notifications) | Yes |
| 4 mock billers + SMS mock | **No.** Test stand-ins only; real billers/SMS provider replace them. |

Sizing assumption: one small app container (0.5 vCPU, 1 GB), one small database, one broker, running 24/7 (≈ 730 h/month).

## The three options

| | **1. Local (today)** | **2. AWS managed** | **3. Render + CloudAMQP** |
|---|---|---|---|
| **App** | `docker compose` (laptop / CI runner) | ECS on Fargate | Render web service |
| **Database** | Postgres container | RDS PostgreSQL | Render Postgres |
| **Broker** | RabbitMQ container | Amazon MQ (RabbitMQ) or CloudAMQP | CloudAMQP |
| **Cost / month** | **$0** | **≈ $240** with Amazon MQ · **≈ $50–80** with CloudAMQP | **≈ $45** hobby · **≈ $95** NFR-2 ready |
| **Scaling** | None (one machine) | Best: more Fargate tasks, bigger RDS, Multi-AZ | Easy vertical; horizontal per instance; fewer knobs |
| **Effort to set up** | Done (CD already deploys this way) | Highest: VPC, IAM, load balancer, secrets | Lowest: connect repo, set env vars |
| **Main risk** | Not reachable by users; data lost with the machine | Cost surprises; most config to get wrong | Two vendors; less control; smaller limits |

### Cost working

**2. AWS** (US East):
- Fargate: $0.000011244 per vCPU-second + $0.000001235 per GB-second → 0.5 vCPU + 1 GB ≈ **$18/month**.
- RDS PostgreSQL `db.t4g.micro`: ≈ **$12/month** (compute only; storage and backups extra).
- Amazon MQ RabbitMQ `mq.m5.large`: $0.288/hour ≈ **$210/month**, storage $0.10/GB-month.
- Swap Amazon MQ for CloudAMQP (below) → total ≈ $50–80.
- Not priced here: load balancer, data transfer, NAT. They add to the total.

**3. Render + CloudAMQP:**
- Render web service: **$7** (0.5 CPU, 512 MB) or **$25** (1 CPU, 2 GB).
- Render Postgres: **$6** (256 MB) or **$19** (1 GB); storage $0.30/GB.
- CloudAMQP: **$19** "Tough Tiger" (shared, 10 M messages/month) or **$50** "Sassy Squirrel" (dedicated, 500 msg/s).
- Hobby: $7 + $19 + $19 = **$45**. NFR-2 ready: $25 + $19 + $50 = **$94**.

> **Why the $50 broker for NFR-2:** 100 payments/s all month ≈ 259 M events — far over Tough Tiger's 10 M/month. Sassy Squirrel's 500 msg/s covers it.

## Recommendation

- **For the course / demo:** stay **local**. Free, already automated (CI builds, CD deploys with health check + rollback), and the graders run `docker compose up`.
- **For a real launch:** **Option 3** first (cheapest, fastest to run). Move to **Option 2** when we need Multi-AZ, private networking or more than one region.
- **Either cloud:** same Docker image and env vars (`DATABASE_URL`, `AMQP_URL`, `SMS_URL`, biller URLs). No code change.

## Sources

- [AWS Fargate pricing](https://aws.amazon.com/fargate/pricing/)
- [Amazon RDS for PostgreSQL pricing](https://aws.amazon.com/rds/postgresql/pricing/) · `db.t4g.micro` monthly figure via [Bytebase dbcost](https://www.bytebase.com/dbcost/rds/instance/db.t4g.micro/)
- [Amazon MQ pricing](https://aws.amazon.com/amazon-mq/pricing/)
- [Render pricing](https://render.com/pricing)
- [CloudAMQP plans & pricing](https://www.cloudamqp.com/pricing)
