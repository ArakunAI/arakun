// Vitest's stubGlobal on Jest, for the tests that came from phone/src/lib:
// a global set for one test and put back after it.

const saved = new Map<string, PropertyDescriptor | undefined>();

export function stubGlobal(name: string, value: unknown): void {
  if (!saved.has(name)) saved.set(name, Object.getOwnPropertyDescriptor(globalThis, name));
  Object.defineProperty(globalThis, name, { configurable: true, writable: true, value });
}

export function unstubAllGlobals(): void {
  for (const [name, before] of saved) {
    if (before) Object.defineProperty(globalThis, name, before);
    else delete (globalThis as Record<string, unknown>)[name];
  }
  saved.clear();
}
