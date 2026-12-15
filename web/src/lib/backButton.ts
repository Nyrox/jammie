// Android back button in the app: close what's open (menu, dialogs, now playing, queue,
// drawer), else go back; on the first screen send the app to the background (music keeps
// playing) instead of closing it.
import { App as CapApp } from "@capacitor/app";
import { isNative } from "./native";
import { useUi } from "@/stores/ui";

export function initBackButton(): void {
  if (!isNative) return;
  void CapApp.addListener("backButton", ({ canGoBack }) => {
    const ui = useUi.getState();
    const dialog = document.querySelector<HTMLElement>("[role=dialog][aria-modal=true]:not([aria-label='Now playing'])");
    if (ui.menu) ui.closeMenu();
    else if (dialog) dialog.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
    else if (ui.nowPlayingOpen) ui.setNowPlaying(false);
    else if (ui.devicesOpen) ui.setDevicesOpen(false);
    else if (ui.queueOpen && !window.matchMedia("(min-width: 1024px)").matches) ui.setQueueOpen(false);
    else if (ui.mobileNavOpen) ui.setMobileNav(false);
    else if (canGoBack && location.pathname !== "/") history.back();
    else void CapApp.minimizeApp();
  });
}
