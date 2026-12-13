---
default: patch
---

# Revoked API keys are deleted instead of kept as tombstones

Revoking an API key now deletes its row instead of soft-revoking it with a timestamp: the key disappears from the account key list immediately (no permanent "revoked" entries with badges), and the `revoked_at` column is dropped — schema migration 17 on both SQLite and Postgres purges previously soft-revoked rows. Authentication is unchanged in effect (a deleted hash misses the lookup exactly like a revoked one), and the `revoked_at` field is removed from the API key type in the server and the generated clients.
