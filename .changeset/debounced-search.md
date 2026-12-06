---
default: patch
---

# Search as you type

The Search page no longer needs a Search button. Typing, changing a filter, or
switching mode runs the query after a 300 ms pause; an in-flight request is
aborted when the input changes, and an empty query clears the results without
calling the API.
