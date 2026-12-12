/**
 * Navigate from outside React components (toasts, background code). BrowserRouter
 * listens to `popstate`, so pushing state and dispatching the event routes in-app.
 */
export function navigateTo(path: string): void {
  window.history.pushState({ usr: null, key: Math.random().toString(36).slice(2), idx: (window.history.state?.idx ?? 0) + 1 }, "", path);
  window.dispatchEvent(new PopStateEvent("popstate", { state: window.history.state }));
}
