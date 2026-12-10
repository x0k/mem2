---
default: minor
---

# Reset deferred reviews from the Danger zone

The Account page's Danger zone gains a "Reset deferred reviews" action next to
"Delete all memories". It calls the new session-only
`POST /consolidation/reset-reviews`, which sets every deferred document's
`consolidate_after` deadline to now, so the consolidation worker reviews them
on its next pass instead of waiting out a long defer. Documents that have
already settled are not pulled back into the review queue, and the response
reports how many reviews were reset.
