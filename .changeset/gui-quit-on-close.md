---
default: patch
---

# Optional quit-on-close mode for the desktop GUI

Launching the desktop app with `--quit-on-close` (or `MEM2_GUI_QUIT_ON_CLOSE=1`) makes it run as a plain foreground app: no tray icon is created, `--hidden` autostart launches show the window instead of hiding to the tray, and closing the window drains collector polling and quits the process (like the tray Quit item) instead of hiding to the tray and polling in the background. The default close-to-tray behavior is unchanged.
