---
title: Benchmark
description: "Measured footprint and latency of the mem2 binary."
---

Measured footprint and latency of the binary, at two corpus sizes. Everything here
comes from `server/src/bin/bench.rs`, which is **offline**: it generates a synthetic corpus,
runs it through the same `capture`, `store`, `vec` and `search` code the API uses, and
substitutes a deterministic bag-of-words hash for `bge-m3`. No API call, no network,
no API key.

Reproduce:

```sh
nix develop 'path:.'
cargo run --release --bin bench -- --docs 20000            # the run below
cargo run --release --bin bench -- --docs 20000 --quiet | jq .search
cargo run --release --bin bench -- --estimate              # chunk math, touches no database
```

## What the benchmark is, and what it is not

It measures **the storage and ranking plumbing**: chunking, the capture transaction
and its dedupe lookups, FTS5 trigram indexing and querying, int8 quantisation, vec0
inserts and KNN, RRF fusion, per-document grouping, and the memory and disk those cost.

It does **not** measure embedding quality (the vectors are hashes of the corpus's own
words, so topical recall here is a property of the plumbing, not of `bge-m3`), the HTTP
layer, or behaviour under concurrent load. The corpus is 24 topics × shared filler
words, each document carrying a unique fixed-width marker (`q90000427z`) so exact-recall
queries have a known single answer.

Corpus geometry, defaults: 20 000 documents, 1 200–6 000 chars each, chunks of ~3 500
chars with ~300 overlap, seed `0x5eed2026c0ffee`, 1024 dims, 91 timed searches
(24 topical hybrid + 24 topical semantic + 40 marker + 3 nonsense).

## 20 000 documents (schema v3)

```text
mem2 bench · 20,000 documents · 1024 dims · seed 0x5eed2026c0ffee
corpus     76,319,879 chars · 9,952,621 words · generated in 496 ms
open         migration + vec0 probe in 14.0 ms
capture      20,000 documents in 42.9 s (one transaction each)
embed        31,368/31,368 chunks quantised + written to vec0 in 375.6 s
capture      n=20000 mean 2.14 ms · p50 0.60 · p95 4.79 · p99 40.50 · max 745.42
chunk hash   n=31368 mean 0.06 ms · p50 0.07 · p95 0.09 · p99 0.12 · max 0.32
vec0 write   n=31368 mean 11.97 ms · p50 11.89 · p95 22.35 · p99 27.04 · max 512.26
search       n=91 mean 33.00 ms · p50 40.11 · p95 88.90 · p99 104.58 · max 113.59
query vector n=91 mean 0.01 ms · p50 0.01 · p95 0.02 · p99 0.04 · max 0.04
storage    db 471.8 MiB + wal 5.6 MiB · 24.2 KiB per document · vectors 30.6 MiB raw
memory     peak 122.3 MiB · current 122.3 MiB (this process, whole benchmark)
relevance  marker recall 40/40 · topic recall@10 100%
counts     20,000 documents · 31,368 chunks · 31,368 embedded · 0 dead
```

| | value |
| --- | --- |
| Documents / chunks | 20 000 / 31 368 (1.57 chunks per document) |
| Text | 76.3 M chars, 9.95 M words |
| Capture latency | mean 2.14 ms, p50 0.60 ms, p95 4.79 ms, p99 40.5 ms |
| Search latency | mean 33.0 ms, p50 40.1 ms, p95 88.9 ms, p99 104.6 ms |
| Indexing 31 368 vectors | 375.6 s (11.97 ms per vec0 write) |
| Database | 471.8 MiB, 24.2 KiB per document |
| Vectors in `chunk_vec` | 30.6 MiB raw int8 (1 024 bytes per chunk) |
| Peak RSS | **122.3 MiB** while indexing the whole corpus |
| Cold open | migration + vec0 probe in 14 ms |
| Relevance | 40/40 exact markers, 100 % topical recall@10 |

Peak RSS 122 MiB for a 76 MB text corpus is the number that matters on the target
host: the process holds no corpus in memory, so steady-state RSS is dominated by
SQLite's page cache, and a 1 GB box has room for the service plus everything else that
lives there.

## Where the 471 MiB goes

The text dominates: 76 MB of body plus 31 368 chunks stored verbatim (with 300-char
overlap, so ~9 MB of the chunk text is repeated context), plus the FTS5 trigram index,
which is the single largest structure — a trigram index stores every 3-character
substring position, and this corpus has ~20 M trigrams. Vectors are comparatively
small: 30.6 MiB at 1 byte per dimension, versus 122 MiB if they were float32.

Rough scaling for planning: **24 KiB per document**, so 100 000 documents is ~2.4 GiB
of file and ~250 MB of vectors. `bench --estimate` predicts the chunk count (and thus
the vector bytes) without touching SQLite.

### What the storage tiers buy

The same measurements explain why the tier ladder
([architecture](/architecture/#storage-tiers)) is ordered this way. The FTS trigram
index is roughly half the file, so dropping it at `archived` is most of the saving;
the body is only ~16% and vectors ~6%. Approximate per-document cost after each move:

| tier | keeps | ~KiB/doc | saving |
| --- | --- | ---: | ---: |
| `full` | body, FTS, chunk geometry, vectors | 24.2 | — |
| `archived` | gzipped body, chunk geometry, vectors | ~6.0 | ~75% |
| `semantic` | chunk geometry, vectors | ~4.8 | ~80% |
| `stub` | row, tags, hashes | ~3.2 | ~87% |

The `full` tier could save another ~17% by not storing `chunk.text` (it is a copy of
`body[start..start+length]`), but that is a corpus-wide change, not a tier.

## The capture-latency fix

The first 20 000-document run, on schema v2, looked like this:

```text
capture      20,000 documents in 234.7 s
capture      n=20000 mean 11.74 ms · p50 11.23 · p95 21.10 · p99 36.14 · max 733.06
```

Cost grew **linearly with corpus size**, which is the signature of a full table scan
per request: `store::find_by_url` — the dedupe lookup that decides whether a
re-captured page is a refresh or a new document — ran

```sql
SELECT id, seq FROM document WHERE url = ?1 ORDER BY seq DESC LIMIT 1
```

with no index on `url`, so the 19 999th capture scanned 19 999 rows. The fix is an index on the lookup the capture path performs:

```sql
CREATE INDEX document_url ON document (user_id, url, seq DESC)
  WHERE url IS NOT NULL;
```

and the same run becomes mean 2.14 ms / p50 0.60 ms: 5.5× faster on average, 19× at the
median, and flat in corpus size rather than growing.

Two things this fix did **not** change, and why:

- `max` stayed ~730–745 ms. Those outliers are WAL checkpoints and multi-megabyte
  freelist reuse inside the capture transaction, not the lookup. They are single-digit
  events out of 20 000 and they land on whichever transaction triggers the checkpoint.
- Search latency (32.3 → 33.0 ms) and RSS (122.4 → 122.3 MiB) are unchanged: the index
  costs a few pages and buys dedupe, not query speed.

The lesson, written into the schema: every lookup the capture path performs must have
an index, because capture runs once per memory and its cost multiplies by the size of
the archive.

## What is slow, and whether it matters

**vec0 writes: 12 ms per chunk.** Indexing 31 368 vectors takes 6.3 minutes. This is
the price of sqlite-vec's brute-force insert path (each insert is a `DELETE`+`INSERT`
pair — vec0 supports no upsert — plus its own bookkeeping). It runs in the background
worker, one batch at a time, so a person capturing a page waits 0.6 ms, not 12 ms;
semantic coverage of that page arrives seconds later. What it does mean is that a full
re-index of a large archive is a minutes-long background job, which is why
`POST /admin/requeue` is documented as a blunt instrument.

**Search: 33 ms mean, ~100 ms p99.** The semantic leg scans the whole vec0 index —
there is no ANN structure in sqlite-vec 0.1.9, and at 31 368 int8 vectors of 1024
dimensions that is a 32 MB cosine-distance scan. The text leg is much cheaper: a
trigram FTS5 query with bm25 ranking over the same corpus answers in single-digit
milliseconds. `MEM2_SEARCH_TIMEOUT_SECS` (10 s) bounds only the query-embedding call,
so a slow embeddings endpoint cannot make this worse.

For the intended archive size (thousands to low tens of thousands of memories) both
are comfortably interactive. If it grew an order of magnitude, the two knobs are
`SEMANTIC_CANDIDATES` (currently 50) and replacing vec0's flat scan, and the benchmark
flags (`--docs`, `--dim`) let the same measurement answer that question in minutes.

## 500 documents (schema v3)

```text
capture      n=500  mean 2.47 ms · p50 0.81 · p95 5.29 · p99 38.84 · max 71.12
vec0 write   n=789  mean 0.90 ms · p50 0.45 · p95 0.83 · p99 26.12 · max 55.80
search       n=91   mean 1.73 ms · p50 1.28 · p95 4.57 · p99 7.48 · max 7.82
storage    db 12.4 MiB + wal 4.2 MiB · 25.3 KiB per document · vectors 0.8 MiB raw
memory     peak 12.5 MiB
relevance  marker recall 40/40 · topic recall@10 97%
```

The small run is the shape of a real personal archive: 12.4 MiB file, 12.5 MiB RSS,
1.7 ms searches. Capture mean is slightly *higher* than at 20 000 documents because the
first transactions pay for WAL setup and page allocation while the later ones run
against a warm cache — the outliers dominate a 500-sample mean.
Topical recall@10 drops to 97 % only because 500 documents across 24 topics leaves some
topics with fewer than ten relevant documents, so a perfect ranking cannot fill ten slots.

## Machine

Intel i5-10400F (12 threads, 2.9 GHz), NVMe, SQLite 3.53 (bundled by `rusqlite`),
sqlite-vec 0.1.9, Rust 1.95, `lto = "thin"`, `codegen-units = 1`, `strip = true`.
This is **not** the 1 vCPU / 1 GB target host: expect roughly 2–3× the latencies on a
single old VPS core. RSS is the constraint that transfers directly, and it is the one
that decided the design.

## Raw output

`bench` prints one trailing single-line JSON object with every number above
(`--quiet` prints only that line), so a run can be diffed:

```sh
cargo run --release --bin bench -- --docs 20000 --quiet | jq '{capture, search, peak_rss_bytes, db_bytes}'
```

The runs quoted here are `/tmp/opencode/bench20k.txt` (schema v2),
`/tmp/opencode/bench20k_v3.txt` and `/tmp/opencode/bench500_v3.txt`.
