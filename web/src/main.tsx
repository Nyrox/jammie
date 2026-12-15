import { StrictMode } from "react";
import { isNative } from "@/lib/native";
import { createRoot } from "react-dom/client";
import { QueryClientProvider } from "@tanstack/react-query";
import { BrowserRouter } from "react-router";
import { Toaster } from "sonner";
import { queryClient } from "@/api/queryClient";
import { setReachabilityHandler } from "@/api/client";
import { useNet } from "@/stores/net";
import { syncNow } from "@/offline/sync";
import { App } from "./App";
import "./index.css";

// Connectivity: the browser's online flag plus whether the server actually answers.
setReachabilityHandler((ok) => {
  const net = useNet.getState();
  if (net.serverReachable !== ok) net.setServerReachable(ok);
});
window.addEventListener("online", () => {
  useNet.getState().setOnline(true);
  void syncNow();
});
window.addEventListener("offline", () => useNet.getState().setOnline(false));

if ("serviceWorker" in navigator && import.meta.env.PROD && !isNative) {
  window.addEventListener("load", () => {
    navigator.serviceWorker.register("/sw.js").catch((e) => console.warn("service worker registration failed", e));
  });
}

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <QueryClientProvider client={queryClient}>
      <BrowserRouter>
        <App />
      </BrowserRouter>
      <Toaster theme="dark" position="bottom-center" offset={104} richColors closeButton toastOptions={{ className: "jm-toast" }} />
    </QueryClientProvider>
  </StrictMode>,
);
