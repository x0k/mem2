---
default: minor
---

# Shared UI components for web and extension

The web UI and the browser extension now share one component library, the
new `mem2-ui` workspace package in `ui/`. It holds the design tokens and the
components both surfaces need — `Button`, `Badge`, `Alert`, `Panel`,
`PanelHead`, `Field`, `Switch`, `Spinner`, `IconButton`, `Toast` and the
graph-editor node card (`FlowNode`) — styled with Tailwind utilities over a
single shared palette, and packaged with `@sveltejs/package` so each app
imports generated types from `dist/`.

Both graph editors (the extension capture pipeline and the web retention
policy) now render their nodes through the same `FlowNode` card, differing
only in node kinds, labels and accent colours. The extension's options page
and popup were rebuilt on the shared buttons, fields, switches and alerts,
replacing their duplicated local styles, and the web app's local primitive
components were deleted in favour of the shared ones. The extension build
gains Tailwind for its pages so the shared components render identically in
both places.
