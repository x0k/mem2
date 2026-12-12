// Shared unknown-error → message extraction (the extension analogue of
// web's `errorText` in web/src/lib/api.ts). One implementation replaces
// the inline `String((error as Error).message || error)` idiom that was
// repeated across Options/Popup/background — including its null crash:
// the unguarded form threw a TypeError on a null/undefined error instead
// of reporting it. Semantics preserved: a truthy `message` property
// (Error instance or plain object) wins, otherwise String(error) — so
// an Error with an empty message reads "Error", null reads "null".
export function errorText(error: unknown): string {
  const message = (error as { message?: unknown } | null | undefined)?.message;
  return String(message || error);
}
