---
default: patch
---

# Make release notes link to their pull requests and authors

Knope now renders each change with the pull request, commit and author that
introduced it, so the changelog and release pull request read like release
notes rather than a plain list. Soft-wrapped change file paragraphs are joined
before release so GitHub does not turn every source line into a hard break.
