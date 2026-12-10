---
default: minor
---

# Remove document node in the retention graph

The Retention graph gains a `remove` terminal node — **Remove document** in
the editor's Outcomes group — beside `settle` and `defer`. Wiring a branch
to it deletes the matched document entirely: the row itself, its body,
chunks, vectors and gist, through the same delete path as an explicit
`DELETE /documents/{id}`. It is the stronger sibling of a `stub` settle
(which keeps title, URL and gist): where the stub forgets the text but
remembers the source, `remove` forgets the source too — for example,
ephemeral-category captures past an age gate, or a domain the archive no
longer wants at all.

Removal is the explicit forget, so unlike a settle it is not gated on the
gist/vector safety rules: a document with no summary yet or incomplete
embeddings is still removed, because nothing is left for a missing gist to
make invisible. The delete is seq-guarded against the worker's claimed
snapshot (like a tier move), so a re-capture between claim and decision is
never deleted on stale evidence. Chunkless verbatim captures never reach
the graph — internal payloads such as the extension's synced settings stay
exactly as captured — so they cannot be removed this way; delete those
explicitly. The server validates and evaluates the new kind (`remove`,
a terminal with no outputs) and the editor mirrors it, including a
permanent-and-irreversible warning in the node inspector.
