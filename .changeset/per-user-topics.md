---
default: patch
---

# Manage topics per user

Topics are no longer a single server-wide list. Each user gets their own
`user_topic` rows, seeded from `MEM2_TOPICS` the first time they open the Tags
page, and the tagging worker now asks the decisions model for the document
owner's labels.

The Tags page gains a Topics editor: add, describe, and remove labels, with the
same 2–12 entries and `[a-z0-9_-]` rules as the environment variable. `GET
/topics` and `PUT /topics` expose the same list over the API.

Manual per-document tags are retired: the only user-managed vocabulary is the
topic list. Existing `kind = 'user'` rows are converted during the schema
migration — their labels join the owner's topic list and the documents keep them
as `topic` tags.
