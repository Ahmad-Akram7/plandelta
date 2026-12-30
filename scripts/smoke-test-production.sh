#!/usr/bin/env bash
set -euo pipefail

BASE_URL="${PLANDELTA_API_URL:-http://127.0.0.1:3000}"
: "${PLANDELTA_API_KEY:?Set PLANDELTA_API_KEY to an organization API key}"
: "${PLANDELTA_ALLOWED_ORIGIN:?Set PLANDELTA_ALLOWED_ORIGIN to the exact browser origin}"

echo "Checking public liveness and database readiness..."
curl --fail --silent --show-error "$BASE_URL/health" >/dev/null
curl --fail --silent --show-error "$BASE_URL/ready" >/dev/null

echo "Checking that protected routes reject missing credentials..."
unauthenticated_status="$(curl --silent --show-error --output /dev/null --write-out '%{http_code}' "$BASE_URL/api/v1/projects")"
if [[ "$unauthenticated_status" != "401" ]]; then
  echo "Expected 401 without a bearer key, received $unauthenticated_status" >&2
  exit 1
fi

echo "Checking authenticated organization access..."
authenticated_status="$(curl --silent --show-error --output /dev/null --write-out '%{http_code}' --header "Authorization: Bearer $PLANDELTA_API_KEY" "$BASE_URL/api/v1/projects")"
if [[ "$authenticated_status" != "200" ]]; then
  echo "Expected 200 with a valid bearer key, received $authenticated_status" >&2
  exit 1
fi

echo "Checking exact-origin CORS preflight..."
preflight_headers="$(curl --silent --show-error --dump-header - --output /dev/null --request OPTIONS --header "Origin: $PLANDELTA_ALLOWED_ORIGIN" --header 'Access-Control-Request-Method: GET' "$BASE_URL/api/v1/projects")"
if ! grep --ignore-case --fixed-strings --quiet "access-control-allow-origin: $PLANDELTA_ALLOWED_ORIGIN" <<<"$preflight_headers"; then
  echo "The configured origin was not returned by CORS preflight." >&2
  exit 1
fi

echo "PlanDelta API smoke checks passed."
