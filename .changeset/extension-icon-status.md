---
default: patch
---

# Give the extension a status icon and a clearer name

The browser extension is now called **mem2 Capture** and uses the docs favicon
for its toolbar icon. The icon is a per-tab status light: a green dot means the
page qualifies for automatic capture, `✓` means captured, `…` means it is being
read or queued, `–` means a rule skipped it, and `!` means the attempt failed or
the API key was rejected. Hovering the icon shows the reason.

The popup also leads with a page-status callout, groups the capture buttons into
one primary action and two secondary actions, and gives connection errors their
own padded strip instead of loose text.
