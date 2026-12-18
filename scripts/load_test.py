#!/usr/bin/env python3
"""NFR-2 load test: a steady stream of ElectroCo payments against the running stack.

Setup (not timed): register + log in N customers and top each up.
Then fire RATE payments/second for DURATION seconds, round-robin over the
customers so nobody passes the fraud rules (5 payments / 60 s, 5,000 EGP / day).

    python3 scripts/load_test.py                 # 1300 customers, 100/s, 60 s
    python3 scripts/load_test.py --customers 20 --rate 5 --duration 10   # quick try

Needs aiohttp (Arch: pacman -S python-aiohttp). Prints counts per HTTP status,
latency percentiles, the achieved rate and the first errors.
"""

import argparse
import asyncio
import collections
import math
import time
import uuid

import aiohttp

PASSWORD = "LoadTest!2026"


def pct(sorted_values, p):
    """Nearest-rank percentile of an already sorted list."""
    if not sorted_values:
        return float("nan")
    k = max(0, math.ceil(p / 100 * len(sorted_values)) - 1)
    return sorted_values[k]


assert pct([1, 2, 3, 4, 5, 6, 7, 8, 9, 10], 50) == 5
assert pct([1, 2, 3, 4, 5, 6, 7, 8, 9, 10], 95) == 10
assert pct([7], 99) == 7


async def post(session, url, body, token=None, headers=None):
    h = dict(headers or {})
    if token:
        h["Authorization"] = f"Bearer {token}"
    async with session.post(url, json=body, headers=h) as r:
        return r.status, await r.json(content_type=None)


async def make_customer(session, base, run, i, topup, sem):
    async with sem:
        phone = f"015{run:03d}{i:05d}"  # 11 digits, unique per run
        status, body = await post(
            session,
            f"{base}/auth/register",
            {
                "full_name": f"Load {run}-{i}",
                "phone_number": phone,
                "email": f"load{run}-{i}@example.com",
                "password": PASSWORD,
            },
        )
        assert status in (200, 201), (status, body)
        status, body = await post(
            session, f"{base}/auth/login", {"identifier": phone, "password": PASSWORD}
        )
        assert status == 200, (status, body)
        token = body["token"]
        status, body = await post(
            session,
            f"{base}/wallets/top-up",
            {"amount": topup, "method": "SIMULATED_CARD"},
            token,
        )
        assert status in (200, 201), (status, body)
        return token


async def electroco_service_id(session, base, token):
    async with session.get(
        f"{base}/billers", headers={"Authorization": f"Bearer {token}"}
    ) as r:
        for biller in await r.json():
            if biller["code"] == "ELECTROCO":
                return biller["services"][0]["id"]
    raise SystemExit("ElectroCo isn't in GET /billers (is SEED_DEMO_DATA=true?)")


async def pay(session, base, token, service_id, amount, results):
    start = time.perf_counter()
    try:
        status, body = await post(
            session,
            f"{base}/payments",
            {
                "biller_service_id": service_id,
                "bill_amount": amount,
                "fields": {"meter_number": "12345678"},
            },
            token,
            {"Idempotency-Key": str(uuid.uuid4())},
        )
        payment_status = body.get("status") if isinstance(body, dict) else None
        results.append((status, payment_status, time.perf_counter() - start, None))
        if status >= 400:
            results[-1] = (status, None, results[-1][2], str(body)[:200])
    except Exception as e:  # count it, keep firing
        results.append(("error", None, time.perf_counter() - start, repr(e)[:200]))


async def main(a):
    run = int(time.time()) % 1000
    timeout = aiohttp.ClientTimeout(total=a.timeout)
    async with aiohttp.ClientSession(
        timeout=timeout, connector=aiohttp.TCPConnector(limit=a.connections)
    ) as session:
        print(f"setup: {a.customers} customers, top-up {a.topup} each ...", flush=True)
        t = time.perf_counter()
        sem = asyncio.Semaphore(a.setup_concurrency)
        tokens = await asyncio.gather(
            *(
                make_customer(session, a.base, run, i, a.topup, sem)
                for i in range(a.customers)
            )
        )
        service_id = await electroco_service_id(session, a.base, tokens[0])
        print(f"setup done in {time.perf_counter() - t:.1f} s", flush=True)

        total = a.rate * a.duration
        per_customer = math.ceil(total / a.customers)
        assert per_customer <= 5, f"{per_customer} payments per customer breaks the velocity rule"
        print(f"firing {total} payments at {a.rate}/s ...", flush=True)

        results, tasks = [], []
        t0 = time.perf_counter()
        for i in range(total):
            delay = t0 + i / a.rate - time.perf_counter()
            if delay > 0:
                await asyncio.sleep(delay)
            token = tokens[i % a.customers]
            tasks.append(
                asyncio.create_task(pay(session, a.base, token, service_id, a.amount, results))
            )
        send_seconds = time.perf_counter() - t0
        await asyncio.gather(*tasks)
        all_seconds = time.perf_counter() - t0

    codes = collections.Counter(r[0] for r in results)
    statuses = collections.Counter(r[1] for r in results if r[1])
    lat = sorted(r[2] * 1000 for r in results)
    errors = [r for r in results if r[3]]
    print("\n=== results ===")
    print(f"requests sent:      {len(results)}")
    print(f"send window:        {send_seconds:.1f} s  -> offered rate {total / send_seconds:.1f}/s")
    print(f"all answered after: {all_seconds:.1f} s  -> achieved rate {len(results) / all_seconds:.1f}/s")
    print(f"HTTP status counts: {dict(codes)}")
    print(f"payment statuses:   {dict(statuses)}")
    print(
        f"latency ms:         p50 {pct(lat, 50):.0f} · p95 {pct(lat, 95):.0f} · "
        f"p99 {pct(lat, 99):.0f} · max {lat[-1]:.0f}"
    )
    print(f"errors:             {len(errors)}")
    for e in errors[:10]:
        print("   ", e[0], e[3])


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    p.add_argument("--base", default="http://localhost:8080")
    p.add_argument("--customers", type=int, default=1300)
    p.add_argument("--topup", default="500.00")
    p.add_argument("--rate", type=int, default=100)
    p.add_argument("--duration", type=int, default=60)
    p.add_argument("--amount", default="10.00")
    p.add_argument("--timeout", type=float, default=30)
    p.add_argument("--connections", type=int, default=500)
    p.add_argument("--setup-concurrency", type=int, default=16)
    asyncio.run(main(p.parse_args()))
