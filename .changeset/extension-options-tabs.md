---
default: minor
---

# Redesign the extension options and pipeline editor

The options page is now a desktop-first tabbed window — Connection, Capture,
Backup and About — with a readable narrow layout. Automatic capture and the
pipeline share one tab, and switching tabs no longer resets the graph viewport
or loses edges.

The capture pipeline gains a **Site switch** node with ordered URLPattern cases
and a required Other output, so YouTube or any other site can take its own
branch. Creating a site rule builds the matching site-list and blocklist nodes
on demand, and site lists, registries and node settings are managed in the
inspector with a clear selection state and a single delete action.

Development builds are marked with a `[dev]` prefix in the toolbar tooltip and
page titles, and page icons are generated from the Lucide set instead of being
loaded at runtime.
