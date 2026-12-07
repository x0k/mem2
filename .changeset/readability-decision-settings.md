---
default: minor
---

# Tune the readability gate and add a decision prompt

The Readability node now exposes its thresholds: minimum characters, minimum paragraphs and maximum link density. Set a value to 0 (or link density to 100%) to disable that check. Login forms and pages with no readable text are still always rejected.

The Decision model node has an optional Prompt that is sent with the URL, title and readability numbers to `/decide`. It adds guidance to the server's capture question, while the keep, skip and unsure answers stay fixed.
