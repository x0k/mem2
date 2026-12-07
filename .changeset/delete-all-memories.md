---
default: minor
---

# Delete all memories from account settings

The Account page has a danger zone with a confirmed “Delete all memories” action. It calls `DELETE /documents` to remove the signed-in user's documents, chunks, embeddings, tags and idempotency records in one transaction. Other users' archives and API keys are left untouched.
