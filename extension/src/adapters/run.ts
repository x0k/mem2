// Shared helper for injecting an adapter's page-side function.
//
// `chrome.scripting.executeScript` serialises `func`, so the function itself must
// be self-contained. Keeping the error translation here means every adapter fails
// with the same readable message when a page cannot be scripted.

export function friendlyError(error: unknown): Error {
  const message = String(
    (error && (error as Error).message) || error,
  );
  if (
    /cannot access|the extensions gallery cannot be scripted|cannot be scripted|missing host permission/i.test(
      message,
    )
  ) {
    return new Error("This page cannot be read by the extension.");
  }
  return new Error(message);
}

export async function runInTab<T>(
  tabId: number,
  func: (...args: any[]) => T | Promise<T>,
  args: unknown[] | null,
  world: "MAIN" | "ISOLATED" | null,
): Promise<T> {
  if (!Number.isInteger(tabId)) {
    throw new Error("No active tab.");
  }
  let results: chrome.scripting.InjectionResult<Awaited<T>>[];
  try {
    const options = {
      target: { tabId },
      func,
      args: args || [],
      ...(world ? { world } : {}),
    };
    results = (await chrome.scripting.executeScript(
      options as any,
    )) as chrome.scripting.InjectionResult<Awaited<T>>[];
  } catch (error) {
    throw friendlyError(error);
  }
  const value = results && results[0] ? results[0].result : null;
  if (value == null) {
    throw new Error("The page returned nothing to read.");
  }
  return value;
}
