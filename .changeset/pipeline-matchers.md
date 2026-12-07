---
default: minor
---

# Rework the capture pipeline into one matcher kind

The capture pipeline now has a single URL matcher instead of separate site switch, site list and YouTube nodes. The global blocklist and allowlist are pinned URL matchers that the popup's quick rules edit, and connections express intent: a blocklist match can go to Skip while an allowlist match goes to Capture.

Saved pipelines migrate automatically. The blocklist runs before the recapture window and the allowlist after it, so an allowlisted page still respects the window. Empty matchers are valid, and imported graphs that lack the pinned lists are repaired.
