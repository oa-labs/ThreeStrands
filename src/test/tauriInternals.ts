/**
 * Pretends to run inside Tauri (`window.__TAURI_INTERNALS__` is present) and
 * returns a function that removes it again. Call the returned function in
 * `afterEach`. Pass `internals` when the test needs `invoke` or similar.
 */
export function installTauriInternals(internals: object = {}) {
  Object.defineProperty(window, "__TAURI_INTERNALS__", { value: internals, configurable: true });
  return () => { Reflect.deleteProperty(window, "__TAURI_INTERNALS__"); };
}
