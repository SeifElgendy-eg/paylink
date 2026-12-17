#!/usr/bin/env bash
# Wait until PayLink answers GET /health with {"status":"Healthy"}.
# Usage: scripts/wait-for-health.sh [url] [attempts]
# Exits 0 when healthy, 1 after all attempts fail (and prints the app's logs).
set -uo pipefail

URL="${1:-http://localhost:${APP_PORT:-8080}/health}"
ATTEMPTS="${2:-30}"

for i in $(seq 1 "$ATTEMPTS"); do
  body="$(curl -fsS --max-time 2 "$URL" 2>/dev/null)" && \
    echo "$body" | grep -q '"Healthy"' && {
      echo "healthy after ${i} attempt(s): $body"
      exit 0
    }
  sleep 2
done

echo "::error::PayLink did not become healthy at $URL"
docker compose logs app --tail 50 2>/dev/null || true
exit 1
