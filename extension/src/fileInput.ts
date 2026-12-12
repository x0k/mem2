// Reading a file from a hidden <input type="file"> change event,
// shared by the options page importers (backup import, registry upload).
// The input value is reset so picking the same file again re-fires.

export function fileFromEvent(event: Event): File | null {
  const input = event.currentTarget as HTMLInputElement;
  const file = input.files?.[0] ?? null;
  input.value = "";
  return file;
}
