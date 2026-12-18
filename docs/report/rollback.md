# Rollback evidence (CD with a simulated bad release)

**Run:** https://github.com/SeifElgendy-eg/paylink/actions/runs/50405560178
(started by hand on 2026-12-18 22:53 UTC, `main` at `802ecf1`, by Seif Eldin Elgendy)

```
gh workflow run "CD (local deploy)" --ref main -f simulate_bad_release=true
gh run watch 50405560178
```

## What happened

1. **Build:** the release image `ghcr.io/seifelgendy-eg/paylink:802ecf1…` was
   built and pushed, along with the mock images.
2. **Current production:** the workflow started the last good release
   (`:stable`) with Postgres, RabbitMQ and the mocks, and it was healthy.
3. **Bad deploy:** with `simulate_bad_release` ticked, the new release is
   started with its database URL pointing at a host that doesn't exist. It
   panicked at startup (`database migrations failed: … failed to lookup
   address information`), and `scripts/wait-for-health.sh` gave up after 60 s:
   `PayLink did not become healthy at http://localhost:8080/health`
   (22:58:59 → 22:59:59 UTC).
4. **Promote to stable:** skipped, so the broken image never became `:stable`.
5. **Roll back:** `:stable` was started again and answered
   `healthy after 1 attempt(s): {"status":"Healthy"}` at 23:00:01 UTC, about
   2 seconds after the failed health check.
6. The run then **fails on purpose** (`exit 1` in the rollback step) so a bad
   release shows up red on the Actions tab, with the summary
   "Deploy of `802ecf1` was unhealthy — rolled back to :stable (healthy)".

So the health check caught the bad release, nothing was promoted, and the
previous version was back up and healthy within seconds.
