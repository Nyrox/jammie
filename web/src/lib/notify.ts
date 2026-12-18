// Notifications (toasts) by kind, each switchable in Settings → Notifications (per device),
// plus one switch for all. Modules take a `toast` for their kind: `const toast = toastFor("library")`.
import { toast as sonner } from "sonner";
import { useUi } from "@/stores/ui";
import { navigateTo } from "@/lib/nav";

export type NotifyKind = "playback" | "downloads" | "activity" | "library";

export const NOTIFY_KINDS: { kind: NotifyKind | "errors"; label: string }[] = [
  { kind: "errors", label: "Errors" },
  { kind: "playback", label: "Playback and queue" },
  { kind: "downloads", label: "Downloads" },
  { kind: "activity", label: "Background jobs finishing" },
  { kind: "library", label: "Library changes (edits, tags, playlists)" },
];

function shown(kind: NotifyKind | "errors"): boolean {
  const n = useUi.getState().notifications;
  return n.enabled && n[kind];
}

type Sonner = typeof sonner;
const WRAPPED = new Set(["success", "info", "warning", "message", "loading"]);

/** Sonner's `toast`, silent when this kind (or every notification) is switched off. Errors
 *  follow the "Errors" switch. */
export function toastFor(kind: NotifyKind): Sonner {
  return new Proxy(sonner, {
    apply(target, self, args: Parameters<Sonner>) {
      return shown(kind) ? Reflect.apply(target, self, args) : "";
    },
    get(target, prop, receiver) {
      const v = Reflect.get(target, prop, receiver);
      if (typeof v !== "function") return v;
      if (prop === "error") return (...a: unknown[]) => (shown("errors") ? (v as (...x: unknown[]) => unknown)(...a) : "");
      if (typeof prop === "string" && WRAPPED.has(prop)) return (...a: unknown[]) => (shown(kind) ? (v as (...x: unknown[]) => unknown)(...a) : "");
      return v;
    },
  });
}

/** "Started" for a background job: its title, an optional detail, and a button to Activity. */
export function jobStarted(toast: Sonner, title: string, description?: string): void {
  toast.success(title, { description, action: { label: "Activity", onClick: () => navigateTo("/activity") } });
}
