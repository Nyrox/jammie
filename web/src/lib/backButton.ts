// Android back button in the app: close the topmost overlay (see backStack), else go back; on
// the first screen send the app to the background (music keeps playing) instead of closing it.
import { App as CapApp } from "@capacitor/app";
import { closeTopOverlay } from "./backStack";
import { isNative } from "./native";

let started = false;

export function initBackButton(): void {
  if (!isNative || started) return;
  started = true;
  void CapApp.addListener("backButton", () => {
    if (closeTopOverlay()) return;
    // The app's own history (the WebView's canGoBack also counts the server-setup reload).
    if (window.history.state?.idx > 0) window.history.back();
    else void CapApp.minimizeApp();
  });
}
