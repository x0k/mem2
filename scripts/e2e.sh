#!/usr/bin/env bash
# End-to-end test of the mem2 binary: temporary database, port 8799, real
# embeddings endpoint when .env has a key.
#
# The script starts its own mem2 process on 127.0.0.1:8799 with a throwaway
# database file in a temporary directory, and deletes both afterwards. It needs
# no Docker, no Postgres, no external service.
#
#   ./scripts/e2e.sh                      # uses target/release/mem2
#   MEM2_BIN=target/debug/mem2 ./scripts/e2e.sh
#
# Semantic and hybrid checks run when OPENAI_API_KEY is available; without one the
# script asserts the designed fallback instead (503 for semantic, degraded=true for
# hybrid), so it passes either way and prints which path it took.
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$root"

bin="${MEM2_BIN:-target/release/mem2}"
addr="${MEM2_E2E_ADDR:-127.0.0.1:8799}"
base="http://${addr}"

command -v jq >/dev/null || { echo "FAIL: jq is required (nix develop path:. provides it)" >&2; exit 1; }
[[ -x "$bin" ]] || {
  echo "FAIL: $bin not found. Build it first:" >&2
  echo "  nix develop path:. -c cargo build --release" >&2
  exit 1
}

work="$(mktemp -d)"
db="$work/mem2.db"
log="$work/mem2.log"
token="$(head -c 16 /dev/urandom | od -An -tx1 | tr -d ' \n')"
idem_key="mem2-e2e-brushless-motor-commutation"
title="How brushless motors control commutation"
source_url="https://example.org/brushless-motor-commutation"
body=$(
  cat <<'EOF'
A brushless DC motor has no brushes: the rotor is a permanent magnet and the
stator windings are energised in sequence by electronic commutation. Three
hall-effect sensors report rotor position, and the controller energises two of
the three windings at a time so the magnetic field leads the rotor by roughly
sixty electrical degrees. Each of the six steps of the trapezoidal sequence
switches which pair of windings carries current; this is what replaces the
mechanical commutator of a brushed motor. Sensorless drives estimate the same
commutation instant from back-EMF zero crossings instead.
EOF
)

pid=""
cleanup() {
  if [[ -n "$pid" ]] && kill -0 "$pid" 2>/dev/null; then
    kill -TERM "$pid" 2>/dev/null || true
    wait "$pid" 2>/dev/null || true
  fi
  rm -rf "$work"
}
trap cleanup EXIT INT TERM

fail() {
  echo "FAIL: $*" >&2
  if [[ -s "$log" ]]; then
    echo "--- service log ---" >&2
    tail -40 "$log" >&2
  fi
  exit 1
}

# ---- embeddings configuration (read, never echoed) -----------------------------
# Only the names mem2 itself reads. `set -u` means each expansion carries `:-`.
read_env_var() {
  [[ -f .env ]] || return 0
  sed -n "s/^$1=//p" .env | tail -1
}

if [[ -z "${OPENAI_API_KEY:-}" ]]; then
  key="$(read_env_var OPENAI_API_KEY)"
  [[ -n "$key" ]] && export OPENAI_API_KEY="$key"
fi
for name in OPENAI_BASE_URL EMBED_MODEL EMBED_DIM; do
  if [[ -z "${!name:-}" ]]; then
    value="$(read_env_var "$name")"
    [[ -n "$value" ]] && export "$name"="$value"
  fi
done
if [[ -n "${OPENAI_API_KEY:-}" ]]; then
  embeddings=yes
  echo "embeddings: endpoint configured (${OPENAI_BASE_URL:-https://api.openai.com/v1}, ${EMBED_MODEL:-bge-m3})"
else
  embeddings=no
  echo "embeddings: no OPENAI_API_KEY, asserting the degraded path"
fi

# ---- start the service ---------------------------------------------------------
export MEM2_ADDR="$addr" MEM2_DB="$db" MEM2_TOKEN="$token" RUST_LOG="${RUST_LOG:-info}"

"$bin" >"$log" 2>&1 &
pid=$!

for _ in {1..60}; do
  if curl -fsS "$base/health" >/dev/null 2>&1; then break; fi
  kill -0 "$pid" 2>/dev/null || fail "service exited during startup"
  sleep 0.25
done
curl -fsS "$base/health" >/dev/null || fail "no /health answer on $base"
echo "health: $base answers (pid $pid, database $db)"

# Every API call writes the body to $work/body and the status to $work/status, so
# nothing here has to parse a header line.
api() { # method path [extra curl args…]
  local method="$1" path="$2"
  shift 2
  curl -sS -o "$work/body" -w '%{http_code}' -X "$method" \
    -H "authorization: Bearer $token" "$@" "$base$path" >"$work/status" || true
  cat "$work/status"
}

json() { jq -r "$1" "$work/body"; }

# ---- auth ----------------------------------------------------------------------
status="$(curl -sS -o "$work/body" -w '%{http_code}' -X POST \
  -H 'content-type: application/json' -d '{"body":"no token here"}' "$base/capture")"
[[ "$status" == "401" ]] || fail "unauthenticated POST /capture returned $status, expected 401"
echo "auth: 401 without a token"

# ---- capture -------------------------------------------------------------------
capture_payload() {
  jq -nc --arg title "$title" --arg url "$source_url" --arg body "$1" --arg key "$idem_key" \
    '{title:$title, url:$url, source_type:"web", body:$body, idempotency_key:$key}'
}

status="$(api POST /capture -H 'content-type: application/json' -d "$(capture_payload "$body")")"
[[ "$status" == "201" ]] || fail "POST /capture returned $status, expected 201: $(cat "$work/body")"
id_first="$(json .id)"
seq_first="$(json .seq)"
[[ -n "$id_first" && "$id_first" != "null" ]] || fail "capture returned no id"
[[ "$(json .status)" == "created" ]] || fail "first capture: status=$(json .status), expected created"
[[ "$(json .matched_by)" == "none" ]] || fail "first capture: matched_by=$(json .matched_by), expected none"
echo "capture: $id_first seq=$seq_first chunks=$(json .chunk_count) words=$(json .word_count)"

# ---- idempotent replay ---------------------------------------------------------
# A replay answers with the code the original capture got (201 here, because storage
# created the document the first time). `matched_by` is the only field that says this
# was a replay, which is what makes a retried POST indistinguishable from the request
# it retries.
status="$(api POST /capture -H 'content-type: application/json' -d "$(capture_payload "$body")")"
[[ "$status" == "201" ]] || fail "replay returned $status, expected 201: $(cat "$work/body")"
[[ "$(json .id)" == "$id_first" ]] ||
  fail "idempotency: replay returned id $(json .id), expected $id_first"
[[ "$(json .seq)" == "$seq_first" ]] ||
  fail "idempotency: replay allocated a new seq ($(json .seq), expected $seq_first)"
[[ "$(json .matched_by)" == "idempotency_key" ]] ||
  fail "replay: matched_by=$(json .matched_by), expected idempotency_key"
echo "capture: replay under the same Idempotency-Key returned $id_first ($status)"

# ---- content dedupe (different key, same body) ---------------------------------
status="$(api POST /capture -H 'content-type: application/json' -H 'idempotency-key: mem2-e2e-second-key' \
  -d "$(jq -nc --arg body "$body" '{body:$body, source_type:"note"}')")"
[[ "$status" == "200" ]] || fail "duplicate capture returned $status, expected 200: $(cat "$work/body")"
[[ "$(json .duplicate)" == "true" ]] || fail "expected duplicate=true, got $(cat "$work/body")"
[[ "$(json .matched_by)" == "content_hash" ]] ||
  fail "expected matched_by=content_hash, got $(json .matched_by)"
[[ "$(json .id)" == "$id_first" ]] || fail "content dedupe returned a different id: $(json .id)"
echo "capture: identical body deduped by content hash"

# ---- URL refresh in place ------------------------------------------------------
status="$(api POST /capture -H 'content-type: application/json' -H 'idempotency-key: mem2-e2e-refresh' \
  -d "$(jq -nc --arg url "$source_url" '{url:$url, source_type:"web", body:"The same page, revised: trapezoidal commutation now uses block commutation with six steps and back-EMF zero crossings for the sensorless case."}')")"
[[ "$status" == "200" ]] || fail "URL refresh returned $status, expected 200: $(cat "$work/body")"
[[ "$(json .id)" == "$id_first" ]] ||
  fail "refresh must keep the id: got $(json .id), expected $id_first"
[[ "$(json .status)" == "updated" ]] || fail "refresh: status=$(json .status), expected updated"
[[ "$(json .matched_by)" == "canonical_url" ]] ||
  fail "refresh: matched_by=$(json .matched_by), expected canonical_url"
seq_second="$(json .seq)"
[[ "$seq_second" != "$seq_first" ]] ||
  fail "refresh must allocate a new seq: both are $seq_first"
echo "capture: $id_first refreshed in place (seq $seq_first -> $seq_second)"

# ---- validation ----------------------------------------------------------------
status="$(api POST /capture -H 'content-type: application/json' \
  -d '{"body":"some body","source_type":"telepathy"}')"
[[ "$status" == "400" ]] || fail "bad source_type returned $status, expected 400"
[[ "$(json .error)" == "bad_request" ]] || fail "expected error=bad_request, got $(cat "$work/body")"

status="$(api POST /capture -H 'content-type: application/json' -d '{"body":"   \n  "}')"
[[ "$status" == "400" ]] || fail "empty body returned $status, expected 400"

# ---- text search ---------------------------------------------------------------
# The refreshed body no longer says "brushless", so that query must come up empty:
# it proves the URL refresh replaced the indexed text instead of adding a copy.
status="$(api GET '/search?q=brushless+motor&mode=text')"
[[ "$status" == "200" ]] || fail "text search returned $status: $(cat "$work/body")"
[[ "$(json .mode)" == "text" ]] || fail "mode=$(json .mode), expected text"
[[ "$(json .degraded)" == "false" ]] || fail "text search reported degraded=true"
[[ "$(jq '.results | length' "$work/body")" == "0" ]] ||
  fail "the replaced body is still searchable: $(cat "$work/body")"

status="$(api GET '/search?q=commutation&mode=text')"
[[ "$status" == "200" ]] || fail "text search returned $status: $(cat "$work/body")"
hits="$(jq '[.results[] | select(.document_id == "'"$id_first"'")] | length' "$work/body")"
[[ "$hits" == "1" ]] || fail "text search: expected 1 hit for $id_first, got $hits ($(jq -c '.results | length' "$work/body") results)"
snippet="$(jq -r '.results[] | select(.document_id == "'"$id_first"'") | .snippet' "$work/body")"
[[ "${snippet,,}" == *commutation* ]] || fail "snippet does not contain the match: $snippet"
echo "search: text mode found $id_first ($(json .took_ms) ms)"

# ---- wait for semantic coverage ------------------------------------------------
if [[ "$embeddings" == yes ]]; then
  covered=no
  for _ in {1..120}; do
    curl -fsS "$base/health" -o "$work/body"
    embedded="$(jq -r '.counts.embedded' "$work/body")"
    total_chunks="$(jq -r '.counts.chunks' "$work/body")"
    if [[ "$total_chunks" -gt 0 && "$embedded" == "$total_chunks" ]]; then covered=yes; break; fi
    sleep 0.5
  done
  [[ "$covered" == yes ]] || fail "chunks were not embedded in time: $(cat "$work/body")"
  echo "embeddings: $embedded/$total_chunks chunks embedded"
fi

# ---- semantic search -----------------------------------------------------------
if [[ "$embeddings" == yes ]]; then
  status="$(api GET '/search?q=how+does+a+motor+switch+its+windings&mode=semantic')"
  [[ "$status" == "200" ]] || fail "semantic search returned $status: $(cat "$work/body")"
  [[ "$(json .degraded)" == "false" ]] || fail "semantic search reported degraded=true: $(cat "$work/body")"
  sem_hits="$(jq '[.results[] | select(.document_id == "'"$id_first"'")] | length' "$work/body")"
  [[ "$sem_hits" -ge 1 ]] || fail "semantic search did not find $id_first: $(jq -c '.results[] | {document_id, score}' "$work/body")"
  dist="$(jq -r '[.results[] | select(.document_id == "'"$id_first"'") | .distance] | min' "$work/body")"
  [[ "$dist" != "null" ]] || fail "semantic hit has no cosine distance"
  echo "search: semantic mode found $id_first (cosine distance $dist, $(json .took_ms) ms)"
else
  status="$(api GET '/search?q=how+does+a+motor+switch+its+windings&mode=semantic')"
  [[ "$status" == "503" ]] || fail "semantic search without a key returned $status, expected 503"
  echo "search: semantic mode answers 503 without an API key, as designed"
fi

# ---- hybrid search -------------------------------------------------------------
status="$(api GET '/search?q=commutation&mode=hybrid&limit=5')"
[[ "$status" == "200" ]] || fail "hybrid search returned $status: $(cat "$work/body")"
hybrid_hits="$(jq '[.results[] | select(.document_id == "'"$id_first"'")] | length' "$work/body")"
[[ "$hybrid_hits" -ge 1 ]] || fail "hybrid search did not find $id_first: $(cat "$work/body")"
if [[ "$embeddings" == yes ]]; then
  [[ "$(json .degraded)" == "false" ]] || fail "hybrid search degraded with a working endpoint: $(cat "$work/body")"
else
  [[ "$(json .degraded)" == "true" ]] || fail "hybrid search should be degraded without a key"
  [[ "$(jq -r '.notes | length' "$work/body")" -ge 1 ]] || fail "a degraded search must explain itself in .notes"
fi
echo "search: hybrid mode found $id_first (degraded=$(json .degraded))"

# ---- filters -------------------------------------------------------------------
status="$(api GET '/search?q=commutation&mode=text&source_type=note')"
[[ "$(jq '[.results[] | select(.document_id == "'"$id_first"'")] | length' "$work/body")" == "0" ]] ||
  fail "source_type=note should exclude the web document"
status="$(api GET '/search?q=commutation&mode=text&source_type=web')"
[[ "$(jq '[.results[] | select(.document_id == "'"$id_first"'")] | length' "$work/body")" == "1" ]] ||
  fail "source_type=web should include the document"
status="$(api GET '/search?q=commutation&mode=text&since=2020-01-01&until=2020-12-31')"
[[ "$(jq '.results | length' "$work/body")" == "0" ]] ||
  fail "a 2020 window must exclude today's capture: $(cat "$work/body")"
status="$(api GET '/search?q=qqzplvb+wmotxjk&mode=text')"
[[ "$(jq '.results | length' "$work/body")" == "0" ]] || fail "a nonsense query must find nothing"
echo "filters: source_type and since/until behave"

# ---- discover ------------------------------------------------------------------
# `/discover` is a proxy: it must return real results and it must persist nothing
# until the caller explicitly captures one. Without a key the route is 503.
if [[ "$embeddings" == yes ]]; then
  status="$(api POST /discover -H 'content-type: application/json' \
    -d '{"query":"brushless motor commutation","max_results":2}')"
  [[ "$status" == "200" ]] || fail "POST /discover returned $status: $(cat "$work/body")"
  [[ "$(json .query)" == "brushless motor commutation" ]] || fail "discover echoed query=$(json .query)"
  discover_count="$(jq '.results | length' "$work/body")"
  [[ "$discover_count" -ge 1 ]] || fail "discover returned no results: $(cat "$work/body")"
  cp "$work/body" "$work/discover.json"
  disc_body="$(jq -r '.results[0].content' "$work/discover.json")"
  disc_title="$(jq -r '.results[0].title // "discovered result"' "$work/discover.json")"
  disc_url="$(jq -r '.results[0].url // ""' "$work/discover.json")"
  [[ -n "$disc_body" ]] || fail "the first discover result has no content to capture"

  # The explicit capture is the only step that writes.
  status="$(api POST /capture -H 'content-type: application/json' \
    -d "$(jq -nc --arg body "$disc_body" --arg title "$disc_title" --arg url "$disc_url" \
      '{body:$body, title:$title, url:$url, source_type:"web"}')")"
  [[ "$status" == "201" || "$status" == "200" ]] ||
    fail "capturing a discover result returned $status: $(cat "$work/body")"
  id_discovered="$(json .id)"
  echo "discover: $discover_count result(s); captured $id_discovered"
else
  status="$(api POST /discover -H 'content-type: application/json' \
    -d '{"query":"anything","max_results":1}')"
  [[ "$status" == "503" ]] || fail "discover without a key returned $status, expected 503"
  id_discovered=""
  echo "discover: answers 503 without an API key, as designed"
fi

# ---- tagging and the tag filter ------------------------------------------------
# Tagging is best-effort. When it works, a topic appears and ?tag= narrows the
# result set; when the decisions endpoint is down the e2e skips rather than fails.
tag_topic=""
if [[ "$embeddings" == yes ]]; then
  tagged=no
  for _ in {1..60}; do
    status="$(api GET "/documents/$id_first")"
    if [[ "$status" == "200" ]] &&
      [[ "$(jq '[.tags[] | select(.kind == "topic")] | length' "$work/body")" -ge 1 ]]; then
      tagged=yes
      break
    fi
    sleep 0.5
  done
  if [[ "$tagged" == yes ]]; then
    tag_topic="$(jq -r '[.tags[] | select(.kind == "topic")][0].label' "$work/body")"
    status="$(api GET /tags)"
    [[ "$status" == "200" ]] || fail "GET /tags returned $status: $(cat "$work/body")"
    [[ "$(jq --arg t "$tag_topic" '[.tags[] | select(.label == $t)] | length' "$work/body")" -ge 1 ]] ||
      fail "GET /tags does not list $tag_topic: $(cat "$work/body")"

    status="$(api GET "/search?q=commutation&mode=text&tag=$tag_topic")"
    [[ "$(jq '[.results[] | select(.document_id == "'"$id_first"'")] | length' "$work/body")" == "1" ]] ||
      fail "?tag=$tag_topic did not return $id_first: $(cat "$work/body")"
    status="$(api GET '/search?q=commutation&mode=text&tag=definitely-not-a-tag')"
    [[ "$(jq '.results | length' "$work/body")" == "0" ]] ||
      fail "an unknown tag must match nothing: $(cat "$work/body")"
    echo "tagging: topic=$tag_topic; the tag filter works"
  else
    echo "tagging: skipped (no tags within 30s; decisions endpoint may be unavailable)"
  fi
fi

# Remove the discovered document so the listing assertions still describe one
# memory; if discovery found the same URL as the fixture, capturing it refreshed
# that document instead of creating a second one.
if [[ -n "${id_discovered:-}" && "$id_discovered" != "$id_first" ]]; then
  status="$(api DELETE "/documents/$id_discovered")"
  [[ "$status" == "204" ]] || fail "deleting the discovered document returned $status"
fi

# ---- list, get, delete ---------------------------------------------------------
status="$(api GET '/documents?limit=10')"
[[ "$(jq '.documents | length' "$work/body")" == "1" ]] ||
  fail "expected exactly 1 document in the listing: $(cat "$work/body")"
listed="$(jq -r '.documents[0].id' "$work/body")"
[[ "$listed" == "$id_first" ]] || fail "listing returned $listed, expected $id_first"

status="$(api GET "/documents/$id_first")"
[[ "$status" == "200" ]] || fail "GET /documents/{id} returned $status"
[[ "$(json .source_type)" == "web" ]] || fail "document source_type=$(json .source_type)"
[[ "$(json .url)" == "$source_url" ]] || fail "document url=$(json .url), expected $source_url"
[[ "$(jq -r '.body | length' "$work/body")" -gt 100 ]] || fail "GET /documents/{id} must include the body"

status="$(api DELETE "/documents/$id_first")"
[[ "$status" == "204" ]] || fail "DELETE returned $status, expected 204: $(cat "$work/body")"
status="$(api GET "/documents/$id_first")"
[[ "$status" == "404" ]] || fail "GET after delete returned $status, expected 404"
curl -fsS "$base/health" -o "$work/body"
[[ "$(jq -r '.counts.documents' "$work/body")" == "0" ]] || fail "document still counted after delete"
status="$(api GET '/search?q=commutation&mode=text')"
[[ "$(jq '.results | length' "$work/body")" == "0" ]] ||
  fail "deleted document is still searchable: $(cat "$work/body")"
echo "documents: list, get, delete (and the delete removed it from the index)"

# ---- requeue -------------------------------------------------------------------
status="$(api POST /admin/requeue)"
[[ "$status" == "200" ]] || fail "POST /admin/requeue returned $status: $(cat "$work/body")"
echo "admin: requeued $(json .requeued_chunks) chunks"

# ---- the UI --------------------------------------------------------------------
curl -fsS "$base/" -o "$work/body"
grep -q 'window.MEM2_TOKEN_REQUIRED = true;' "$work/body" ||
  fail "index.html did not get the token-required flag injected"
if grep -q '__TOKEN_REQUIRED__' "$work/body"; then
  fail "the placeholder survived into the response"
fi
status="$(curl -sS -o "$work/app.js" -D "$work/h2" -w '%{http_code}' "$base/app.js")"
[[ "$status" == "200" ]] || fail "/app.js returned $status"
grep -qi 'content-type: text/javascript' "$work/h2" || fail "/app.js is not served as JavaScript"
grep -q 'MEM2_TOKEN_REQUIRED' "$work/app.js" || fail "/app.js does not read the token flag"
grep -q '"/search' "$work/app.js" || fail "/app.js does not call the search route"
echo "ui: index.html and /app.js served by the same binary"

# ---- unknown route -------------------------------------------------------------
status="$(api GET '/nope')"
[[ "$status" == "404" ]] || fail "unknown route returned $status, expected 404"

kill -TERM "$pid"
wait "$pid" 2>/dev/null || true
pid=""

grep -q 'stopped' "$log" || fail "the service did not shut down cleanly"
[[ -f "$db" ]] || fail "the database file disappeared"
echo "shutdown: clean; database $(du -h "$db" | cut -f1), $(grep -c 'listening' "$log") listen line(s)"

echo "PASS (embeddings=$embeddings)"
